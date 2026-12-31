package pricing

import (
	"slices"
	"testing"

	"tariff/internal/catalog"
	"tariff/internal/fields"
	"tariff/internal/money"
)

func TestPrice(t *testing.T) {
	tiers, _ := fields.Tiers("10:0.5,20:0.25,*:0.1")
	halves, _ := fields.Tiers("1:0.004,*:0.004")
	tests := []struct {
		name  string
		model catalog.Model
		units int64
		want  []string
	}{
		{"flat rounds halves up", catalog.Flat{Rate: 5_000}, 1, []string{"flat 1 x 0.005 = 0.01"}},
		{"flat of nothing", catalog.Flat{Rate: 5_000}, 0, []string{"flat 0 x 0.005 = 0.00"}},
		{"a bound belongs to its tier", catalog.Graduated{Tiers: tiers}, 10, []string{"tier 1: 10 x 0.5", "graduated = 5.00"}},
		{"all tiers", catalog.Graduated{Tiers: tiers}, 25, []string{
			"tier 1: 10 x 0.5", "tier 2: 10 x 0.25", "tier 3: 5 x 0.1", "graduated = 8.00",
		}},
		{"tiers are rounded once", catalog.Graduated{Tiers: halves}, 2, []string{"tier 1: 1 x 0.004", "tier 2: 1 x 0.004", "graduated = 0.01"}},
		{"graduated of nothing", catalog.Graduated{Tiers: tiers}, 0, []string{"graduated = 0.00"}},
		{"volume at a bound", catalog.Volume{Tiers: tiers}, 20, []string{"volume 20 x 0.25 = 5.00"}},
		{"volume above a bound", catalog.Volume{Tiers: tiers}, 21, []string{"volume 21 x 0.1 = 2.10"}},
		{"volume of nothing", catalog.Volume{Tiers: tiers}, 0, []string{"volume 0 x 0.5 = 0.00"}},
		{"a full package", catalog.Package{Size: 500, Price: 250}, 1000, []string{"package 2 x 2.50 = 5.00"}},
		{"a package begun", catalog.Package{Size: 500, Price: 250}, 1001, []string{"package 3 x 2.50 = 7.50"}},
		{"no package", catalog.Package{Size: 500, Price: 250}, 0, []string{"package 0 x 2.50 = 0.00"}},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var got []string
			for _, step := range Price(tt.model, tt.units).Steps {
				got = append(got, step.String())
			}
			if !slices.Equal(got, tt.want) {
				t.Errorf("got %q, want %q", got, tt.want)
			}
		})
	}
}

func TestAmounts(t *testing.T) {
	tiers, _ := fields.Tiers("1000:0.002,10000:0.0015,*:0.000999")
	graduated, volume := catalog.Graduated{Tiers: tiers}, catalog.Volume{Tiers: tiers}
	pack := catalog.Package{Size: 500, Price: 250}
	tests := []struct {
		model  catalog.Model
		units  int64
		amount money.Cents
		steps  []string
	}{
		{catalog.Flat{Rate: 2500}, 2, 1, []string{"flat 2 x 0.0025 = 0.01"}},
		{graduated, 5119, 818, []string{"tier 1: 1000 x 0.002", "tier 2: 4119 x 0.0015", "graduated = 8.18"}},
		{graduated, 1000, 200, []string{"tier 1: 1000 x 0.002", "graduated = 2.00"}},
		{graduated, 10001, 1550, []string{"tier 1: 1000 x 0.002", "tier 2: 9000 x 0.0015", "tier 3: 1 x 0.000999", "graduated = 15.50"}},
		{graduated, 0, 0, []string{"graduated = 0.00"}},
		{volume, 1000, 200, []string{"volume 1000 x 0.002 = 2.00"}},
		{volume, 1001, 150, []string{"volume 1001 x 0.0015 = 1.50"}},
		{volume, 20000, 1998, []string{"volume 20000 x 0.000999 = 19.98"}},
		{pack, 1, 250, []string{"package 1 x 2.50 = 2.50"}},
		{pack, 500, 250, []string{"package 1 x 2.50 = 2.50"}},
		{pack, 501, 500, []string{"package 2 x 2.50 = 5.00"}},
	}
	for _, tt := range tests {
		quote := Price(tt.model, tt.units)
		var steps []string
		for _, step := range quote.Steps {
			steps = append(steps, step.String())
		}
		if quote.Amount != tt.amount || !slices.Equal(steps, tt.steps) {
			t.Errorf("%T of %d: got %s, %q, want %s, %q", tt.model, tt.units, quote.Amount, steps, tt.amount, tt.steps)
		}
	}
}
