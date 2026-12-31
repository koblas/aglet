// Package options reads the program's arguments into a typed command.
package options

import (
	"fmt"
	"strings"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/fields"
	"tariff/internal/filter"
	"tariff/internal/report"
)

// Format is how a table is printed.
type Format int

// The formats.
const (
	Text Format = iota
	CSV
	JSON
)

const (
	defaultJobs = 4
	maxJobs     = 64
)

// Options is what the arguments ask for.
type Options struct {
	Command Command
	Dir     string
	Jobs    int
	Format  Format
	Verbose bool
}

// Command is what to do, with its own arguments: Check, Bill, Invoice,
// Explain, Compare, Find, Report, History or Remind.
//
//sumtype:decl
type Command interface{ isCommand() }

type (
	// Check loads the input and counts what it holds.
	Check struct{}
	// Bill writes a month's invoices and journal.
	Bill struct{ Period calendar.Period }
	// Invoice prints one invoice.
	Invoice struct {
		Period  calendar.Period
		Account account.ID
	}
	// Explain prints how one invoice came about.
	Explain struct {
		Period  calendar.Period
		Account account.ID
	}
	// Compare sets an account's month beside the one before.
	Compare struct {
		Period  calendar.Period
		Account account.ID
	}
	// Find lists the invoices that a filter picks.
	Find struct {
		Period calendar.Period
		Filter filter.Expr
	}
	// Report prints a report.
	Report struct {
		Period calendar.Period
		Kind   report.Kind
	}
	// History prints what happened to an account.
	History struct {
		Period  calendar.Period
		Account account.ID
	}
	// Remind prints letters to the accounts that are late.
	Remind struct{ Period calendar.Period }
)

func (Check) isCommand()   {}
func (Bill) isCommand()    {}
func (Invoice) isCommand() {}
func (Explain) isCommand() {}
func (Compare) isCommand() {}
func (Find) isCommand()    {}
func (Report) isCommand()  {}
func (History) isCommand() {}
func (Remind) isCommand()  {}

// UsageError is arguments that the program does not understand.
type UsageError struct{ What string }

//profile:pure
func (e *UsageError) Error() string { return e.What }

func wrong(what string) error { return &UsageError{What: what} }

// syntax is how the arguments of one command are read.
type syntax struct {
	arguments   int  // how many follow the command, the directory included
	printsTable bool // whether --format goes with it
	// parse makes the command. Period is the zero value for a command of one
	// argument, and last is empty for one of less than three.
	parse func(period calendar.Period, last string) (Command, error)
}

func syntaxOf(command string) (syntax, bool) {
	switch command {
	case "check":
		return syntax{arguments: 1, parse: func(calendar.Period, string) (Command, error) {
			return Check{}, nil
		}}, true
	case "bill":
		return syntax{arguments: 2, parse: func(p calendar.Period, _ string) (Command, error) {
			return Bill{Period: p}, nil
		}}, true
	case "invoice":
		return syntax{arguments: 3, parse: func(p calendar.Period, id string) (Command, error) {
			return Invoice{Period: p, Account: account.ID(id)}, nil
		}}, true
	case "explain":
		return syntax{arguments: 3, parse: func(p calendar.Period, id string) (Command, error) {
			return Explain{Period: p, Account: account.ID(id)}, nil
		}}, true
	case "compare":
		return syntax{arguments: 3, printsTable: true, parse: func(p calendar.Period, id string) (Command, error) {
			return Compare{Period: p, Account: account.ID(id)}, nil
		}}, true
	case "find":
		return syntax{arguments: 3, printsTable: true, parse: parseFind}, true
	case "report":
		return syntax{arguments: 3, printsTable: true, parse: parseReport}, true
	case "history":
		return syntax{arguments: 3, printsTable: true, parse: func(p calendar.Period, id string) (Command, error) {
			return History{Period: p, Account: account.ID(id)}, nil
		}}, true
	case "remind":
		return syntax{arguments: 2, parse: func(p calendar.Period, _ string) (Command, error) {
			return Remind{Period: p}, nil
		}}, true
	default:
		return syntax{}, false
	}
}

func parseFind(period calendar.Period, text string) (Command, error) {
	expr, err := filter.Parse(text)
	if err != nil {
		return nil, err
	}
	return Find{Period: period, Filter: expr}, nil
}

func parseReport(period calendar.Period, name string) (Command, error) {
	kind, ok := report.ParseKind(name)
	if !ok {
		return nil, wrong(fmt.Sprintf("unknown report: %s", name))
	}
	return Report{Period: period, Kind: kind}, nil
}

// Parse reads the arguments that follow the program's name.
//
//profile:errors *UsageError, *filter.SyntaxError
//profile:pure
func Parse(args []string) (Options, error) {
	split, err := splitWords(args)
	if err != nil {
		return Options{}, err
	}
	jobs := defaultJobs
	var format Format
	for _, value := range split.jobs {
		var ok bool
		jobs, ok = fields.CountIn(1, maxJobs)(value)
		if !ok {
			return Options{}, wrong(fmt.Sprintf("--jobs needs a whole number from 1 to %d", maxJobs))
		}
	}
	for _, value := range split.formats {
		var ok bool
		format, ok = parseFormat(value)
		if !ok {
			return Options{}, wrong("--format needs text, csv or json")
		}
	}

	if len(split.arguments) == 0 {
		return Options{}, wrong("no command")
	}
	name, arguments := split.arguments[0], split.arguments[1:]
	command, ok := syntaxOf(name)
	if !ok {
		return Options{}, wrong(fmt.Sprintf("unknown command: %s", name))
	}
	if len(split.formats) > 0 && !command.printsTable {
		return Options{}, wrong(fmt.Sprintf("--format does not go with %s", name))
	}
	if len(arguments) != command.arguments {
		return Options{}, wrong(fmt.Sprintf("%s needs %d arguments, got %d", name, command.arguments, len(arguments)))
	}
	var period calendar.Period
	if len(arguments) > 1 {
		if period, ok = calendar.ParsePeriod(arguments[1]); !ok {
			return Options{}, wrong(fmt.Sprintf("not a period: %s", arguments[1]))
		}
	}
	last := ""
	if len(arguments) > 2 {
		last = arguments[2]
	}
	parsed, err := command.parse(period, last)
	if err != nil {
		return Options{}, err
	}
	return Options{Command: parsed, Dir: arguments[0], Jobs: jobs, Format: format, Verbose: split.verbose}, nil
}

// words is the arguments sorted into options and others. An option
// that lacks its value has an empty one, which none of them accepts.
type words struct {
	arguments []string
	jobs      []string
	formats   []string
	verbose   bool
}

func splitWords(args []string) (words, error) {
	var split words
	for len(args) > 0 {
		word := args[0]
		args = args[1:]
		value := func() string {
			if len(args) == 0 {
				return ""
			}
			next := args[0]
			args = args[1:]
			return next
		}
		switch {
		case !strings.HasPrefix(word, "--"):
			split.arguments = append(split.arguments, word)
		case word == "--jobs":
			split.jobs = append(split.jobs, value())
		case word == "--format":
			split.formats = append(split.formats, value())
		case word == "--verbose":
			split.verbose = true
		default:
			return words{}, wrong(fmt.Sprintf("unknown option: %s", word))
		}
	}
	return split, nil
}

func parseFormat(s string) (Format, bool) {
	switch s {
	case "text":
		return Text, true
	case "csv":
		return CSV, true
	case "json":
		return JSON, true
	default:
		return Text, false
	}
}
