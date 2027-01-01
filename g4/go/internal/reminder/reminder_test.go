package reminder

import (
	"testing"

	"tariff/internal/account"
	"tariff/internal/aging"
	"tariff/internal/calendar"
	"tariff/internal/invoice"
)

func TestWrite(t *testing.T) {
	day, _ := calendar.ParseDate("2026-05-01")
	to := account.Account{ID: "a", Name: "Acme"}
	inv := &invoice.Invoice{Account: to, Period: day.Period() - 2, Place: 1}
	standing := aging.Standing{Day: day, Open: []aging.Open{
		{Invoice: inv, Amount: 1000, DaysLate: 20},
		{Invoice: inv, Amount: 500, DaysLate: 3},
		{Invoice: inv, Amount: 9900, DaysLate: 0},
	}}
	tests := []struct {
		stage aging.Stage
		want  string
	}{
		{aging.Reminder, "Dear Acme, 15.00 of your account is past the day it was payable. If you have paid in the last few days, please ignore this letter."},
		{aging.Warning, "Dear Acme, 15.00 of your account is up to 20 days late. Please pay it by 2026-05-15 to keep your plan running."},
		{aging.Suspend, "Dear Acme, 15.00 of your account is up to 20 days late. Your plan will be suspended on 2026-05-08 unless the full amount reaches us before that day."},
	}
	for _, tt := range tests {
		standing.Stage = tt.stage
		letter, ok := Write(to, standing)
		if !ok || letter.Paragraph != tt.want {
			t.Errorf("%s: got %q, want %q", tt.stage, letter.Paragraph, tt.want)
		}
		if len(letter.Late.Rows) != 2 || letter.Date != day {
			t.Errorf("%s: got %+v", tt.stage, letter)
		}
	}
	standing.Stage = aging.OK
	if _, ok := Write(to, standing); ok {
		t.Error("an account that is not late gets a letter")
	}
}

func TestTheTableOfLateInvoices(t *testing.T) {
	day, _ := calendar.ParseDate("2026-03-01")
	to := account.Account{ID: "beta", Name: "Beta", TermDays: 27}
	invoiceOf := func(period calendar.Period) *invoice.Invoice {
		return &invoice.Invoice{Account: to, Period: period, Place: 1, Due: 500}
	}
	standing := aging.StandingAt(day.Period()-1, []*invoice.Invoice{invoiceOf(day.Period() - 2), invoiceOf(day.Period() - 1)}, nil)
	letter, ok := Write(to, standing)
	const want = `invoice       payable     days late  open
2026-01/0001  2026-02-28          1  5.00
total         -                   -  5.00
`
	if got := letter.Late.String(); !ok || got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}
