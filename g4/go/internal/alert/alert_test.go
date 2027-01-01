package alert_test

import (
	"testing"

	"tariff/internal/account"
	"tariff/internal/alert"
	"tariff/internal/calendar"
	"tariff/internal/datatest"
)

func TestCheck(t *testing.T) {
	data := datatest.Load(t, "meter id=m name=M unit=u agg=max\n", "account id=a name=A region=ON\n", `
use id=1 account=a meter=m on=2025-12-31 qty=100
use id=2 account=a meter=m on=2026-01-20 qty=6
use id=3 account=a meter=m on=2026-01-10 qty=5
use id=4 account=a meter=m on=2026-01-31 qty=1
use id=5 account=a meter=m on=2026-02-01 qty=0
`)
	tests := []struct {
		period string
		above  int64
		on     string // empty when not reached
	}{
		{"2026-01", 4, "2026-01-10"},
		{"2026-01", 5, "2026-01-20"},
		{"2026-01", 11, "2026-01-31"},
		{"2026-01", 12, ""},
		{"2026-02", 0, ""},
	}
	for _, tt := range tests {
		period, _ := calendar.ParsePeriod(tt.period)
		got, ok := alert.Check(account.Alert{Account: "a", Meter: "m", Above: tt.above}, data.Usage, period)
		if ok != (tt.on != "") || ok && (got.On.String() != tt.on || got.Quantity != 12) {
			t.Errorf("%s above %d: got %+v, %t", tt.period, tt.above, got, ok)
		}
	}
}

func TestOtherMetersDoNotCount(t *testing.T) {
	data := datatest.Load(t, "meter id=api name=API unit=call\nmeter id=disk name=D unit=gb\n", "account id=acme name=A region=ON\n", `
use id=1 account=acme meter=api on=2026-01-01 qty=100
use id=2 account=acme meter=disk on=2026-01-02 qty=900
use id=3 account=acme meter=api on=2026-01-03 qty=1
use id=4 account=acme meter=api on=2026-01-04 qty=9
`)
	january, _ := calendar.ParsePeriod("2026-01")
	got, ok := alert.Check(account.Alert{Account: "acme", Meter: "api", Above: 100}, data.Usage, january)
	if !ok || got.On.String() != "2026-01-03" || got.Quantity != 110 {
		t.Errorf("got %+v, %t", got, ok)
	}
	if got, ok := alert.Check(account.Alert{Account: "acme", Meter: "api", Above: 110}, data.Usage, january); ok {
		t.Errorf("a limit that is met is not passed, but got %+v", got)
	}
}
