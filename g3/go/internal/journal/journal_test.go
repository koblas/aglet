package journal

import (
	"slices"
	"testing"

	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/discount"
	"tariff/internal/invoice"
	"tariff/internal/tax"
)

func sample() *invoice.Invoice {
	return &invoice.Invoice{
		Account: account.Account{ID: "a", Region: "ON"},
		Lines: []invoice.Line{
			invoice.FeeLine{Amount: 1000},
			invoice.MinimumLine{Least: 500, Used: 100},
		},
		Discounts: []discount.Discount{{Coupon: "x", Amount: 300}, {Coupon: "y", Amount: 100}},
		Tax:       &tax.Assessment{Tax: catalog.Tax{Region: "ON"}, Amount: 130},
		Credit:    30,
		Due:       1100,
	}
}

func TestPost(t *testing.T) {
	entry, err := Post(sample())
	want := []Posting{
		{Debit, "receivable", 1100}, {Debit, "account-credit", 30}, {Debit, "discounts", 400},
		{Credit, "revenue-fees", 1000}, {Credit, "revenue-usage", 400}, {Credit, "tax-ON", 130},
	}
	if err != nil || !slices.Equal(entry.Postings, want) {
		t.Errorf("got %v, %v, want %v", entry.Postings, err, want)
	}
}

func TestPostRefusesADifference(t *testing.T) {
	inv := sample()
	inv.Due++
	if _, err := Post(inv); err == nil {
		t.Error("an entry that does not balance is accepted")
	}
}
