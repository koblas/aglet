package report_test

import (
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/ledger"
	"tariff/internal/report"
)

const (
	prices = `meter id=m name=M unit=u
meter id=idle name=I unit=u
meter id=loose name=L unit=u
plan id=p name=P fee=10.00 minimum=4.00
charge plan=p meter=m model=flat rate=1 included=1
tax region=ON name=HST rate=10
`
	accounts = `account id=b name=B region=ON
account id=a name=A region=ON exempt=yes
account id=c name=C region=XX
account id=none name=N region=ON
subscribe account=a on=2026-01-01 plan=p
subscribe account=b on=2026-01-01 plan=p
extra account=b on=2026-01-03 amount=1.00 text=X
extra account=b on=2026-01-04 amount=1.00 text=X
extra account=c on=2026-01-04 amount=5.00 text=X
payment account=c on=2026-01-04 amount=6.00
payment account=none on=2026-01-04 amount=6.00
alert id=z account=a meter=m above=2
alert id=y account=a meter=m above=2
alert id=x account=a meter=m above=3
`
	usage = `use id=1 account=a meter=m on=2026-01-05 qty=3
use id=2 account=c meter=m on=2026-01-05 qty=7
use id=3 account=a meter=loose on=2026-01-05 qty=7
use id=1 account=a meter=m on=2026-01-05 qty=3
`
)

func TestReports(t *testing.T) {
	data := datatest.Load(t, prices, accounts, usage)
	january, _ := calendar.ParsePeriod("2026-01")
	books := ledger.Replay(data, january)
	for name, want := range map[string]string{
		"revenue": `plan   accounts   fees  usage  extra  total
-             2   0.00   0.00   7.00   7.00
p             2  20.00   8.00   0.00  28.00
total         3  20.00   8.00   7.00  35.00
`,
		"usage": `meter  records  quantity  billable  amount  unrated
loose        1         0         0    0.00        1
m            2         3         2    2.00        1
total        3         -         -    2.00        2
`,
		"tax": `region  name    rate  taxable  exempt   tax
ON      HST   10.00%    16.00   14.00  1.60
XX      -          -     5.00    0.00  0.00
total   -          -    21.00   14.00  1.60
`,
		"aging": `account  current  1-30  31-60  61-90  over 90  prepaid  stage
a          14.00  0.00   0.00   0.00     0.00     0.00  ok
b          17.60  0.00   0.00   0.00     0.00     0.00  ok
c           0.00  0.00   0.00   0.00     0.00     1.00  ok
total      31.60  0.00   0.00   0.00     0.00     1.00  -
`,
		"alerts": `alert  account  meter  above  reached     quantity
y      a        m          2  2026-01-05         3
z      a        m          2  2026-01-05         3
`,
	} {
		kind, ok := report.ParseKind(name)
		if !ok {
			t.Fatalf("%s is no report", name)
		}
		if got := report.Rows(kind, data, books, january).String(); got != want {
			t.Errorf("%s: got\n%s\nwant\n%s", name, got, want)
		}
	}
	if _, ok := report.ParseKind("sales"); ok {
		t.Error("sales is a report")
	}
}
