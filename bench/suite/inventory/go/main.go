// Command inventory runs a stock ledger over a stream of generated commands.
package main

import (
	"errors"
	"fmt"
	"os"
	"strconv"
	"strings"
)

const (
	modP         = 1_000_000_007
	skuCount     = 1000
	initialStock = 20
)

// Command is a sealed sum type: Restock, Reserve, Release, Ship or Audit.
type Command interface{ isCommand() }

type (
	Restock struct{ SKU, Qty int64 }
	Reserve struct{ SKU, Qty, TTL int64 }
	Release struct{ Back int64 }
	Ship    struct{ Back int64 }
	Audit   struct{ SKU int64 }
)

func (Restock) isCommand() {}
func (Reserve) isCommand() {}
func (Release) isCommand() {}
func (Ship) isCommand()    {}
func (Audit) isCommand()   {}

// Kind numbers each possible outcome of a command.
type Kind int

const (
	KindRestocked Kind = iota + 1
	KindReserved
	KindReleased
	KindShipped
	KindAudited
	KindUnknownSKU
	KindInvalidQuantity
	KindInsufficientStock
	KindUnknownHold
	KindHoldExpired
	kindEnd
)

var kindNames = [kindEnd]string{
	KindRestocked:         "restocked",
	KindReserved:          "reserved",
	KindReleased:          "released",
	KindShipped:           "shipped",
	KindAudited:           "audited",
	KindUnknownSKU:        "unknown_sku",
	KindInvalidQuantity:   "invalid_quantity",
	KindInsufficientStock: "insufficient_stock",
	KindUnknownHold:       "unknown_hold",
	KindHoldExpired:       "hold_expired",
}

// Outcome is what the ledger reports about one command.
type Outcome interface {
	Kind() Kind
	Detail() int64
}

type (
	Restocked struct{ OnHand int64 }
	Reserved  struct{ HoldID int64 }
	Released  struct{ Qty int64 }
	Shipped   struct{ Qty int64 }
	Audited   struct{ Closed int64 }
)

func (Restocked) Kind() Kind { return KindRestocked }
func (Reserved) Kind() Kind  { return KindReserved }
func (Released) Kind() Kind  { return KindReleased }
func (Shipped) Kind() Kind   { return KindShipped }
func (Audited) Kind() Kind   { return KindAudited }

func (o Restocked) Detail() int64 { return o.OnHand }
func (o Reserved) Detail() int64  { return o.HoldID }
func (o Released) Detail() int64  { return o.Qty }
func (o Shipped) Detail() int64   { return o.Qty }
func (o Audited) Detail() int64   { return o.Closed }

// LedgerError is an expected failure; it is also an Outcome.
type LedgerError interface {
	error
	Outcome
}

type (
	UnknownSKUError        struct{ SKU int64 }
	InvalidQuantityError   struct{ Qty int64 }
	InsufficientStockError struct{ Available int64 }
	UnknownHoldError       struct{ Back int64 }
	HoldExpiredError       struct{ HoldID int64 }
)

func (UnknownSKUError) Kind() Kind        { return KindUnknownSKU }
func (InvalidQuantityError) Kind() Kind   { return KindInvalidQuantity }
func (InsufficientStockError) Kind() Kind { return KindInsufficientStock }
func (UnknownHoldError) Kind() Kind       { return KindUnknownHold }
func (HoldExpiredError) Kind() Kind       { return KindHoldExpired }

func (e UnknownSKUError) Detail() int64        { return e.SKU }
func (e InvalidQuantityError) Detail() int64   { return e.Qty }
func (e InsufficientStockError) Detail() int64 { return e.Available }
func (e UnknownHoldError) Detail() int64       { return e.Back }
func (e HoldExpiredError) Detail() int64       { return e.HoldID }

func (e UnknownSKUError) Error() string      { return fmt.Sprintf("unknown SKU %d", e.SKU) }
func (e InvalidQuantityError) Error() string { return fmt.Sprintf("invalid quantity %d", e.Qty) }
func (e InsufficientStockError) Error() string {
	return fmt.Sprintf("insufficient stock: %d available", e.Available)
}
func (e UnknownHoldError) Error() string { return fmt.Sprintf("unknown hold, %d back", e.Back) }
func (e HoldExpiredError) Error() string { return fmt.Sprintf("hold %d expired", e.HoldID) }

type hold struct {
	sku, qty, expires int64
}

type stock struct {
	onHand, reserved int64
	holds            map[int64]struct{} // ids of this SKU's open holds
}

// Ledger tracks stock levels and open holds.
type Ledger struct {
	skus   [skuCount]stock
	holds  map[int64]hold
	nextID int64
}

func NewLedger() *Ledger {
	l := &Ledger{holds: make(map[int64]hold)}
	for i := range l.skus {
		l.skus[i] = stock{onHand: initialStock, holds: make(map[int64]struct{})}
	}
	return l
}

func (l *Ledger) sku(n int64) (*stock, error) {
	if n >= skuCount {
		return nil, UnknownSKUError{n}
	}
	return &l.skus[n], nil
}

// Apply runs one command at tick t.
func (l *Ledger) Apply(t int64, cmd Command) (Outcome, error) {
	switch c := cmd.(type) {
	case Restock:
		return l.restock(c)
	case Reserve:
		return l.reserve(t, c)
	case Release:
		h, err := l.take(t, c.Back)
		if err != nil {
			return nil, err
		}
		return Released{h.qty}, nil
	case Ship:
		h, err := l.take(t, c.Back)
		if err != nil {
			return nil, err
		}
		l.skus[h.sku].onHand -= h.qty
		return Shipped{h.qty}, nil
	case Audit:
		return l.audit(t, c)
	default:
		return nil, fmt.Errorf("unknown command %T", c)
	}
}

func (l *Ledger) restock(c Restock) (Outcome, error) {
	s, err := l.sku(c.SKU)
	if err != nil {
		return nil, err
	}
	if c.Qty == 0 {
		return nil, InvalidQuantityError{c.Qty}
	}
	s.onHand += c.Qty
	return Restocked{s.onHand}, nil
}

func (l *Ledger) reserve(t int64, c Reserve) (Outcome, error) {
	s, err := l.sku(c.SKU)
	if err != nil {
		return nil, err
	}
	if c.Qty == 0 {
		return nil, InvalidQuantityError{c.Qty}
	}
	if available := s.onHand - s.reserved; available < c.Qty {
		return nil, InsufficientStockError{available}
	}
	id := l.nextID
	l.nextID++
	l.holds[id] = hold{sku: c.SKU, qty: c.Qty, expires: t + c.TTL}
	s.holds[id] = struct{}{}
	s.reserved += c.Qty
	return Reserved{id}, nil
}

func (l *Ledger) close(id int64, h hold) {
	s := &l.skus[h.sku]
	s.reserved -= h.qty
	delete(s.holds, id)
	delete(l.holds, id)
}

// take closes the hold named by back, failing if it is not open or has expired.
func (l *Ledger) take(t, back int64) (hold, error) {
	id := l.nextID - 1 - back
	h, ok := l.holds[id]
	if !ok {
		return hold{}, UnknownHoldError{back}
	}
	l.close(id, h)
	if t > h.expires {
		return hold{}, HoldExpiredError{id}
	}
	return h, nil
}

func (l *Ledger) audit(t int64, c Audit) (Outcome, error) {
	s, err := l.sku(c.SKU)
	if err != nil {
		return nil, err
	}
	var closed int64
	for id := range s.holds {
		if h := l.holds[id]; t > h.expires {
			l.close(id, h)
			closed++
		}
	}
	return Audited{closed}, nil
}

type rng struct{ x int64 }

func (g *rng) r(k int64) int64 {
	g.x = (g.x*1103515245 + 12345) % (1 << 31)
	return g.x * k >> 31
}

func generate(g *rng) Command {
	switch c := g.r(100); {
	case c < 15:
		sku := g.r(1020)
		qty := g.r(11)
		return Restock{sku, qty}
	case c < 50:
		sku := g.r(1020)
		qty := g.r(11)
		d := g.r(3000)
		return Reserve{sku, qty, d + 1}
	case c < 65:
		return Release{g.r(500)}
	case c < 90:
		return Ship{g.r(500)}
	default:
		return Audit{g.r(1020)}
	}
}

func run(n int) (string, error) {
	g := &rng{x: 31337}
	ledger := NewLedger()
	var counts [kindEnd]int64
	var hash int64
	for t := range int64(n) {
		outcome, err := ledger.Apply(t, generate(g))
		if err != nil {
			var expected LedgerError
			if !errors.As(err, &expected) {
				return "", fmt.Errorf("tick %d: %w", t, err)
			}
			outcome = expected
		}
		counts[outcome.Kind()]++
		hash = (hash*31 + int64(outcome.Kind())) % modP
		hash = (hash*31 + outcome.Detail()) % modP
	}

	var onHand, held int64
	for i := range ledger.skus {
		onHand += ledger.skus[i].onHand
		held += ledger.skus[i].reserved
	}
	var out strings.Builder
	fmt.Fprintf(&out, "inventory on_hand=%d held=%d open=%d", onHand, held, len(ledger.holds))
	for k := KindRestocked; k < kindEnd; k++ {
		fmt.Fprintf(&out, " %s=%d", kindNames[k], counts[k])
	}
	fmt.Fprintf(&out, " hash=%d", hash)
	return out.String(), nil
}

func main() {
	if len(os.Args) != 2 {
		fmt.Fprintln(os.Stderr, "usage: inventory N")
		os.Exit(2)
	}
	n, err := strconv.Atoi(os.Args[1])
	if err != nil || n < 1 {
		fmt.Fprintln(os.Stderr, "inventory: N must be a positive integer")
		os.Exit(2)
	}
	line, err := run(n)
	if err != nil {
		fmt.Fprintln(os.Stderr, "inventory:", err)
		os.Exit(1)
	}
	fmt.Println(line)
}
