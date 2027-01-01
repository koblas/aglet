package rating_test

import (
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/datatest"
	"tariff/internal/rating"
	"tariff/internal/timeline"
)

const prices = `meter id=sum name=S unit=u
meter id=max name=M unit=u agg=max
meter id=last name=L unit=u agg=last
meter id=free name=F unit=u
plan id=p name=P fee=1.00 trial=10
charge plan=p meter=sum model=flat rate=1 included=31
charge plan=p meter=max model=flat rate=1
charge plan=p meter=last model=flat rate=1
`

const accounts = `account id=a name=A region=ON
subscribe account=a on=2026-01-02 plan=p
cancel account=a on=2026-01-22
`

func TestRate(t *testing.T) {
	data := datatest.Load(t, prices, accounts, `
use id=1 account=a meter=sum on=2026-01-11 qty=100
use id=2 account=a meter=sum on=2026-01-12 qty=15
use id=3 account=a meter=sum on=2026-01-21 qty=20
use id=4 account=a meter=sum on=2026-01-22 qty=100
use id=5 account=a meter=max on=2026-01-15 qty=9
use id=6 account=a meter=max on=2026-01-16 qty=4
use id=7 account=a meter=last on=2026-01-20 qty=5
use id=8 account=a meter=last on=2026-01-20 qty=3
use id=9 account=a meter=last on=2026-01-13 qty=8
`)
	january, _ := calendar.ParsePeriod("2026-01")
	parts := timeline.Parts(timeline.Segments(data.Events["a"], data.Catalog), january)
	if len(parts) == 0 {
		t.Fatal("no parts")
	}
	part := parts[0]
	want := map[catalog.MeterID]struct{ quantity, allowance, billable int64 }{
		"sum":  {35, 20, 15}, // trial days and the day of the cancel do not count, but the allowance is for all 20 days
		"max":  {9, 0, 9},
		"last": {3, 0, 3},
	}
	for _, charge := range data.Catalog.Charges("p") {
		got, ok := rating.Rate(data.Usage, "a", data.Catalog.Meter(charge.Meter), charge, part)
		w := want[charge.Meter]
		if !ok || got.Quantity != w.quantity || got.Allowance != w.allowance || got.Billable != w.billable {
			t.Errorf("%s: got %+v, want %+v", charge.Meter, got, w)
		}
	}
	if _, ok := rating.Rate(data.Usage, "b", data.Catalog.Meter("sum"), data.Catalog.Charges("p")[0], part); ok {
		t.Error("an account without usage is rated")
	}
}

func TestIsUnrated(t *testing.T) {
	data := datatest.Load(t, prices, accounts, `
use id=before account=a meter=sum on=2026-01-01 qty=1
use id=trial account=a meter=sum on=2026-01-02 qty=1
use id=no-charge account=a meter=free on=2026-01-05 qty=1
use id=after account=a meter=sum on=2026-01-22 qty=1
`)
	segments := timeline.Segments(data.Events["a"], data.Catalog)
	january, _ := calendar.ParsePeriod("2026-01")
	for _, r := range data.Usage.Between(january.First(), january.Last()) {
		if got, want := rating.IsUnrated(r, segments, data.Catalog), r.ID != "trial"; got != want {
			t.Errorf("%s: got %t, want %t", r.ID, got, want)
		}
	}
}

func TestWhatIsCounted(t *testing.T) {
	data := datatest.Load(t, `meter id=api name=API unit=call
meter id=last name=L unit=u agg=last
meter id=disk name=D unit=gb
plan id=p name=P fee=1.00 trial=3
charge plan=p meter=api model=flat rate=1 included=100
charge plan=p meter=last model=flat rate=1 included=100
`, `account id=a name=A region=ON
subscribe account=a on=2026-01-17 plan=p
`, `use id=before account=a meter=api on=2026-01-16 qty=1000
use id=trial account=a meter=api on=2026-01-19 qty=1000
use id=x account=a meter=api on=2026-01-20 qty=30
use id=other account=a meter=disk on=2026-01-21 qty=1000
use id=y account=a meter=api on=2026-01-25 qty=50
use id=z account=a meter=api on=2026-01-31 qty=40
use id=l account=a meter=last on=2026-01-31 qty=40
`)
	january, _ := calendar.ParsePeriod("2026-01")
	segments := timeline.Segments(data.Events["a"], data.Catalog)
	parts := timeline.Parts(segments, january)
	if len(parts) != 1 {
		t.Fatalf("got %d parts", len(parts))
	}
	charges := data.Catalog.Charges("p")
	// 15 of 31 days: the trial counts for the allowance.
	got, ok := rating.Rate(data.Usage, "a", data.Catalog.Meter("api"), charges[0], parts[0])
	if !ok || got.Quantity != 120 || got.Allowance != 48 || got.Billable != 72 {
		t.Errorf("got %+v, %t", got, ok)
	}
	var ids string
	for _, r := range got.Records {
		ids += string(r.ID)
	}
	if ids != "xyz" {
		t.Errorf("counted %q, want xyz", ids)
	}
	if got, ok := rating.Rate(data.Usage, "a", data.Catalog.Meter("last"), charges[1], parts[0]); !ok || got.Quantity != 40 || got.Billable != 0 {
		t.Errorf("less than the allowance: got %+v, %t", got, ok)
	}
	for _, r := range data.Usage.Between(january.First(), (january + 1).First()) {
		if got, want := rating.IsUnrated(r, segments, data.Catalog), r.ID == "before" || r.ID == "other"; got != want {
			t.Errorf("%s: unrated is %t", r.ID, got)
		}
	}
}
