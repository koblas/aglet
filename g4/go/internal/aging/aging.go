// Package aging sets an account's payments against its invoices and says how
// late it is with what is left open.
package aging

import (
	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/invoice"
	"tariff/internal/money"
)

// Bucket is a range of days late.
type Bucket int

// The buckets.
const (
	Current Bucket = iota
	Late30
	Late60
	Late90
	LateOver90

	// BucketCount is the number of buckets.
	BucketCount = iota
)

//profile:pure
func (b Bucket) String() string {
	return [BucketCount]string{"current", "1-30", "31-60", "61-90", "over 90"}[b]
}

// bucketOf returns the bucket of a number of days late.
func bucketOf(days int) Bucket {
	switch {
	case days <= 0:
		return Current
	case days <= 30:
		return Late30
	case days <= 60:
		return Late60
	case days <= 90:
		return Late90
	default:
		return LateOver90
	}
}

// Stage is how an account that is late is dealt with.
type Stage int

// The stages.
const (
	OK Stage = iota
	Reminder
	Warning
	Suspend
)

//profile:pure
func (s Stage) String() string {
	return [...]string{"ok", "reminder", "warning", "suspend"}[s]
}

// stageOf returns the stage of an account whose most late invoice is late by
// a number of days.
func stageOf(days int) Stage {
	switch {
	case days <= 0:
		return OK
	case days <= 14:
		return Reminder
	case days <= 45:
		return Warning
	default:
		return Suspend
	}
}

// Open is an invoice that is not fully paid. DaysLate is 0 or less when it is
// not late.
type Open struct {
	Invoice  *invoice.Invoice
	Amount   money.Cents
	DaysLate int
}

// Standing is what an account owes on a day.
type Standing struct {
	Day     calendar.Date
	Open    []Open // oldest first
	Prepaid money.Cents
	Buckets [BucketCount]money.Cents
	Stage   Stage
}

// StandingAt returns an account's standing on the day the invoices of a
// period are issued. The invoices are the account's own up to that period,
// oldest first.
//
//profile:pure
func StandingAt(period calendar.Period, invoices []*invoice.Invoice, events []account.Event) Standing {
	standing := Standing{Day: invoice.IssueDay(period)}
	paid := paidUntil(events, standing.Day)
	mostLate := 0
	for _, inv := range invoices {
		payment := min(paid, inv.Due)
		paid -= payment
		if payment == inv.Due {
			continue
		}
		open := Open{
			Invoice:  inv,
			Amount:   inv.Due - payment,
			DaysLate: int(standing.Day - inv.Payable()),
		}
		standing.Open = append(standing.Open, open)
		standing.Buckets[bucketOf(open.DaysLate)] += open.Amount
		mostLate = max(mostLate, open.DaysLate)
	}
	standing.Prepaid = paid
	standing.Stage = stageOf(mostLate)
	return standing
}

// Late returns the open invoices that are late, oldest first.
//
//profile:pure
func (s Standing) Late() []Open {
	var late []Open
	for _, open := range s.Open {
		if open.DaysLate > 0 {
			late = append(late, open)
		}
	}
	return late
}

func paidUntil(events []account.Event, day calendar.Date) money.Cents {
	var sum money.Cents
	for _, event := range events {
		if payment, ok := event.Action.(account.Payment); ok && event.On <= day {
			sum += payment.Amount
		}
	}
	return sum
}
