package discount

import (
	"slices"
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
)

var coupons = catalog.New([]catalog.Entry{
	catalog.Coupon{ID: "half", Value: catalog.PercentOff(5000)},
	catalog.Coupon{ID: "all", Value: catalog.AmountOff(9000)},
	catalog.Coupon{ID: "most", Value: catalog.AmountOff(3500)},
	catalog.Coupon{ID: "tenth-of-fees", Value: catalog.PercentOff(1000), Scope: catalog.ScopeFees},
	catalog.Coupon{ID: "tenth-of-usage", Value: catalog.PercentOff(1000), Scope: catalog.ScopeUsage},
	catalog.Coupon{ID: "tenth", Value: catalog.PercentOff(1000)},
	catalog.Coupon{ID: "fees", Value: catalog.AmountOff(3000), Scope: catalog.ScopeFees, Months: 2},
	catalog.Coupon{ID: "usage", Value: catalog.PercentOff(10000), Scope: catalog.ScopeUsage, Months: 1},
	catalog.Coupon{ID: "nothing", Value: catalog.PercentOff(0)},
})

func redeem(date string, ids ...catalog.CouponID) []account.Event {
	on, _ := calendar.ParseDate(date)
	var events []account.Event
	for _, id := range ids {
		events = append(events, account.Event{On: on, Action: account.Redeem{Coupon: id}})
	}
	return events
}

func TestApply(t *testing.T) {
	lines := Subtotals{Fees: 2000, Usage: 1500, Extra: 500}
	tests := []struct {
		name   string
		events []account.Event
		period string
		want   []Discount
	}{
		{"before", redeem("2026-02-28", "half"), "2026-01", nil},
		{"counts from the month of its day", redeem("2026-02-28", "half"), "2026-02", []Discount{{"half", 2000}}},
		{"no end", redeem("2026-02-28", "half"), "2036-02", []Discount{{"half", 2000}}},
		{"last month", redeem("2025-12-31", "fees"), "2026-01", []Discount{{"fees", 2000}}},
		{"over", redeem("2025-12-31", "fees"), "2026-02", nil},
		{"each scope has its own base", redeem("2026-01-01", "tenth", "tenth-of-fees", "tenth-of-usage"), "2026-01",
			[]Discount{{"tenth", 400}, {"tenth-of-fees", 200}, {"tenth-of-usage", 150}}},
		{"a later amount gets what is left", redeem("2026-01-01", "most", "fees"), "2026-01",
			[]Discount{{"most", 3500}, {"fees", 500}}},
		{"nothing is left", redeem("2026-01-01", "all", "half"), "2026-01", []Discount{{"all", 4000}}},
		{"order of events, cut to what is left", redeem("2026-01-01", "half", "usage", "fees"), "2026-01",
			[]Discount{{"half", 2000}, {"usage", 1500}, {"fees", 500}}},
		{"discounts of 0 are left out", redeem("2026-01-01", "nothing"), "2026-01", nil},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			period, _ := calendar.ParsePeriod(tt.period)
			if got := Apply(tt.events, coupons, period, lines); !slices.Equal(got, tt.want) {
				t.Errorf("got %v, want %v", got, tt.want)
			}
		})
	}
}
