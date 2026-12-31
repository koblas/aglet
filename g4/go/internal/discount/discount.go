// Package discount works out what an account's coupons take off an invoice.
package discount

import (
	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/money"
	"tariff/internal/never"
)

// Subtotals is the lines of an invoice added up by what they are for. Usage
// includes minimum lines.
type Subtotals struct {
	Fees, Usage, Extra money.Cents
}

// All is the sum of every line.
//
//profile:pure
func (s Subtotals) All() money.Cents { return s.Fees + s.Usage + s.Extra }

// Plus returns the sums of s and other.
//
//profile:pure
func (s Subtotals) Plus(other Subtotals) Subtotals {
	return Subtotals{
		Fees:  s.Fees + other.Fees,
		Usage: s.Usage + other.Usage,
		Extra: s.Extra + other.Extra,
	}
}

func (s Subtotals) in(scope catalog.CouponScope) money.Cents {
	switch scope {
	case catalog.ScopeFees:
		return s.Fees
	case catalog.ScopeUsage:
		return s.Usage
	case catalog.ScopeAll:
	}
	return s.All()
}

// Discount is what one coupon takes off. Amount is above 0.
type Discount struct {
	Coupon catalog.CouponID
	Amount money.Cents
}

// Apply returns the discounts of a month, in the order in which events redeem
// the coupons. Together they are no more than all lines.
//
//profile:pure
func Apply(events []account.Event, coupons *catalog.Catalog, period calendar.Period, lines Subtotals) []Discount {
	var discounts []Discount
	left := lines.All()
	for _, event := range events {
		redeem, ok := event.Action.(account.Redeem)
		if !ok {
			continue
		}
		coupon := coupons.Coupon(redeem.Coupon)
		if !counts(coupon, event.On.Period(), period) {
			continue
		}
		amount := takenOff(coupon.Value, min(lines.in(coupon.Scope), left))
		if amount == 0 {
			continue
		}
		left -= amount
		discounts = append(discounts, Discount{Coupon: coupon.ID, Amount: amount})
	}
	return discounts
}

// counts reports whether a coupon redeemed in one month still counts in
// another.
func counts(coupon catalog.Coupon, redeemed, period calendar.Period) bool {
	if period < redeemed {
		return false
	}
	hasEnd := coupon.Months != 0
	return !hasEnd || period < redeemed+calendar.Period(coupon.Months)
}

// takenOff returns what a coupon takes off an amount.
//
//profile:requires 0 <= base && base < 1<<40 && valid(value)
//profile:ensures  0 <= off && off <= base
func takenOff(value catalog.CouponValue, base money.Cents) (off money.Cents) {
	switch v := value.(type) {
	case catalog.PercentOff:
		return money.Percent(v).Of(base)
	case catalog.AmountOff:
		return min(money.Cents(v), base)
	}
	return never.Value[money.Cents](value)
}

// valid reports whether a coupon's value is in the range that the input may
// have.
func valid(value catalog.CouponValue) bool { //nolint:unused // A contract uses it.
	switch v := value.(type) {
	case catalog.PercentOff:
		return money.Percent(v).Valid()
	case catalog.AmountOff:
		return v >= 0
	}
	return never.Value[bool](value)
}
