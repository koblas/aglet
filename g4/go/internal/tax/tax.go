// Package tax works out the tax of an invoice.
package tax

import (
	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/money"
)

// Assessment is the tax an invoice bears. Amount may be 0.
type Assessment struct {
	catalog.Tax
	Amount money.Cents
}

// Assess returns the tax on an amount, or nil when the account is exempt or
// its region has no tax.
//
//profile:pure
func Assess(a account.Account, taxes *catalog.Catalog, taxable money.Cents) *Assessment {
	regional, ok := taxes.Tax(a.Region)
	if !ok || a.Exempt {
		return nil
	}
	return &Assessment{Tax: regional, Amount: regional.Rate.Of(taxable)}
}
