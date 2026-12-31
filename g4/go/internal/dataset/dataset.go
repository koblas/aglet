// Package dataset holds the whole input of a run once it has been checked.
package dataset

import (
	"cmp"
	"slices"

	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/usage"
)

// Dataset is an input without problems. Accounts are in the order of their
// ids, and the events of each account in the order they take effect.
type Dataset struct {
	Catalog  *catalog.Catalog
	Accounts []account.Account
	Events   map[account.ID][]account.Event
	Alerts   []account.Alert
	Usage    *usage.Log
}

// Account finds an account by its id.
//
//profile:pure
func (d *Dataset) Account(id account.ID) (account.Account, bool) {
	i, ok := slices.BinarySearchFunc(d.Accounts, id, func(a account.Account, id account.ID) int {
		return cmp.Compare(a.ID, id)
	})
	if !ok {
		return account.Account{}, false
	}
	return d.Accounts[i], true
}
