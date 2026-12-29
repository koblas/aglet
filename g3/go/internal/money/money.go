// Package money holds amounts, rates and percentages as whole numbers, with
// their rounding and their text.
package money

import (
	"fmt"
	"strconv"
	"strings"
)

// Cents is an amount in hundredths of the currency unit.
type Cents int64

// Rate is a price for one unit, in millionths of the currency unit.
type Rate int64

// Percent is a percentage in hundredths of a percent.
type Percent int64

const (
	ratePerCent    = 10_000 // millionths of a unit in one cent
	percentOfWhole = 10_000 // hundredths of a percent in the whole
	maxPercent     = Percent(percentOfWhole)
)

// DivRound returns n/d as the nearest integer, halves up. Neither may be
// negative, and d may not be 0.
func DivRound(n, d int64) int64 {
	return (2*n + d) / (2 * d)
}

// Prorate returns the share part/whole of c, rounded.
func (c Cents) Prorate(part, whole int) Cents {
	return Cents(DivRound(int64(c)*int64(part), int64(whole)))
}

// String prints c with two decimals and a sign only when it is negative.
func (c Cents) String() string {
	sign := ""
	if c < 0 {
		sign, c = "-", -c
	}
	return fmt.Sprintf("%s%d.%02d", sign, c/100, c%100)
}

// Of returns the share p of c, rounded.
func (p Percent) Of(c Cents) Cents {
	return Cents(DivRound(int64(c)*int64(p), percentOfWhole))
}

// String prints p with two decimals and a percent sign.
func (p Percent) String() string {
	return fmt.Sprintf("%d.%02d%%", p/100, p%100)
}

// Cost is an unrounded sum of units times rates. Add up everything one line
// is charged for before rounding it.
type Cost int64

// Times returns the cost of units at rate r.
func (r Rate) Times(units int64) Cost {
	return Cost(units * int64(r))
}

// Round returns the cost as an amount.
func (c Cost) Round() Cents {
	return Cents(DivRound(int64(c), ratePerCent))
}

// String prints r without the zeros that end its decimals.
func (r Rate) String() string {
	text := fmt.Sprintf("%d.%06d", r/1_000_000, r%1_000_000)
	return strings.TrimSuffix(strings.TrimRight(text, "0"), ".")
}

// ParseCents reads 1 to 7 digits, a point and 2 digits.
func ParseCents(s string) (Cents, bool) {
	if !strings.Contains(s, ".") {
		return 0, false
	}
	n, ok := parseDecimal(s, 7, 2, 2)
	return Cents(n), ok
}

// ParseRate reads 1 to 3 digits, then optionally a point and 1 to 6 digits.
func ParseRate(s string) (Rate, bool) {
	n, ok := parseDecimal(s, 3, 1, 6)
	return Rate(n), ok
}

// ParsePercent reads 1 to 3 digits, then optionally a point and 1 or 2
// digits. More than 100 is refused.
func ParsePercent(s string) (Percent, bool) {
	n, ok := parseDecimal(s, 3, 1, 2)
	return Percent(n), ok && Percent(n) <= maxPercent
}

// parseDecimal reads up to maxWhole digits and, after a point, minFrac to
// maxFrac more. The result is scaled by 10 to the power of maxFrac.
func parseDecimal(s string, maxWhole, minFrac, maxFrac int) (int64, bool) {
	whole, frac, hasPoint := strings.Cut(s, ".")
	if !IsDigits(whole) || len(whole) > maxWhole {
		return 0, false
	}
	if hasPoint && (!IsDigits(frac) || len(frac) < minFrac || len(frac) > maxFrac) {
		return 0, false
	}
	scaled := whole + frac + strings.Repeat("0", maxFrac-len(frac))
	n, err := strconv.ParseInt(scaled, 10, 64)
	return n, err == nil
}

// IsDigits reports whether s is one or more of the digits 0 to 9.
func IsDigits(s string) bool {
	return s != "" && strings.Trim(s, "0123456789") == ""
}
