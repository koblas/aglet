// Package discount works out what an account's coupons take off an invoice.
package discount

import (
	"fmt"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/money"
)

// Subtotals is the lines of an invoice added up by what they are for. Usage
// includes minimum lines.
type Subtotals struct {
	Fees, Usage, Extra money.Cents
}

// All is the sum of every line.
func (s Subtotals) All() money.Cents { return s.Fees + s.Usage + s.Extra }

// Plus returns the sums of s and other.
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
	default:
		return s.All()
	}
}

// Discount is what one coupon takes off. Amount is above 0.
type Discount struct {
	Coupon catalog.CouponID
	Amount money.Cents
}

// Apply returns the discounts of a month, in the order in which events redeem
// the coupons. Together they are no more than all lines.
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

func takenOff(value catalog.CouponValue, base money.Cents) money.Cents {
	switch v := value.(type) {
	case catalog.PercentOff:
		return money.Percent(v).Of(base)
	case catalog.AmountOff:
		return min(money.Cents(v), base)
	default:
		panic(fmt.Sprintf("discount: unknown coupon value %T", value))
	}
}
