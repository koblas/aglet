package invoice

import (
	"fmt"

	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/money"
	"tariff/internal/pricing"
	"tariff/internal/rating"
	"tariff/internal/timeline"
)

// Line is one line of an invoice: a FeeLine, UsageLine, MinimumLine or
// ExtraLine.
//
//sumtype:decl
type Line interface {
	isLine()
	// Text describes the line.
	Text() string
	// Cost is the line's amount.
	Cost() money.Cents
}

// FeeLine is the fee of a plan for the charged days of a part.
type FeeLine struct {
	Part   timeline.Part
	Amount money.Cents
}

// UsageLine is the usage of one meter in a part.
type UsageLine struct {
	Part   timeline.Part
	Meter  catalog.Meter
	Charge catalog.Charge
	Usage  rating.Rated
	Quote  pricing.Quote
}

// MinimumLine makes up what the usage lines of a part, Used, are short of the
// least that they cost, Least.
type MinimumLine struct {
	Part  timeline.Part
	Least money.Cents
	Used  money.Cents
}

// ExtraLine is a charge made once.
type ExtraLine struct {
	On          calendar.Date
	Description string
	Amount      money.Cents
}

func (FeeLine) isLine()     {}
func (UsageLine) isLine()   {}
func (MinimumLine) isLine() {}
func (ExtraLine) isLine()   {}

// Text implements Line.
//
//profile:pure
func (l FeeLine) Text() string {
	return fmt.Sprintf("%s, %s, %d of %d days",
		l.Part.Plan.Name, SeatsText(l.Part.Seats), l.Part.ChargedDays, l.Part.Period.Days())
}

// Text implements Line.
//
//profile:pure
func (l UsageLine) Text() string {
	return fmt.Sprintf("%s: %d %s, %d included", l.Meter.Name, l.Usage.Quantity, l.Meter.Unit, l.Usage.Allowance)
}

// Text implements Line.
//
//profile:pure
func (l MinimumLine) Text() string { return l.Part.Plan.Name + ": minimum usage" }

// Text implements Line.
//
//profile:pure
func (l ExtraLine) Text() string { return l.Description }

// Cost implements Line.
//
//profile:pure
func (l FeeLine) Cost() money.Cents { return l.Amount }

// Cost implements Line.
//
//profile:pure
func (l UsageLine) Cost() money.Cents { return l.Quote.Amount }

// Cost implements Line.
//
//profile:pure
func (l MinimumLine) Cost() money.Cents { return l.Least - l.Used }

// Cost implements Line.
//
//profile:pure
func (l ExtraLine) Cost() money.Cents { return l.Amount }

// PlanOf returns the plan that a line comes from. An extra line has none.
//
//profile:pure
func PlanOf(line Line) (catalog.PlanID, bool) {
	switch l := line.(type) {
	case FeeLine:
		return l.Part.Plan.ID, true
	case UsageLine:
		return l.Part.Plan.ID, true
	case MinimumLine:
		return l.Part.Plan.ID, true
	case ExtraLine:
	}
	return "", false
}

// SeatsText returns a number of seats in words.
//
//profile:pure
func SeatsText(n int) string {
	if n == 1 {
		return "1 seat"
	}
	return fmt.Sprintf("%d seats", n)
}
