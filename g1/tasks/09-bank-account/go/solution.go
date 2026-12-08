package g1task

import "fmt"

type Account struct {
	ID        string
	Balance   int
	Overdraft int
}

type BankError interface {
	error
	isBankError()
}

type InvalidAmount struct{ Amount int }

type InsufficientFunds struct{ Shortfall int }

type SameAccount struct{}

func (InvalidAmount) isBankError()     {}
func (InsufficientFunds) isBankError() {}
func (SameAccount) isBankError()       {}

func (e InvalidAmount) Error() string     { return fmt.Sprintf("invalid amount %d", e.Amount) }
func (e InsufficientFunds) Error() string { return fmt.Sprintf("short by %d", e.Shortfall) }
func (e SameAccount) Error() string       { return "same account" }

type Op interface{ isOp() }

type Credit struct{ Amount int }

type Debit struct{ Amount int }

func (Credit) isOp() {}
func (Debit) isOp()  {}

type OpFailed struct {
	Index  int
	Reason BankError
}

func (e OpFailed) Error() string { return fmt.Sprintf("op %d: %v", e.Index, e.Reason) }

func Deposit(account Account, amount int) (Account, error) {
	if amount <= 0 {
		return account, InvalidAmount{amount}
	}
	account.Balance += amount
	return account, nil
}

func Withdraw(account Account, amount int) (Account, error) {
	if amount <= 0 {
		return account, InvalidAmount{amount}
	}
	available := account.Balance + account.Overdraft
	if amount > available {
		return account, InsufficientFunds{amount - available}
	}
	account.Balance -= amount
	return account, nil
}

func Transfer(from, to Account, amount int) (Account, Account, error) {
	if from.ID == to.ID {
		return from, to, SameAccount{}
	}
	source, err := Withdraw(from, amount)
	if err != nil {
		return from, to, err
	}
	target, err := Deposit(to, amount)
	if err != nil {
		return from, to, err
	}
	return source, target, nil
}

func Apply(account Account, ops []Op) (Account, error) {
	for i, op := range ops {
		var err error
		switch op := op.(type) {
		case Credit:
			account, err = Deposit(account, op.Amount)
		case Debit:
			account, err = Withdraw(account, op.Amount)
		}
		if err != nil {
			return Account{}, OpFailed{i, err.(BankError)}
		}
	}
	return account, nil
}
