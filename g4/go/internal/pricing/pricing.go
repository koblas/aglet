// Package pricing applies a price model to a quantity.
package pricing

import (
	"fmt"

	"tariff/internal/catalog"
	"tariff/internal/fields"
	"tariff/internal/money"
	"tariff/internal/never"
)

// Quote is what a quantity costs, and the steps that led there.
type Quote struct {
	Amount money.Cents
	Steps  []Step
}

// Step is one step of working out an amount: a FlatStep, TierStep,
// GraduatedStep, VolumeStep or PackageStep. Its text is what explain prints.
//
//sumtype:decl
type Step interface {
	fmt.Stringer
	isStep()
}

type (
	// FlatStep prices all units at one rate.
	FlatStep struct {
		Units  int64
		Rate   money.Rate
		Amount money.Cents
	}
	// TierStep is the units that one tier takes. Tier counts from 1.
	TierStep struct {
		Tier  int
		Units int64
		Rate  money.Rate
	}
	// GraduatedStep is the sum of the tiers.
	GraduatedStep struct{ Amount money.Cents }
	// VolumeStep prices all units at the rate of their tier.
	VolumeStep struct {
		Units  int64
		Rate   money.Rate
		Amount money.Cents
	}
	// PackageStep prices whole packages.
	PackageStep struct {
		Packages int64
		Price    money.Cents
		Amount   money.Cents
	}
)

func (FlatStep) isStep()      {}
func (TierStep) isStep()      {}
func (GraduatedStep) isStep() {}
func (VolumeStep) isStep()    {}
func (PackageStep) isStep()   {}

//profile:pure
func (s FlatStep) String() string {
	return fmt.Sprintf("flat %d x %s = %s", s.Units, s.Rate, s.Amount)
}

//profile:pure
func (s TierStep) String() string {
	return fmt.Sprintf("tier %d: %d x %s", s.Tier, s.Units, s.Rate)
}

//profile:pure
func (s GraduatedStep) String() string {
	return fmt.Sprintf("graduated = %s", s.Amount)
}

//profile:pure
func (s VolumeStep) String() string {
	return fmt.Sprintf("volume %d x %s = %s", s.Units, s.Rate, s.Amount)
}

//profile:pure
func (s PackageStep) String() string {
	return fmt.Sprintf("package %d x %s = %s", s.Packages, s.Price, s.Amount)
}

// Price returns what a billable quantity costs under a model.
//
//profile:pure
func Price(model catalog.Model, units int64) Quote {
	switch m := model.(type) {
	case catalog.Flat:
		amount := m.Rate.Times(units).Round()
		return Quote{Amount: amount, Steps: []Step{FlatStep{Units: units, Rate: m.Rate, Amount: amount}}}
	case catalog.Graduated:
		return graduated(m.Tiers, units)
	case catalog.Volume:
		rate := tierOf(m.Tiers, units).Rate
		amount := rate.Times(units).Round()
		return Quote{Amount: amount, Steps: []Step{VolumeStep{Units: units, Rate: rate, Amount: amount}}}
	case catalog.Package:
		packages := (units + m.Size - 1) / m.Size
		amount := money.Cents(packages) * m.Price
		return Quote{Amount: amount, Steps: []Step{PackageStep{Packages: packages, Price: m.Price, Amount: amount}}}
	}
	return never.Value[Quote](model)
}

// graduated rounds once, over the sum of all tiers.
func graduated(tiers []fields.Tier, units int64) Quote {
	var steps []Step
	var cost money.Cost
	below := int64(0)
	for i, tier := range tiers {
		taken := min(units, tier.Bound) - below
		if taken <= 0 {
			break
		}
		cost += tier.Rate.Times(taken)
		steps = append(steps, TierStep{Tier: i + 1, Units: taken, Rate: tier.Rate})
		below = tier.Bound
	}
	amount := cost.Round()
	return Quote{Amount: amount, Steps: append(steps, GraduatedStep{Amount: amount})}
}

// tierOf returns the first tier whose bound is not below units. The last tier
// has no bound, so there always is one.
func tierOf(tiers []fields.Tier, units int64) fields.Tier {
	for _, tier := range tiers {
		if units <= tier.Bound {
			return tier
		}
	}
	return tiers[len(tiers)-1]
}
