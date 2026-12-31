// Package ledger replays all accounts month by month: it carries their credit
// from one invoice to the next and numbers the invoices.
package ledger

import (
	"slices"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/dataset"
	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/rating"
	"tariff/internal/timeline"
	"tariff/internal/usage"
)

// Ledger is every invoice up to some month.
type Ledger struct {
	data      dataset.Dataset
	segments  map[account.ID][]timeline.Segment
	byPeriod  map[calendar.Period][]*invoice.Invoice
	byAccount map[account.ID][]*invoice.Invoice
}

// Replay works out the invoices of all months up to and including through.
//
//profile:pure
func Replay(data *dataset.Dataset, through calendar.Period) *Ledger {
	l := &Ledger{
		data:      *data,
		segments:  make(map[account.ID][]timeline.Segment),
		byPeriod:  make(map[calendar.Period][]*invoice.Invoice),
		byAccount: make(map[account.ID][]*invoice.Invoice),
	}
	for _, a := range data.Accounts {
		events := data.Events[a.ID]
		l.segments[a.ID] = timeline.Segments(events, data.Catalog)
		l.byAccount[a.ID] = replayAccount(&invoice.Customer{
			Account:  a,
			Events:   events,
			Segments: l.segments[a.ID],
			Catalog:  data.Catalog,
			Usage:    data.Usage,
		}, through)
		// Accounts come in the order of their ids, so the place of an invoice
		// is the number of those before it.
		for _, inv := range l.byAccount[a.ID] {
			inv.Place = len(l.byPeriod[inv.Period]) + 1
			l.byPeriod[inv.Period] = append(l.byPeriod[inv.Period], inv)
		}
	}
	return l
}

func replayAccount(c *invoice.Customer, through calendar.Period) []*invoice.Invoice {
	if len(c.Events) == 0 {
		return nil // nothing to charge, ever
	}
	var invoices []*invoice.Invoice
	var used money.Cents
	for period := c.Events[0].On.Period(); period <= through; period++ {
		inv, ok := c.Invoice(period, creditUntil(c.Events, period.Last())-used)
		if !ok {
			continue
		}
		used += inv.Credit
		invoices = append(invoices, inv)
	}
	return invoices
}

// creditUntil adds up the credit events dated up to and including a day.
func creditUntil(events []account.Event, day calendar.Date) money.Cents {
	var sum money.Cents
	for _, event := range events {
		if credit, ok := event.Action.(account.Credit); ok && event.On <= day {
			sum += credit.Amount
		}
	}
	return sum
}

// Invoices returns the invoices of a month, by number.
//
//profile:pure
func (l *Ledger) Invoices(period calendar.Period) []*invoice.Invoice {
	return slices.Clone(l.byPeriod[period])
}

// Invoice returns an account's invoice for a month, if it has one.
//
//profile:pure
func (l *Ledger) Invoice(id account.ID, period calendar.Period) (*invoice.Invoice, bool) {
	for _, inv := range l.byAccount[id] {
		if inv.Period == period {
			own := *inv
			return &own, true
		}
	}
	return nil, false
}

// History returns all invoices of an account, oldest first.
//
//profile:pure
func (l *Ledger) History(id account.ID) []*invoice.Invoice {
	return slices.Clone(l.byAccount[id])
}

// Unrated returns the usage records of a month that no charge covers.
//
//profile:pure
func (l *Ledger) Unrated(period calendar.Period) []usage.Record {
	var unrated []usage.Record
	for _, r := range l.data.Usage.Between(period.First(), (period + 1).First()) {
		if rating.IsUnrated(r, l.segments[r.Account], l.data.Catalog) {
			unrated = append(unrated, r)
		}
	}
	return unrated
}
