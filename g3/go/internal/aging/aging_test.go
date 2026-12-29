package aging

import (
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/invoice"
	"tariff/internal/money"
)

func TestBucketAndStageEnds(t *testing.T) {
	for days, want := range map[int]Bucket{-5: Current, 0: Current, 1: Late30, 30: Late30, 31: Late60, 60: Late60, 61: Late90, 90: Late90, 91: LateOver90} {
		if got := bucketOf(days); got != want {
			t.Errorf("%d days: got %s, want %s", days, got, want)
		}
	}
	for days, want := range map[int]Stage{0: OK, 1: Reminder, 14: Reminder, 15: Warning, 45: Warning, 46: Suspend} {
		if got := stageOf(days); got != want {
			t.Errorf("%d days: got %s, want %s", days, got, want)
		}
	}
}

func TestStandingAt(t *testing.T) {
	january, _ := calendar.ParsePeriod("2026-01")
	due := func(p calendar.Period, amount money.Cents) *invoice.Invoice {
		return &invoice.Invoice{Account: account.Account{TermDays: 10}, Period: p, Due: amount}
	}
	invoices := []*invoice.Invoice{due(january, 1000), due(january+1, 0), due(january+2, 500)}
	pay := func(date string, amount money.Cents) account.Event {
		on, _ := calendar.ParseDate(date)
		return account.Event{On: on, Action: account.Payment{Amount: amount}}
	}

	// Standing on 2026-04-01: January was payable on 2026-02-11.
	got := StandingAt(january+2, invoices, []account.Event{pay("2025-12-01", 100), pay("2026-04-01", 200), pay("2026-04-02", 5000)})
	if len(got.Open) != 2 || got.Open[0].Amount != 700 || got.Open[0].DaysLate != 49 || got.Open[1].DaysLate != -10 {
		t.Errorf("open: %+v", got.Open)
	}
	if got.Buckets != [BucketCount]money.Cents{Current: 500, Late60: 700} || got.Stage != Suspend || got.Prepaid != 0 {
		t.Errorf("got %+v", got)
	}
	if late := got.Late(); len(late) != 1 {
		t.Errorf("late: %+v", late)
	}

	paid := StandingAt(january+2, invoices, []account.Event{pay("2026-01-01", 1600)})
	if len(paid.Open) != 0 || paid.Prepaid != 100 || paid.Stage != OK {
		t.Errorf("got %+v", paid)
	}
}
