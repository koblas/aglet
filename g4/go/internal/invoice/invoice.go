// Package invoice works out what one account owes for one month.
package invoice

import (
	"fmt"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/discount"
	"tariff/internal/money"
	"tariff/internal/pricing"
	"tariff/internal/rating"
	"tariff/internal/tax"
	"tariff/internal/timeline"
	"tariff/internal/usage"
)

// Invoice is what an account owes for a month. It has at least one line.
type Invoice struct {
	Account   account.Account
	Period    calendar.Period
	Place     int // from 1, among the month's invoices by account id
	Lines     []Line
	Subtotal  money.Cents
	Discounts []discount.Discount
	Taxable   money.Cents
	Tax       *tax.Assessment // nil when the account pays none
	Total     money.Cents
	Credit    money.Cents // the credit used
	Due       money.Cents
}

// Number returns the invoice's number, such as 2026-03/0001.
//
//profile:pure
func (inv *Invoice) Number() string {
	return fmt.Sprintf("%s/%04d", inv.Period, inv.Place)
}

// Issued returns the day the invoice is issued.
//
//profile:pure
func (inv *Invoice) Issued() calendar.Date { return IssueDay(inv.Period) }

// Payable returns the day the invoice is payable.
//
//profile:pure
func (inv *Invoice) Payable() calendar.Date {
	return inv.Issued() + calendar.Date(inv.Account.TermDays)
}

// IssueDay returns the day on which the invoices of a month are issued.
//
//profile:pure
func IssueDay(period calendar.Period) calendar.Date { return (period + 1).First() }

// DiscountTotal returns the sum of the discounts.
//
//profile:pure
func (inv *Invoice) DiscountTotal() money.Cents {
	var sum money.Cents
	for _, d := range inv.Discounts {
		sum += d.Amount
	}
	return sum
}

// TaxAmount returns the tax, 0 when the account pays none.
//
//profile:pure
func (inv *Invoice) TaxAmount() money.Cents {
	if inv.Tax == nil {
		return 0
	}
	return inv.Tax.Amount
}

// Subtotals adds up the invoice's lines by what they are for.
//
//profile:pure
func (inv *Invoice) Subtotals() discount.Subtotals { return Subtotals(inv.Lines) }

// Subtotals adds up lines by what they are for.
//
//profile:pure
func Subtotals(lines []Line) discount.Subtotals {
	var sums discount.Subtotals
	for _, line := range lines {
		switch line.(type) {
		case FeeLine:
			sums.Fees += line.Cost()
		case UsageLine, MinimumLine:
			sums.Usage += line.Cost()
		case ExtraLine:
			sums.Extra += line.Cost()
		}
	}
	return sums
}

// Customer is an account with all that its invoices are made from.
type Customer struct {
	Account  account.Account
	Events   []account.Event
	Segments []timeline.Segment
	Catalog  *catalog.Catalog
	Usage    *usage.Log
}

// Invoice works out the customer's invoice for a month, without its place
// among the others. It uses up to credit of the customer's credit balance, and
// reports false when the month has no lines.
//
//profile:pure
func (c *Customer) Invoice(period calendar.Period, credit money.Cents) (*Invoice, bool) {
	var lines []Line
	for _, part := range timeline.Parts(c.Segments, period) {
		lines = append(lines, c.partLines(part)...)
	}
	lines = append(lines, c.extraLines(period)...)
	if len(lines) == 0 {
		return nil, false
	}
	inv := &Invoice{Account: c.Account, Period: period, Lines: lines}
	sums := Subtotals(lines)
	inv.Subtotal = sums.All()
	inv.Discounts = discount.Apply(c.Events, c.Catalog, period, sums)
	inv.Taxable = inv.Subtotal - inv.DiscountTotal()
	inv.Tax = tax.Assess(c.Account, c.Catalog, inv.Taxable)
	inv.Total = inv.Taxable + inv.TaxAmount()
	inv.Credit = min(credit, inv.Total)
	inv.Due = inv.Total - inv.Credit
	return inv, true
}

func (c *Customer) partLines(part timeline.Part) []Line {
	var lines []Line
	monthDays := part.Period.Days()
	if part.ChargedDays > 0 {
		fee := part.Plan.Fee * money.Cents(part.Seats)
		lines = append(lines, FeeLine{Part: part, Amount: fee.Prorate(part.ChargedDays, monthDays)})
	}
	var used money.Cents
	for _, charge := range c.Catalog.Charges(part.Plan.ID) {
		meter := c.Catalog.Meter(charge.Meter)
		rated, ok := rating.Rate(c.Usage, c.Account.ID, meter, charge, part)
		if !ok {
			continue
		}
		quote := pricing.Price(charge.Model, rated.Billable)
		used += quote.Amount
		lines = append(lines, UsageLine{Part: part, Meter: meter, Charge: charge, Usage: rated, Quote: quote})
	}
	if least := part.Plan.Minimum.Prorate(part.ChargedDays, monthDays); used < least {
		lines = append(lines, MinimumLine{Part: part, Least: least, Used: used})
	}
	return lines
}

func (c *Customer) extraLines(period calendar.Period) []Line {
	var lines []Line
	for _, event := range c.Events {
		if extra, ok := event.Action.(account.Extra); ok && period.Contains(event.On) {
			lines = append(lines, ExtraLine{On: event.On, Description: extra.Text, Amount: extra.Amount})
		}
	}
	return lines
}
