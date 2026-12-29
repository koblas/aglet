package render_test

import (
	"strings"
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/invoice"
	"tariff/internal/journal"
	"tariff/internal/ledger"
	"tariff/internal/reminder"
	"tariff/internal/render"
	"tariff/internal/table"
)

const prices = `meter id=m name=M unit=u agg=max
plan id=p name=P fee=10.00 minimum=40.00
charge plan=p meter=m model=package size=2 price=1.00 included=3
coupon id=c kind=percent value=10
tax region=ON name=HST rate=13
`

func january(t *testing.T) (calendar.Period, []*invoice.Invoice) {
	t.Helper()
	data := datatest.Load(t, prices, `account id=a name="A Co" region=ON terms=0
account id=b name=B region=XX
subscribe account=a on=2026-01-01 plan=p
redeem account=a on=2026-01-01 coupon=c
credit account=a on=2026-01-01 amount=1.00
extra account=a on=2026-01-09 amount=1.00 text="ends in spaces  "
extra account=b on=2026-01-09 amount=1.00 text=X
`, "use id=u1 account=a meter=m on=2026-01-05 qty=6\n")
	period, _ := calendar.ParsePeriod("2026-01")
	return period, ledger.Replay(data, period).Invoices(period)
}

func expect(t *testing.T, got, want string) {
	t.Helper()
	if got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}

func TestInvoices(t *testing.T) {
	_, invoices := january(t)
	expect(t, render.Invoices(invoices), `INVOICE 2026-01/0001
account  a (A Co)
period   2026-01-01 to 2026-01-31
issued   2026-02-01
payable  2026-02-01

line                      amount
P, 1 seat, 31 of 31 days   10.00
M: 6 u, 3 included          2.00
P: minimum usage           38.00
ends in spaces              1.00

subtotal        51.00
coupon c        -5.10
tax HST 13.00%   5.97
total           51.87
credit          -1.00
due             50.87
---
INVOICE 2026-01/0002
account  b (B)
period   2026-01-01 to 2026-01-31
issued   2026-02-01
payable  2026-03-03

line  amount
X       1.00

subtotal  1.00
total     1.00
due       1.00
`)
	expect(t, render.Invoices(nil), "")
}

func TestExplanation(t *testing.T) {
	_, invoices := january(t)
	expect(t, render.Explanation(invoices[0]), `EXPLAIN 2026-01/0001
1. P, 1 seat, 31 of 31 days
   fee 10.00 x 1 x 31 / 31 = 10.00
2. M: 6 u, 3 included
   u1 2026-01-05 6
   max = 6
   included 3 x 31 / 31 = 3
   billable 3
   package 2 x 1.00 = 2.00
3. P: minimum usage
   minimum 40.00 x 31 / 31 = 40.00
   usage 2.00
   short 38.00
4. ends in spaces
   extra 2026-01-09 = 1.00
`)
}

func TestJournalAndSummary(t *testing.T) {
	period, invoices := january(t)
	entry, err := journal.Post(invoices[1])
	if err != nil {
		t.Fatal(err)
	}
	expect(t, render.Journal([]journal.Entry{entry}), "2026-01/0002 b\n  debit receivable 1.00\n  credit revenue-extra 1.00\n")
	expect(t, render.Summary(period, invoices, 3), `period 2026-01
invoices 2
subtotal 52.00
discounts 5.10
tax 5.97
total 52.87
credit 1.00
due 51.87
unrated 3
`)
}

func TestLetters(t *testing.T) {
	expect(t, render.Letters(nil), "no reminders\n")
	date, _ := calendar.ParseDate("2026-02-01")
	letter := reminder.Letter{
		To: account.Account{ID: "a", Name: "A"}, Date: date,
		Paragraph: strings.Repeat("word ", 13),
		Late:      table.Table{Columns: []table.Column{table.Left("invoice")}},
	}
	one := "To: a (A)\nDate: 2026-02-01\n\n" + strings.Repeat("word ", 11) + "word\nword\n\ninvoice\n"
	expect(t, render.Letters([]reminder.Letter{letter, letter}), one+"---\n"+one)
}
