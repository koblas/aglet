// Package app runs a command: it loads the input, works out the result and
// prints or writes it.
package app

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"

	"tariff/internal/account"
	"tariff/internal/aging"
	"tariff/internal/calendar"
	"tariff/internal/compare"
	"tariff/internal/dataset"
	"tariff/internal/export"
	"tariff/internal/find"
	"tariff/internal/history"
	"tariff/internal/invoice"
	"tariff/internal/journal"
	"tariff/internal/ledger"
	"tariff/internal/load"
	"tariff/internal/options"
	"tariff/internal/problem"
	"tariff/internal/reminder"
	"tariff/internal/render"
	"tariff/internal/report"
	"tariff/internal/source"
	"tariff/internal/table"
	"tariff/internal/world"
)

// The files that bill writes, in this order.
const (
	invoicesFile = "invoices.txt"
	journalFile  = "journal.txt"
)

// OutputError is output that cannot be written.
type OutputError struct{ Err error }

//profile:pure
func (e *OutputError) Error() string { return e.Err.Error() }

// Unwrap returns what the operating system reported.
func (e *OutputError) Unwrap() error { return e.Err }

// Run runs the program with the arguments that follow its name, and returns
// its exit status.
func Run(ctx context.Context, folders world.Folders, args []string, stdout, stderr io.Writer) int {
	if err := run(ctx, folders, args, stdout, stderr); err != nil {
		//nolint:errcheck // There is nowhere left to say that it failed.
		fmt.Fprintf(stderr, "error: %v\n", err)
		return 1
	}
	return 0
}

func run(ctx context.Context, folders world.Folders, args []string, stdout, stderr io.Writer) error {
	opts, err := options.Parse(args)
	if err != nil {
		return err
	}
	progress := func(string) {}
	if opts.Verbose {
		logger := log.New(stderr, "", 0) // the workers share it
		progress = func(file string) { logger.Printf("reading %s", file) }
	}
	folder := folders.Open(opts.Dir)
	data, counts, err := load.Load(ctx, folder.Files(), opts.Jobs, progress)
	if err != nil {
		if printErr := printProblems(stdout, err); printErr != nil {
			return printErr
		}
		return err
	}
	text, err := execute(opts, folder, data, counts)
	if err != nil {
		return err
	}
	if _, err := io.WriteString(stdout, text); err != nil {
		return &OutputError{Err: err}
	}
	return nil
}

// printProblems prints the problems of the input when err is about them.
func printProblems(stdout io.Writer, err error) error {
	var list *problem.ListError
	if !errors.As(err, &list) {
		return nil
	}
	for _, p := range list.Problems {
		if _, err := fmt.Fprintln(stdout, p); err != nil {
			return &OutputError{Err: err}
		}
	}
	return nil
}

// execute returns what the command prints.
func execute(opts options.Options, folder world.Folder, data *dataset.Dataset, counts load.Counts) (string, error) {
	switch c := opts.Command.(type) {
	case options.Check:
		return render.Counts(counts), nil
	case options.Bill:
		return bill(folder, data, c.Period)
	case options.Invoice:
		inv, err := oneInvoice(data, c.Period, c.Account)
		if err != nil {
			return "", err
		}
		return render.Invoice(inv), nil
	case options.Explain:
		inv, err := oneInvoice(data, c.Period, c.Account)
		if err != nil {
			return "", err
		}
		return render.Explanation(inv), nil
	case options.Compare:
		rows, err := compareMonths(data, c.Period, c.Account)
		if err != nil {
			return "", err
		}
		return formatTable(rows, opts.Format), nil
	case options.Find:
		books := ledger.Replay(data, c.Period)
		return formatTable(find.Rows(books.Invoices(c.Period), c.Filter), opts.Format), nil
	case options.Report:
		books := ledger.Replay(data, c.Period)
		return formatTable(report.Rows(c.Kind, data, books, c.Period), opts.Format), nil
	case options.History:
		return accountHistory(data, c.Period, c.Account, opts.Format)
	case options.Remind:
		return render.Letters(letters(data, c.Period)), nil
	default:
		return "", fmt.Errorf("internal defect: unknown command %T", c)
	}
}

func formatTable(t table.Table, format options.Format) string {
	switch format {
	case options.CSV:
		return export.CSV(t)
	case options.JSON:
		return export.JSON(t)
	case options.Text:
	}
	return t.String()
}

func bill(folder world.Folder, data *dataset.Dataset, period calendar.Period) (string, error) {
	books := ledger.Replay(data, period)
	invoices := books.Invoices(period)
	entries := make([]journal.Entry, len(invoices))
	for i, inv := range invoices {
		entry, err := journal.Post(inv)
		if err != nil {
			return "", err
		}
		entries[i] = entry
	}
	err := source.WriteOutput(folder, period, []source.File{
		{Name: invoicesFile, Text: render.Invoices(invoices)},
		{Name: journalFile, Text: render.Journal(entries)},
	})
	if err != nil {
		return "", err
	}
	return render.Summary(period, invoices, len(books.Unrated(period))), nil
}

func findAccount(data *dataset.Dataset, id account.ID) (account.Account, error) {
	a, ok := data.Account(id)
	if !ok {
		return account.Account{}, fmt.Errorf("no such account: %s", id)
	}
	return a, nil
}

func noInvoice(id account.ID, period calendar.Period) error {
	return fmt.Errorf("no invoice for %s in %s", id, period)
}

func oneInvoice(data *dataset.Dataset, period calendar.Period, id account.ID) (*invoice.Invoice, error) {
	if _, err := findAccount(data, id); err != nil {
		return nil, err
	}
	inv, ok := ledger.Replay(data, period).Invoice(id, period)
	if !ok {
		return nil, noInvoice(id, period)
	}
	return inv, nil
}

func compareMonths(data *dataset.Dataset, period calendar.Period, id account.ID) (table.Table, error) {
	if _, err := findAccount(data, id); err != nil {
		return table.Table{}, err
	}
	books := ledger.Replay(data, period)
	before, hadBefore := books.Invoice(id, period-1)
	after, hasAfter := books.Invoice(id, period)
	if !hadBefore && !hasAfter {
		return table.Table{}, noInvoice(id, period)
	}
	return compare.Rows(before, after), nil
}

func accountHistory(data *dataset.Dataset, period calendar.Period, id account.ID, format options.Format) (string, error) {
	a, err := findAccount(data, id)
	if err != nil {
		return "", err
	}
	invoices := ledger.Replay(data, period).History(id)
	rows := history.Rows(data.Catalog, data.Events[id], invoices, period)
	if format != options.Text {
		return formatTable(rows, format), nil
	}
	return render.History(a, rows), nil
}

func letters(data *dataset.Dataset, period calendar.Period) []reminder.Letter {
	books := ledger.Replay(data, period)
	var letters []reminder.Letter
	for _, a := range data.Accounts {
		standing := aging.StandingAt(period, books.History(a.ID), data.Events[a.ID])
		if letter, ok := reminder.Write(a, standing); ok {
			letters = append(letters, letter)
		}
	}
	return letters
}
