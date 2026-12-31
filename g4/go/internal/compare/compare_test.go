package compare_test

import (
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/compare"
	"tariff/internal/datatest"
	"tariff/internal/ledger"
)

func TestRows(t *testing.T) {
	data := datatest.Load(t, `meter id=m name=M unit=u
plan id=a name=A fee=10.00 minimum=5.00
plan id=a-b name=AB fee=0.00
charge plan=a meter=m model=flat rate=1
charge plan=a-b meter=m model=flat rate=1
coupon id=c kind=amount value=1.00 months=1
`, `account id=x name=X region=ON
subscribe account=x on=2026-01-01 plan=a
change account=x on=2026-02-01 plan=a-b
redeem account=x on=2026-01-01 coupon=c
credit account=x on=2026-02-01 amount=0.50
extra account=x on=2026-01-01 amount=2.00 text=T
extra account=x on=2026-02-01 amount=2.00 text=T
`, "use id=1 account=x meter=m on=2026-01-02 qty=2\nuse id=2 account=x meter=m on=2026-02-02 qty=3\n")
	january, _ := calendar.ParsePeriod("2026-01")
	books := ledger.Replay(data, january+1)
	before, _ := books.Invoice("x", january)
	after, _ := books.Invoice("x", january+1)

	// "a-b/m" sorts before "a/m", and the fee of a-b is 0 in both months.
	const want = `line         before  after  change
fee a         10.00   0.00  -10.00
usage a-b/m    0.00   3.00   +3.00
usage a/m      2.00   0.00   -2.00
minimum a      3.00   0.00   -3.00
extra          2.00   2.00    0.00
discounts     -1.00   0.00   +1.00
credit         0.00  -0.50   -0.50
due           16.00   4.50  -11.50
`
	if got := compare.Rows(before, after).String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}

	if rows := compare.Rows(nil, nil).Rows; len(rows) != 1 || rows[0][0].String() != "due" {
		t.Errorf("of nothing: %v", rows)
	}
}
