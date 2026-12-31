// Package journal turns invoices into balanced postings.
package journal

import (
	"fmt"

	"tariff/internal/account"
	"tariff/internal/invoice"
	"tariff/internal/money"
)

// Side is the side of a book that a posting is on.
type Side int

// The sides.
const (
	Debit Side = iota
	Credit
)

//profile:pure
func (s Side) String() string {
	if s == Debit {
		return "debit"
	}
	return "credit"
}

// Posting is an amount on one side of a book.
type Posting struct {
	Side   Side
	Book   string
	Amount money.Cents
}

// Entry is the postings of one invoice. None is 0.
type Entry struct {
	Number   string
	Account  account.ID
	Postings []Posting
}

// UnbalancedError is an entry whose debits and credits differ, which is a
// defect of this program.
type UnbalancedError struct {
	Number          string
	Debits, Credits money.Cents
}

//profile:pure
func (e *UnbalancedError) Error() string {
	return fmt.Sprintf("internal defect: journal of %s has debits %s and credits %s", e.Number, e.Debits, e.Credits)
}

// Post returns the entry of an invoice. It fails when debits and credits
// differ.
//
//profile:errors *UnbalancedError
//profile:pure
func Post(inv *invoice.Invoice) (Entry, error) {
	sums := inv.Subtotals()
	all := []Posting{
		{Debit, "receivable", inv.Due},
		{Debit, "account-credit", inv.Credit},
		{Debit, "discounts", inv.DiscountTotal()},
		{Credit, "revenue-fees", sums.Fees},
		{Credit, "revenue-usage", sums.Usage},
		{Credit, "revenue-extra", sums.Extra},
		{Credit, "tax-" + string(inv.Account.Region), inv.TaxAmount()},
	}
	entry := Entry{Number: inv.Number(), Account: inv.Account.ID}
	for _, p := range all {
		if p.Amount != 0 {
			entry.Postings = append(entry.Postings, p)
		}
	}
	return entry, entry.checkBalance()
}

func (e Entry) checkBalance() error {
	var debits, credits money.Cents
	for _, p := range e.Postings {
		if p.Side == Debit {
			debits += p.Amount
		} else {
			credits += p.Amount
		}
	}
	if debits != credits {
		return &UnbalancedError{Number: e.Number, Debits: debits, Credits: credits}
	}
	return nil
}
