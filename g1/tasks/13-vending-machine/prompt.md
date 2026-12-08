# Vending machine

Model a vending machine as a state machine. `step(state, event)` gives the next state and one
output, or an error; on an error the machine stays in the state it was in.

The machine sells three products:

| Code | Price (cents) |
| --- | --- |
| `A1` | 65 |
| `A2` | 100 |
| `B1` | 150 |

It accepts coins of 5, 10, 25 and 100 cents. Its states are `Idle` (no credit),
`Collecting(credit)` (some coins inserted; `credit` is at least 5) and `Broken`.

In `Broken`, `Repair` gives `Idle` with output `Ready`; every other event fails with
`OutOfOrder`. In `Idle` or `Collecting`, with `credit` 0 for `Idle`:

- `Insert(coin)`: a coin that is not accepted fails with `InvalidCoin(coin)`. Otherwise the
  state becomes `Collecting(credit + coin)` and the output is `Credit(credit + coin)`.
- `Choose(code)`: an unknown code fails with `UnknownProduct(code)`; then, if the price is more
  than the credit, it fails with `NotEnoughCredit(price - credit)`. Otherwise the state becomes
  `Idle` and the output is `Vend(code, credit - price)`, the second value being the change.
- `Cancel`: in `Idle` it fails with `NothingToCancel`; otherwise the state becomes `Idle` and
  the output is `Refund(credit)`.
- `Fault`: the state becomes `Broken` and the output is `Refund(credit)` (so `Refund(0)` from
  `Idle`).
- `Repair`: fails with `NotBroken`.

`run(events)` starts in `Idle` and steps through `events` in order. An event that fails is
skipped: it changes nothing and has no output. It returns the final state and the outputs in
order.

Example: `run([Insert(100), Choose("A1"), Insert(3), Cancel])` gives `Idle` and
`[Credit(100), Vend("A1", 35)]`.

## AGL

```agl
type State =
  | Idle
  | Collecting(credit: Int)
  | Broken

type Event =
  | Insert(coin: Int)
  | Choose(code: String)
  | Cancel
  | Fault
  | Repair

type Output =
  | Credit(total: Int)
  | Vend(code: String, change: Int)
  | Refund(amount: Int)
  | Ready

type VendError =
  | InvalidCoin(coin: Int)
  | UnknownProduct(code: String)
  | NotEnoughCredit(short: Int)
  | NothingToCancel
  | OutOfOrder
  | NotBroken

fn step(state: State, event: Event) -> Result<(State, Output), VendError>

fn run(events: List<Event>) -> (State, List<Output>)
```

## Go

```go
// State, Event, Output and VendError are sums: each variant is a struct
// type, always used as a value, never a pointer.
type State interface{ isState() }

type Idle struct{}

type Collecting struct{ Credit int }

type Broken struct{}

func (Idle) isState()
func (Collecting) isState()
func (Broken) isState()

type Event interface{ isEvent() }

type Insert struct{ Coin int }

type Choose struct{ Code string }

type Cancel struct{}

type Fault struct{}

type Repair struct{}

func (Insert) isEvent()
func (Choose) isEvent()
func (Cancel) isEvent()
func (Fault) isEvent()
func (Repair) isEvent()

type Output interface{ isOutput() }

type Credit struct{ Total int }

type Vend struct {
	Code   string
	Change int
}

type Refund struct{ Amount int }

type Ready struct{}

func (Credit) isOutput()
func (Vend) isOutput()
func (Refund) isOutput()
func (Ready) isOutput()

type VendError interface {
	error
	isVendError()
}

type InvalidCoin struct{ Coin int }

type UnknownProduct struct{ Code string }

type NotEnoughCredit struct{ Short int }

type NothingToCancel struct{}

type OutOfOrder struct{}

type NotBroken struct{}

func (InvalidCoin) isVendError()
func (UnknownProduct) isVendError()
func (NotEnoughCredit) isVendError()
func (NothingToCancel) isVendError()
func (OutOfOrder) isVendError()
func (NotBroken) isVendError()
func (e InvalidCoin) Error() string
func (e UnknownProduct) Error() string
func (e NotEnoughCredit) Error() string
func (e NothingToCancel) Error() string
func (e OutOfOrder) Error() string
func (e NotBroken) Error() string

// Step returns the error alone when the event fails; the state and output are then ignored.
func Step(state State, event Event) (State, Output, error)

func Run(events []Event) (State, []Output)
```
