// Package render writes invoices, explanations, journals, letters and
// summaries as text.
package render

import (
	"fmt"
	"strings"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/invoice"
	"tariff/internal/journal"
	"tariff/internal/load"
	"tariff/internal/money"
	"tariff/internal/reminder"
	"tariff/internal/table"
	"tariff/internal/wrap"
)

const (
	separator   = "---\n" // between two invoices or letters
	letterWidth = 60
)

// Counts returns what check prints for an input without problems.
//
//profile:pure
func Counts(c load.Counts) string {
	var out strings.Builder
	out.WriteString("ok\n")
	for _, item := range []struct {
		name  string
		count int
	}{
		{"meters", c.Catalog.Meters},
		{"plans", c.Catalog.Plans},
		{"charges", c.Catalog.Charges},
		{"coupons", c.Catalog.Coupons},
		{"taxes", c.Catalog.Taxes},
		{"accounts", c.Accounts},
		{"alerts", c.Alerts},
		{"events", c.Events},
		{"files", c.Files},
		{"records", c.Records},
		{"repeats", c.Repeats},
	} {
		fmt.Fprintf(&out, "%s %d\n", item.name, item.count)
	}
	return out.String()
}

// Invoice returns an invoice as it is sent.
//
//profile:pure
func Invoice(inv *invoice.Invoice) string {
	var out strings.Builder
	fmt.Fprintf(&out, "INVOICE %s\n", inv.Number())
	fmt.Fprintf(&out, "account  %s\n", accountText(inv.Account))
	fmt.Fprintf(&out, "period   %s to %s\n", inv.Period.First(), inv.Period.Last())
	fmt.Fprintf(&out, "issued   %s\n", inv.Issued())
	fmt.Fprintf(&out, "payable  %s\n", inv.Payable())

	lines := table.Table{Columns: []table.Column{table.Left("line"), table.Right("amount")}}
	for _, line := range inv.Lines {
		lines.Rows = append(lines.Rows, []table.Cell{table.Text(line.Text()), table.Amount(line.Cost())})
	}
	out.WriteString("\n" + lines.String())
	out.WriteString("\n" + totals(inv).Body())
	return out.String()
}

func totals(inv *invoice.Invoice) table.Table {
	t := table.Table{Columns: []table.Column{table.Left(""), table.Right("")}}
	add := func(name string, amount table.Cell) {
		t.Rows = append(t.Rows, []table.Cell{table.Text(name), amount})
	}
	add("subtotal", table.Amount(inv.Subtotal))
	for _, d := range inv.Discounts {
		add("coupon "+string(d.Coupon), table.Deduction(d.Amount))
	}
	if inv.Tax != nil {
		add(fmt.Sprintf("tax %s %s", inv.Tax.Name, inv.Tax.Rate), table.Amount(inv.Tax.Amount))
	}
	add("total", table.Amount(inv.Total))
	if inv.Credit > 0 {
		add("credit", table.Deduction(inv.Credit))
	}
	add("due", table.Amount(inv.Due))
	return t
}

// Invoices returns invoices one after the other.
//
//profile:pure
func Invoices(invoices []*invoice.Invoice) string {
	texts := make([]string, len(invoices))
	for i, inv := range invoices {
		texts[i] = Invoice(inv)
	}
	return strings.Join(texts, separator)
}

// Journal returns the entries of a journal.
//
//profile:pure
func Journal(entries []journal.Entry) string {
	var out strings.Builder
	for _, entry := range entries {
		fmt.Fprintf(&out, "%s %s\n", entry.Number, entry.Account)
		for _, p := range entry.Postings {
			fmt.Fprintf(&out, "  %s %s %s\n", p.Side, p.Book, p.Amount)
		}
	}
	return out.String()
}

// Summary returns what bill prints: the sums over a month's invoices, and how
// many of its usage records are unrated.
//
//profile:pure
func Summary(period calendar.Period, invoices []*invoice.Invoice, unrated int) string {
	var subtotal, discounts, tax, total, credit, due money.Cents
	for _, inv := range invoices {
		subtotal += inv.Subtotal
		discounts += inv.DiscountTotal()
		tax += inv.TaxAmount()
		total += inv.Total
		credit += inv.Credit
		due += inv.Due
	}
	var out strings.Builder
	fmt.Fprintf(&out, "period %s\n", period)
	fmt.Fprintf(&out, "invoices %d\n", len(invoices))
	fmt.Fprintf(&out, "subtotal %s\n", subtotal)
	fmt.Fprintf(&out, "discounts %s\n", discounts)
	fmt.Fprintf(&out, "tax %s\n", tax)
	fmt.Fprintf(&out, "total %s\n", total)
	fmt.Fprintf(&out, "credit %s\n", credit)
	fmt.Fprintf(&out, "due %s\n", due)
	fmt.Fprintf(&out, "unrated %d\n", unrated)
	return out.String()
}

// History returns the table of an account's history below the account.
//
//profile:pure
func History(a account.Account, rows table.Table) string {
	return fmt.Sprintf("account  %s\n\n%s", accountText(a), rows)
}

// Letters returns letters one after the other.
//
//profile:pure
func Letters(letters []reminder.Letter) string {
	if len(letters) == 0 {
		return "no reminders\n"
	}
	texts := make([]string, len(letters))
	for i, l := range letters {
		paragraph := strings.Join(wrap.Lines(l.Paragraph, letterWidth), "\n")
		texts[i] = fmt.Sprintf("To: %s\nDate: %s\n\n%s\n\n%s", accountText(l.To), l.Date, paragraph, l.Late)
	}
	return strings.Join(texts, separator)
}

func accountText(a account.Account) string {
	return fmt.Sprintf("%s (%s)", a.ID, a.Name)
}
