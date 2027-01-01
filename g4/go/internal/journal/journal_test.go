package journal

import (
	"slices"
	"testing"

	"tariff/internal/account"
	"tariff/internal/discount"
	"tariff/internal/invoice"
	"tariff/internal/money"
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
		Tax:       &tax.Assessment{Region: "ON", Amount: 130},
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

func TestEveryBookHasItsAmount(t *testing.T) {
	entry, err := Post(&invoice.Invoice{
		Account: account.Account{ID: "a", Region: "ON"},
		Lines: []invoice.Line{
			invoice.FeeLine{Amount: 3100}, invoice.MinimumLine{Least: 600}, invoice.ExtraLine{Amount: 300},
		},
		Discounts: []discount.Discount{{Coupon: "half", Amount: 2000}},
		Tax:       &tax.Assessment{Region: "ON", Amount: 200},
		Credit:    200,
		Due:       2000,
	})
	want := []Posting{
		{Debit, "receivable", 2000}, {Debit, "account-credit", 200}, {Debit, "discounts", 2000},
		{Credit, "revenue-fees", 3100}, {Credit, "revenue-usage", 600}, {Credit, "revenue-extra", 300}, {Credit, "tax-ON", 200},
	}
	if err != nil || !slices.Equal(entry.Postings, want) {
		t.Errorf("got %v, %v, want %v", entry.Postings, err, want)
	}
}

func TestPostingsOf0AreLeftOut(t *testing.T) {
	for amount, want := range map[money.Cents][]Posting{
		300: {{Debit, "receivable", 300}, {Credit, "revenue-extra", 300}},
		0:   nil,
	} {
		entry, err := Post(&invoice.Invoice{Lines: []invoice.Line{invoice.ExtraLine{Amount: amount}}, Due: amount})
		if err != nil || !slices.Equal(entry.Postings, want) {
			t.Errorf("%s: got %v, %v, want %v", amount, entry.Postings, err, want)
		}
	}
}
