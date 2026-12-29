// Package history lists what happened to one account, with what it owed after
// each event.
package history

import (
	"cmp"
	"fmt"
	"slices"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/table"
	"tariff/internal/timeline"
)

// row is one event or invoice. Owed is what it adds to the balance.
type row struct {
	on     calendar.Date
	event  string
	detail table.Cell
	amount table.Cell
	owed   money.Cents
}

// Rows returns the table of an account's invoices up to a period and its
// events up to the day those are issued. The invoices are the account's own
// up to the period.
func Rows(plans *catalog.Catalog, events []account.Event, invoices []*invoice.Invoice, period calendar.Period) table.Table {
	rows := make([]row, 0, len(invoices)+len(events))
	for _, inv := range invoices {
		rows = append(rows, row{
			on:     inv.Issued(),
			event:  "invoice",
			detail: table.Text(inv.Number()),
			amount: table.Amount(inv.Due),
			owed:   inv.Due,
		})
	}
	var subscription timeline.Subscription
	for _, event := range events {
		if event.On > invoice.IssueDay(period) {
			break
		}
		next, _ := subscription.After(event, plans)
		rows = append(rows, eventRow(event, subscription, next))
		subscription = next
	}
	// The sort is stable, so on one date the invoices stay before the events.
	slices.SortStableFunc(rows, func(a, b row) int { return cmp.Compare(a.on, b.on) })

	t := table.Table{Columns: []table.Column{
		table.Left("date"), table.Left("event"), table.Left("detail"),
		table.Right("amount"), table.Right("balance"),
	}}
	var balance money.Cents
	for _, r := range rows {
		balance += r.owed
		t.Rows = append(t.Rows, []table.Cell{
			table.Text(r.on.String()), table.Text(r.event), r.detail, r.amount, table.Amount(balance),
		})
	}
	return t
}

// eventRow describes an event, given the subscription before and after it.
func eventRow(event account.Event, before, after timeline.Subscription) row {
	r := row{on: event.On, detail: table.Empty{}, amount: table.Empty{}}
	switch a := event.Action.(type) {
	case account.Subscribe:
		r.event = "subscribe"
		detail := terms(after)
		if after.TrialEnd > event.On {
			detail += fmt.Sprintf(", trial to %s", after.TrialEnd-1)
		}
		r.detail = table.Text(detail)
	case account.Change:
		r.event = "change"
		r.detail = table.Text(terms(after))
	case account.Cancel:
		r.event = "cancel"
		r.detail = table.Text(before.Plan.ID)
	case account.Redeem:
		r.event = "redeem"
		r.detail = table.Text(a.Coupon)
	case account.Credit:
		r.event = "credit"
		if a.Note != "" {
			r.detail = table.Text(a.Note)
		}
		r.amount = table.Amount(a.Amount)
	case account.Extra:
		r.event = "extra"
		r.detail = table.Text(a.Text)
		r.amount = table.Amount(a.Amount)
	case account.Payment:
		r.event = "payment"
		r.amount = table.Deduction(a.Amount)
		r.owed = -a.Amount
	default:
		panic(fmt.Sprintf("history: unknown action %T", event.Action))
	}
	return r
}

func terms(s timeline.Subscription) string {
	return fmt.Sprintf("%s, %s", s.Plan.ID, invoice.SeatsText(s.Seats))
}
