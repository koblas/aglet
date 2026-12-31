package dataset

import (
	"testing"

	"tariff/internal/account"
)

func TestAccount(t *testing.T) {
	data := Dataset{Accounts: []account.Account{{ID: "a"}, {ID: "b"}, {ID: "d", Name: "D"}}}
	if a, ok := data.Account("d"); !ok || a.Name != "D" {
		t.Errorf("got %v, %t", a, ok)
	}
	if _, ok := data.Account("c"); ok {
		t.Error("c is found")
	}
}
