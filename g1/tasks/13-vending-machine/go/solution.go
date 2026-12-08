package g1task

import "fmt"

type State interface{ isState() }

type Idle struct{}

type Collecting struct{ Credit int }

type Broken struct{}

func (Idle) isState()       {}
func (Collecting) isState() {}
func (Broken) isState()     {}

type Event interface{ isEvent() }

type Insert struct{ Coin int }

type Choose struct{ Code string }

type Cancel struct{}

type Fault struct{}

type Repair struct{}

func (Insert) isEvent() {}
func (Choose) isEvent() {}
func (Cancel) isEvent() {}
func (Fault) isEvent()  {}
func (Repair) isEvent() {}

type Output interface{ isOutput() }

type Credit struct{ Total int }

type Vend struct {
	Code   string
	Change int
}

type Refund struct{ Amount int }

type Ready struct{}

func (Credit) isOutput() {}
func (Vend) isOutput()   {}
func (Refund) isOutput() {}
func (Ready) isOutput()  {}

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

func (InvalidCoin) isVendError()     {}
func (UnknownProduct) isVendError()  {}
func (NotEnoughCredit) isVendError() {}
func (NothingToCancel) isVendError() {}
func (OutOfOrder) isVendError()      {}
func (NotBroken) isVendError()       {}

func (e InvalidCoin) Error() string     { return fmt.Sprintf("invalid coin %d", e.Coin) }
func (e UnknownProduct) Error() string  { return "unknown product " + e.Code }
func (e NotEnoughCredit) Error() string { return fmt.Sprintf("%d cents short", e.Short) }
func (e NothingToCancel) Error() string { return "nothing to cancel" }
func (e OutOfOrder) Error() string      { return "out of order" }
func (e NotBroken) Error() string       { return "not broken" }

var prices = map[string]int{"A1": 65, "A2": 100, "B1": 150}

func Step(state State, event Event) (State, Output, error) {
	credit := 0
	switch s := state.(type) {
	case Broken:
		if _, ok := event.(Repair); ok {
			return Idle{}, Ready{}, nil
		}
		return state, nil, OutOfOrder{}
	case Collecting:
		credit = s.Credit
	}
	switch e := event.(type) {
	case Insert:
		switch e.Coin {
		case 5, 10, 25, 100:
			return Collecting{credit + e.Coin}, Credit{credit + e.Coin}, nil
		}
		return state, nil, InvalidCoin{e.Coin}
	case Choose:
		price, ok := prices[e.Code]
		if !ok {
			return state, nil, UnknownProduct{e.Code}
		}
		if price > credit {
			return state, nil, NotEnoughCredit{price - credit}
		}
		return Idle{}, Vend{e.Code, credit - price}, nil
	case Cancel:
		if credit == 0 {
			return state, nil, NothingToCancel{}
		}
		return Idle{}, Refund{credit}, nil
	case Fault:
		return Broken{}, Refund{credit}, nil
	case Repair:
		return state, nil, NotBroken{}
	}
	panic("unknown event")
}

func Run(events []Event) (State, []Output) {
	var state State = Idle{}
	var outputs []Output
	for _, event := range events {
		next, output, err := Step(state, event)
		if err != nil {
			continue
		}
		state = next
		outputs = append(outputs, output)
	}
	return state, outputs
}
