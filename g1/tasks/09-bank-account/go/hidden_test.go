package g1task

import (
	"reflect"
	"testing"
)

func hiddenAcct(id string, balance, overdraft int) Account {
	return Account{ID: id, Balance: balance, Overdraft: overdraft}
}

func hiddenOk(t *testing.T, got Account, err error, want Account) {
	t.Helper()
	if err != nil || got != want {
		t.Errorf("got %v, %v; want %v", got, err, want)
	}
}

func hiddenErr(t *testing.T, err error, want error) {
	t.Helper()
	if !reflect.DeepEqual(err, want) {
		t.Errorf("got error %#v, want %#v", err, want)
	}
}

func TestDepositAdds(t *testing.T) {
	got, err := Deposit(hiddenAcct("a", 100, 0), 25)
	hiddenOk(t, got, err, hiddenAcct("a", 125, 0))
}

func TestDepositRejectsNonPositive(t *testing.T) {
	_, err := Deposit(hiddenAcct("a", 100, 0), 0)
	hiddenErr(t, err, InvalidAmount{0})
	_, err = Deposit(hiddenAcct("a", 100, 0), -5)
	hiddenErr(t, err, InvalidAmount{-5})
}

func TestWithdrawSubtracts(t *testing.T) {
	got, err := Withdraw(hiddenAcct("a", 100, 0), 30)
	hiddenOk(t, got, err, hiddenAcct("a", 70, 0))
	got, err = Withdraw(hiddenAcct("a", 100, 0), 100)
	hiddenOk(t, got, err, hiddenAcct("a", 0, 0))
}

func TestWithdrawIntoOverdraft(t *testing.T) {
	got, err := Withdraw(hiddenAcct("a", 100, 50), 150)
	hiddenOk(t, got, err, hiddenAcct("a", -50, 50))
	got, err = Withdraw(hiddenAcct("a", -20, 50), 10)
	hiddenOk(t, got, err, hiddenAcct("a", -30, 50))
}

func TestWithdrawInsufficient(t *testing.T) {
	_, err := Withdraw(hiddenAcct("a", 100, 50), 180)
	hiddenErr(t, err, InsufficientFunds{30})
	_, err = Withdraw(hiddenAcct("a", 10, 0), 11)
	hiddenErr(t, err, InsufficientFunds{1})
}

func TestWithdrawChecksAmountFirst(t *testing.T) {
	_, err := Withdraw(hiddenAcct("a", 0, 0), -3)
	hiddenErr(t, err, InvalidAmount{-3})
}

func TestTransferMovesMoney(t *testing.T) {
	a, b, err := Transfer(hiddenAcct("a", 100, 0), hiddenAcct("b", 5, 0), 40)
	if err != nil || a != hiddenAcct("a", 60, 0) || b != hiddenAcct("b", 45, 0) {
		t.Errorf("got %v, %v, %v", a, b, err)
	}
}

func TestTransferErrorsInOrder(t *testing.T) {
	_, _, err := Transfer(hiddenAcct("a", 0, 0), hiddenAcct("a", 0, 0), -1)
	hiddenErr(t, err, SameAccount{})
	_, _, err = Transfer(hiddenAcct("a", 0, 0), hiddenAcct("b", 0, 0), 0)
	hiddenErr(t, err, InvalidAmount{0})
	_, _, err = Transfer(hiddenAcct("a", 10, 5), hiddenAcct("b", 0, 0), 20)
	hiddenErr(t, err, InsufficientFunds{5})
}

func TestApplyRunsAll(t *testing.T) {
	got, err := Apply(hiddenAcct("a", 0, 0), []Op{Credit{50}, Debit{20}, Credit{5}})
	hiddenOk(t, got, err, hiddenAcct("a", 35, 0))
	got, err = Apply(hiddenAcct("a", 7, 0), nil)
	hiddenOk(t, got, err, hiddenAcct("a", 7, 0))
}

func TestApplyStopsAtFirstFailure(t *testing.T) {
	_, err := Apply(hiddenAcct("a", 0, 0), []Op{Credit{50}, Debit{20}, Debit{40}, Credit{0}})
	hiddenErr(t, err, OpFailed{2, InsufficientFunds{10}})
	_, err = Apply(hiddenAcct("a", 0, 0), []Op{Credit{1}, Credit{-2}})
	hiddenErr(t, err, OpFailed{1, InvalidAmount{-2}})
}
