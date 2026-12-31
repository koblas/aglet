// Package compare sets an account's invoices of two months side by side.
package compare

import (
	"maps"
	"slices"

	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/table"
)

// Rows returns the table that compares two invoices. Either may be nil, which
// counts as all 0.
//
//profile:pure
func Rows(before, after *invoice.Invoice) table.Table {
	t := table.Table{Columns: []table.Column{
		table.Left("line"), table.Right("before"), table.Right("after"), table.Right("change"),
	}}
	add := func(label string, was, is money.Cents) {
		t.Rows = append(t.Rows, []table.Cell{
			table.Text(label), table.Amount(was), table.Amount(is), table.Change(is - was),
		})
	}
	addUnlessZero := func(label string, was, is money.Cents) {
		if was != 0 || is != 0 {
			add(label, was, is)
		}
	}
	was, is := summarize(before), summarize(after)
	addAll := func(prefix string, was, is map[string]money.Cents) {
		keys := slices.AppendSeq(slices.Collect(maps.Keys(was)), maps.Keys(is))
		slices.Sort(keys)
		for _, key := range slices.Compact(keys) {
			addUnlessZero(prefix+key, was[key], is[key])
		}
	}
	addAll("fee ", was.fees, is.fees)
	addAll("usage ", was.usage, is.usage)
	addAll("minimum ", was.minimums, is.minimums)
	addUnlessZero("extra", was.extra, is.extra)
	addUnlessZero("discounts", -was.discounts, -is.discounts)
	addUnlessZero("tax", was.tax, is.tax)
	addUnlessZero("credit", -was.credit, -is.credit)
	add("due", was.due, is.due)
	return t
}

// summary is the amounts of an invoice that are compared. Fees and minimums
// are by plan, usage by plan and meter.
type summary struct {
	fees, usage, minimums              map[string]money.Cents
	extra, discounts, tax, credit, due money.Cents
}

func summarize(inv *invoice.Invoice) summary {
	s := summary{
		fees:     make(map[string]money.Cents),
		usage:    make(map[string]money.Cents),
		minimums: make(map[string]money.Cents),
	}
	if inv == nil {
		return s
	}
	for _, line := range inv.Lines {
		switch l := line.(type) {
		case invoice.FeeLine:
			s.fees[string(l.Part.Plan.ID)] += l.Cost()
		case invoice.UsageLine:
			s.usage[string(l.Part.Plan.ID)+"/"+string(l.Meter.ID)] += l.Cost()
		case invoice.MinimumLine:
			s.minimums[string(l.Part.Plan.ID)] += l.Cost()
		case invoice.ExtraLine:
			s.extra += l.Cost()
		}
	}
	s.discounts = inv.DiscountTotal()
	s.tax = inv.TaxAmount()
	s.credit = inv.Credit
	s.due = inv.Due
	return s
}
