package invoice_test

import (
	"fmt"
	"slices"
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/timeline"
)

const prices = `meter id=z name=Zed unit=call
meter id=a name=Ay unit=call
plan id=p name=P fee=31.00 trial=10 minimum=31.00
plan id=q name=Q fee=0.00
charge plan=p meter=z model=flat rate=1
charge plan=p meter=a model=flat rate=1 included=100
coupon id=five kind=amount value=5.00
tax region=ON name=HST rate=10
`

func customer(t *testing.T, events, usage string) *invoice.Customer {
	t.Helper()
	data := datatest.Load(t, prices, "account id=a name=A region=ON terms=10\n"+events, usage)
	return &invoice.Customer{
		Account:  data.Accounts[0],
		Events:   data.Events["a"],
		Segments: timeline.Segments(data.Events["a"], data.Catalog),
		Catalog:  data.Catalog,
		Usage:    data.Usage,
	}
}

func period(s string) calendar.Period {
	p, _ := calendar.ParsePeriod(s)
	return p
}

func TestLines(t *testing.T) {
	tests := []struct {
		name, events, usage string
		want                []string
	}{
		{
			name:   "minimum is for the charged days only, usage lines are in catalog order",
			events: "subscribe account=a on=2026-01-01 plan=p seats=2",
			usage: "use id=1 account=a meter=a on=2026-01-20 qty=5\nuse id=2 account=a meter=z on=2026-01-20 qty=3\n" +
				"use id=3 account=a meter=z on=2026-01-10 qty=50\n",
			want: []string{
				"P, 2 seats, 21 of 31 days 42.00", "Zed: 3 call, 0 included 3.00",
				"Ay: 5 call, 100 included 0.00", "P: minimum usage 18.00",
			},
		},
		{
			name:   "all trial days give no line but an extra",
			events: "subscribe account=a on=2026-01-25 plan=p\nextra account=a on=2026-01-31 amount=0.00 text=Setup",
			want:   []string{"Setup 0.00"},
		},
		{
			name:   "a fee of 0 is a line",
			events: "subscribe account=a on=2026-01-31 plan=q",
			want:   []string{"Q, 1 seat, 1 of 31 days 0.00"},
		},
		{
			name:   "usage that meets the minimum",
			events: "subscribe account=a on=2025-01-01 plan=p",
			usage:  "use id=1 account=a meter=z on=2026-01-20 qty=31\n",
			want:   []string{"P, 1 seat, 31 of 31 days 31.00", "Zed: 31 call, 0 included 31.00"},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			inv, ok := customer(t, tt.events, tt.usage).Invoice(period("2026-01"), 0)
			if !ok {
				t.Fatal("no invoice")
			}
			var got []string
			for _, line := range inv.Lines {
				got = append(got, fmt.Sprint(line.Text(), " ", line.Cost()))
			}
			if !slices.Equal(got, tt.want) {
				t.Errorf("got %q, want %q", got, tt.want)
			}
		})
	}
}

func TestTotals(t *testing.T) {
	c := customer(t, "extra account=a on=2026-01-01 amount=25.00 text=X\nredeem account=a on=2026-01-01 coupon=five\n", "")
	tests := []struct{ credit, used, due money.Cents }{{0, 0, 2200}, {700, 700, 1500}, {9900, 2200, 0}}
	for _, tt := range tests {
		inv, ok := c.Invoice(period("2026-01"), tt.credit)
		if !ok {
			t.Fatal("no invoice")
		}
		if inv.Subtotal != 2500 || inv.Taxable != 2000 || inv.TaxAmount() != 200 || inv.Total != 2200 {
			t.Errorf("got %+v", inv)
		}
		if inv.Credit != tt.used || inv.Due != tt.due {
			t.Errorf("credit %s: used %s, due %s", tt.credit, inv.Credit, inv.Due)
		}
	}
	inv, ok := c.Invoice(period("2026-01"), 0)
	if !ok {
		t.Fatal("no invoice")
	}
	inv.Place = 12
	if inv.Number() != "2026-01/0012" || inv.Issued().String() != "2026-02-01" || inv.Payable().String() != "2026-02-11" {
		t.Errorf("got %s, %s, %s", inv.Number(), inv.Issued(), inv.Payable())
	}
	if _, ok := c.Invoice(period("2026-02"), 0); ok {
		t.Error("a month without lines has an invoice")
	}
}

func TestLinesGoByPartWithExtrasLast(t *testing.T) {
	data := datatest.Load(t, `meter id=api name="API calls" unit=call
plan id=pro name=Pro fee=31.00
plan id=team name=Team fee=62.00 minimum=10.00
charge plan=pro meter=api model=flat rate=0.01 included=100
charge plan=team meter=api model=graduated tiers=100:0.02,*:0.01
tax region=ON name=HST rate=10
`, `account id=a name=A region=ON exempt=yes
extra account=a on=2026-01-01 amount=5.00 text="Setup, on site"
subscribe account=a on=2026-01-01 plan=pro
change account=a on=2026-01-11 plan=team seats=2
`, "use id=1 account=a meter=api on=2026-01-20 qty=300\nuse id=2 account=a meter=api on=2026-01-05 qty=400\n")
	c := &invoice.Customer{
		Account:  data.Accounts[0],
		Events:   data.Events["a"],
		Segments: timeline.Segments(data.Events["a"], data.Catalog),
		Catalog:  data.Catalog,
		Usage:    data.Usage,
	}
	inv, ok := c.Invoice(period("2026-01"), 0)
	if !ok {
		t.Fatal("no invoice")
	}
	var got []string
	for _, line := range inv.Lines {
		plan, hasPlan := invoice.PlanOf(line)
		got = append(got, fmt.Sprintf("%s = %s (%s, %t)", line.Text(), line.Cost(), plan, hasPlan))
	}
	want := []string{
		"Pro, 1 seat, 10 of 31 days = 10.00 (pro, true)",
		"API calls: 400 call, 32 included = 3.68 (pro, true)",
		"Team, 2 seats, 21 of 31 days = 84.00 (team, true)",
		"API calls: 300 call, 0 included = 4.00 (team, true)",
		"Team: minimum usage = 2.77 (team, true)",
		"Setup, on site = 5.00 (, false)",
	}
	if !slices.Equal(got, want) {
		t.Errorf("got %q, want %q", got, want)
	}
	if inv.Tax != nil || inv.Total != inv.Taxable {
		t.Errorf("an exempt account pays %+v", inv.Tax)
	}
}

func TestAPlaceIsNeverCut(t *testing.T) {
	for place, want := range map[int]string{7: "2026-01/0007", 12345: "2026-01/12345"} {
		if got := (&invoice.Invoice{Period: period("2026-01"), Place: place}).Number(); got != want {
			t.Errorf("got %s, want %s", got, want)
		}
	}
}
