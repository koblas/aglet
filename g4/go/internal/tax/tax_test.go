package tax

import (
	"testing"

	"tariff/internal/account"
	"tariff/internal/catalog"
)

func TestAssess(t *testing.T) {
	taxes := catalog.New([]catalog.Entry{
		catalog.Tax{Region: "ON", Name: "HST", Rate: 1300},
		catalog.Tax{Region: "ZR", Name: "Zero", Rate: 0},
	})
	if got := Assess(account.Account{Region: "ON"}, taxes, 1350); got == nil || got.Amount != 176 { // 175.5
		t.Errorf("got %+v, want 1.76", got)
	}
	if got := Assess(account.Account{Region: "ZR"}, taxes, 1000); got == nil || got.Amount != 0 {
		t.Errorf("a tax of 0 is %+v, want it to be there", got)
	}
	if got := Assess(account.Account{Region: "ON"}, taxes, 0); got == nil || got.Amount != 0 {
		t.Errorf("the tax on nothing is %+v, want it to be there", got)
	}
	if got := Assess(account.Account{Region: "ON", Exempt: true}, taxes, 1000); got != nil {
		t.Errorf("an exempt account pays %+v", got)
	}
	if got := Assess(account.Account{Region: "XX"}, taxes, 1000); got != nil {
		t.Errorf("a region without tax pays %+v", got)
	}
}
