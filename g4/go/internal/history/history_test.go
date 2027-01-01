package history_test

import (
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/history"
	"tariff/internal/ledger"
)

func TestRows(t *testing.T) {
	data := datatest.Load(t, `plan id=p name=P fee=0.00 trial=5
plan id=q name=Q fee=0.00
coupon id=c kind=amount value=1.00
`, `account id=a name=A region=ON
subscribe account=a on=2026-01-01 plan=p seats=2
change account=a on=2026-01-01 seats=1
change account=a on=2026-01-02 plan=q
redeem account=a on=2026-01-03 coupon=c
credit account=a on=2026-01-04 amount=2.00
credit account=a on=2026-01-04 amount=3.00 note=sorry
extra account=a on=2026-01-05 amount=9.00 text=Setup
payment account=a on=2026-02-01 amount=5.00
cancel account=a on=2026-02-01
payment account=a on=2026-02-02 amount=5.00
`, "")
	january, _ := calendar.ParsePeriod("2026-01")
	invoices := ledger.Replay(data, january).History("a")
	const want = `date        event      detail                           amount  balance
2026-01-01  subscribe  p, 2 seats, trial to 2026-01-05       -     0.00
2026-01-01  change     p, 1 seat                             -     0.00
2026-01-02  change     q, 1 seat                             -     0.00
2026-01-03  redeem     c                                     -     0.00
2026-01-04  credit     -                                  2.00     0.00
2026-01-04  credit     sorry                              3.00     0.00
2026-01-05  extra      Setup                              9.00     0.00
2026-02-01  invoice    2026-01/0001                       3.00     3.00
2026-02-01  payment    -                                 -5.00    -2.00
2026-02-01  cancel     q                                     -    -2.00
`
	if got := history.Rows(data.Catalog, data.Events["a"], invoices, january).String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}

func TestOrderAndSigns(t *testing.T) {
	tests := []struct{ name, accounts, want string }{
		{
			"by date, invoices first",
			`payment account=a on=2026-02-01 amount=40.00
subscribe account=a on=2026-01-01 plan=pro
change account=a on=2026-01-01 seats=2
cancel account=a on=2026-02-01
credit account=a on=2026-02-01 amount=0.00
payment account=a on=2026-02-02 amount=1.00
`,
			`date        event      detail        amount  balance
2026-01-01  subscribe  pro, 1 seat        -     0.00
2026-01-01  change     pro, 2 seats       -     0.00
2026-02-01  invoice    2026-01/0001   62.00    62.00
2026-02-01  payment    -             -40.00    22.00
2026-02-01  cancel     pro                -    22.00
2026-02-01  credit     -               0.00    22.00
`,
		},
		{
			"a payment of 0 keeps its sign and a balance does not",
			"payment account=a on=2026-01-01 amount=0.00\n",
			`date        event    detail  amount  balance
2026-01-01  payment  -        -0.00     0.00
`,
		},
	}
	january, _ := calendar.ParsePeriod("2026-01")
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			data := datatest.Load(t, "plan id=pro name=Pro fee=31.00\n", "account id=a name=A region=ZZ\n"+tt.accounts, "")
			invoices := ledger.Replay(data, january).History("a")
			if got := history.Rows(data.Catalog, data.Events["a"], invoices, january).String(); got != tt.want {
				t.Errorf("got\n%s\nwant\n%s", got, tt.want)
			}
		})
	}
}
