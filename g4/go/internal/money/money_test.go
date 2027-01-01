package money

import (
	"math/rand/v2"
	"testing"
)

func TestDivRoundTakesHalvesUp(t *testing.T) {
	tests := []struct{ n, d, want int64 }{
		{0, 7, 0}, {1, 2, 1}, {1, 3, 0}, {2, 3, 1}, {5, 10, 1}, {4, 10, 0}, {3, 2, 2}, {15, 10, 2},
	}
	for _, tt := range tests {
		if got := DivRound(tt.n, tt.d); got != tt.want {
			t.Errorf("DivRound(%d, %d) = %d, want %d", tt.n, tt.d, got, tt.want)
		}
	}
}

func TestParseCents(t *testing.T) {
	valid := map[string]Cents{"0.00": 0, "49.00": 4900, "0000001.05": 105, "9999999.99": 999999999}
	for text, want := range valid {
		if got, ok := ParseCents(text); !ok || got != want {
			t.Errorf("ParseCents(%q) = %d, %t, want %d", text, got, ok, want)
		}
	}
	for _, text := range []string{"", "49", "49.", "4 9.00", "1.2.3", "49.0", "49.000", ".50", "-1.00", "+1.00", "00000001.05", "1.0.0", "1.0a"} {
		if _, ok := ParseCents(text); ok {
			t.Errorf("ParseCents(%q) is accepted", text)
		}
	}
}

func TestParseRate(t *testing.T) {
	valid := map[string]Rate{"0": 0, "2": 2_000_000, "0.0025": 2500, "999.999999": 999_999_999, "007.5": 7_500_000}
	for text, want := range valid {
		if got, ok := ParseRate(text); !ok || got != want {
			t.Errorf("ParseRate(%q) = %d, %t, want %d", text, got, ok, want)
		}
	}
	for _, text := range []string{"", "1000", "1.", ".5", "0.0000001", "1e3", "x"} {
		if _, ok := ParseRate(text); ok {
			t.Errorf("ParseRate(%q) is accepted", text)
		}
	}
}

func TestParsePercent(t *testing.T) {
	valid := map[string]Percent{"13": 1300, "12.5": 1250, "14.98": 1498, "100": 10000, "100.00": 10000}
	for text, want := range valid {
		if got, ok := ParsePercent(text); !ok || got != want {
			t.Errorf("ParsePercent(%q) = %d, %t, want %d", text, got, ok, want)
		}
	}
	for _, text := range []string{"100.01", "101", "1.234", "", "-5"} {
		if _, ok := ParsePercent(text); ok {
			t.Errorf("ParsePercent(%q) is accepted", text)
		}
	}
}

func TestText(t *testing.T) {
	tests := []struct {
		got, want string
	}{
		{Cents(120450).String(), "1204.50"},
		{Cents(-5).String(), "-0.05"},
		{Cents(5).String(), "0.05"},
		{Cents(-4477).String(), "-44.77"},
		{Cents(0).String(), "0.00"},
		{Percent(1300).String(), "13.00%"},
		{Percent(5).String(), "0.05%"},
		{Percent(1498).String(), "14.98%"},
		{Rate(999).String(), "0.000999"},
		{Rate(50_000).String(), "0.05"},
		{Rate(2_000_000).String(), "2"},
		{Rate(10_000_000).String(), "10"},
		{Rate(0).String(), "0"},
	}
	for _, tt := range tests {
		if tt.got != tt.want {
			t.Errorf("got %q, want %q", tt.got, tt.want)
		}
	}
}

func TestLargestCostFits(t *testing.T) {
	const units, rate = 1_000_000_000, Rate(999_999_999)
	if got, want := rate.Times(units).Round(), Cents(99_999_999_900_000); got != want {
		t.Errorf("got %d, want %d", got, want)
	}
}

func TestProrateAndPercentRoundOnce(t *testing.T) {
	if got := Cents(14700).Prorate(15, 31); got != 7113 {
		t.Errorf("Prorate = %d, want 7113", got)
	}
	if got := Percent(1250).Of(4); got != 1 { // 0.5 cents
		t.Errorf("Of = %d, want 1", got)
	}
}

func TestCostAndPercentageAmounts(t *testing.T) {
	if got := Rate(1500).Times(3494).Round(); got != 524 { // 5.241
		t.Errorf("3494 x 0.0015 = %s, want 5.24", got)
	}
	if got := Percent(1250).Of(1000); got != 125 {
		t.Errorf("12.5%% of 10.00 = %s, want 1.25", got)
	}
}

func TestEveryAmountReadsBack(t *testing.T) {
	random := rand.New(rand.NewPCG(1, 2))
	for range 1000 {
		want := Cents(random.Int64N(1_000_000_000))
		if got, ok := ParseCents(want.String()); !ok || got != want {
			t.Errorf("%s reads back as %s, %t", want, got, ok)
		}
	}
}
