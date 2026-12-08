# Bank account

Write the operations of a simple bank account. Every operation returns a new account (or two)
and never changes its input; a failed operation reports why.

An account has an `id`, a `balance` and an `overdraft`: the balance may go below zero, but never
below `-overdraft`. `overdraft` is never negative. All amounts are whole numbers of cents.

- `deposit(account, amount)` adds `amount` to the balance.
- `withdraw(account, amount)` subtracts `amount` from the balance.
- `transfer(from, to, amount)` withdraws `amount` from `from` and deposits it into `to`, and
  returns both updated accounts, `from` first.
- `apply(account, ops)` applies a list of operations in order, each a credit (a deposit) or a
  debit (a withdrawal). It stops at the first operation that fails and reports its index
  (counted from 0) and its error; the account is then not returned at all.

Errors:

- `InvalidAmount(amount)`: the amount is zero or negative.
- `InsufficientFunds(shortfall)`: the withdrawal would take the balance below `-overdraft`.
  `shortfall` is how many cents are missing: `amount - (balance + overdraft)`.
- `SameAccount`: `transfer` was given two accounts with the same `id`.

`transfer` checks in this order: same account, then the amount, then the funds of `from`.
`withdraw` checks the amount before the funds.

Examples, writing an account as `(id, balance, overdraft)`:

- `withdraw(("a", 100, 0), 30)` gives `("a", 70, 0)`.
- `withdraw(("a", 100, 50), 180)` fails with `InsufficientFunds(30)`.
- `apply(("a", 0, 0), [credit 50, debit 20, debit 40])` fails at index 2 with
  `InsufficientFunds(10)`.

## AGL

```agl
type Account = { id: String, balance: Int, overdraft: Int }

type BankError =
  | InvalidAmount(amount: Int)
  | InsufficientFunds(shortfall: Int)
  | SameAccount

type Op =
  | Credit(amount: Int)
  | Debit(amount: Int)

type OpFailed = { index: Natural, reason: BankError }

fn deposit(account: Account, amount: Int) -> Result<Account, BankError>

fn withdraw(account: Account, amount: Int) -> Result<Account, BankError>

fn transfer(from: Account; to: Account, amount: Int) -> Result<(Account, Account), BankError>

fn apply(account: Account, ops: List<Op>) -> Result<Account, OpFailed>
```

## Go

```go
type Account struct {
	ID        string
	Balance   int
	Overdraft int
}

// BankError is one of InvalidAmount, InsufficientFunds or SameAccount,
// always as a value, never a pointer.
type BankError interface {
	error
	isBankError()
}

type InvalidAmount struct{ Amount int }

type InsufficientFunds struct{ Shortfall int }

type SameAccount struct{}

func (InvalidAmount) isBankError()
func (InsufficientFunds) isBankError()
func (SameAccount) isBankError()
func (e InvalidAmount) Error() string
func (e InsufficientFunds) Error() string
func (e SameAccount) Error() string

// Op is Credit or Debit.
type Op interface{ isOp() }

type Credit struct{ Amount int }

type Debit struct{ Amount int }

func (Credit) isOp()
func (Debit) isOp()

// OpFailed is the error of Apply, as a value.
type OpFailed struct {
	Index  int
	Reason BankError
}

func (e OpFailed) Error() string

func Deposit(account Account, amount int) (Account, error)

func Withdraw(account Account, amount int) (Account, error)

func Transfer(from, to Account, amount int) (Account, Account, error)

func Apply(account Account, ops []Op) (Account, error)
```
