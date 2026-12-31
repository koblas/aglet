// Package lib has sums and enums.
package lib

import (
	"errors"
	"fmt"
	"time"
)

// Shape is a declared sum.
//
//sumtype:decl
type Shape interface{ isShape() }

type undeclared interface{ sealed() } // want GP501

type open interface{ Area() int }

type (
	// Fault is an error and a sum. Its nil is success.
	//
	//sumtype:decl
	Fault interface {
		error
		isFault()
	}

	// Circle is a shape.
	Circle struct{ R int }
	// Square is a shape.
	Square struct{ Side int }
)

func (Circle) isShape()  {}
func (*Square) isShape() {}

// Drawing holds a sum.
type Drawing struct {
	Name  string
	Shape Shape
}

var errNone = errors.New("none")

func returnsNil() Shape { return nil } // want GP502

func nilWithoutError() (Shape, error) { return nil, nil } // want GP502

func besideError() (Shape, error) { return nil, errNone }

func besideFalse(ok bool) (Shape, bool) {
	if !ok {
		return nil, false
	}
	return Circle{1}, true
}

func nilPointer() Shape { return (*Square)(nil) } // want GP502

func maybeUnset(big bool) Shape {
	var s Shape // want GP502
	if big {
		s = Circle{9}
	}
	return s
}

func alwaysSet(big bool) Shape {
	var s Shape
	if big {
		s = Circle{9}
	} else {
		s = &Square{1}
	}
	return s
}

func use(Shape) {}

func passes() {
	use(nil) // want GP502
	use(Circle{1})
}

func literals() []Drawing {
	return []Drawing{
		{Name: "a", Shape: Circle{1}},
		{Name: "b"}, // want GP502
		{"c", Circle{2}},
	}
}

func empty() (Drawing, error) { return Drawing{}, errNone }

func emptyKept() Drawing { return Drawing{} } // want GP502

func neverFilled() Drawing {
	var d Drawing // want GP502
	d.Name = "x"
	return d
}

func filled() Drawing {
	var d Drawing
	d.Shape = Circle{1}
	return d
}

func assigns(d *Drawing) {
	d.Shape = nil // want GP502
}

func made(n int) []Shape {
	shapes := make([]Shape, n) // want GP502
	return append(shapes, make([]Shape, 0, n)...)
}

func lookup(m map[string]Shape) Shape {
	return m["x"] // want GP502
}

func lookupOk(m map[string]Shape) (Shape, bool) {
	s, ok := m["x"]
	return s, ok
}

func assertion(v any) Shape {
	s, _ := v.(Shape) // want GP502
	return s
}

func compare(s Shape) bool { return s == nil }

func faultless() Fault { return nil }

// Color is an enum.
type Color int

// The colors.
const (
	Red Color = iota
	Green
	Blue
)

// Mode is an enum of texts.
type Mode string

// The modes.
const (
	Fast Mode = "fast"
	Slow Mode = "slow"
)

// Cents is an amount, not an enum.
type Cents int64

// Free is no money.
const Free Cents = 0

// ParseColor is the place to convert.
func ParseColor(n int) (Color, error) {
	if n < 0 || n > int(Blue) {
		return 0, fmt.Errorf("no color %d", n)
	}
	return Color(n), nil
}

// UnmarshalText decodes a mode.
func (m *Mode) UnmarshalText(b []byte) error {
	switch v := Mode(b); v {
	case Fast, Slow:
		*m = v
		return nil
	}
	return errNone
}

func converts(n int, s string) (Color, Mode, Cents, time.Duration) {
	c := Color(n) // want GP503
	m := Mode(s)  // want GP503
	return c, m, Cents(n), time.Duration(n) * time.Second
}

func constants() (Color, Color, Mode) {
	return 1, 7, "medium" // want GP504 GP504
}

func number(c Color) int { return int(c) }

// Port is a number with a few known values.
type Port int

// Some ports.
const (
	HTTP  Port = 80
	HTTPS Port = 443
)

// Level is an enum by its comment.
//
//profile:enum
type Level int

// The levels.
const (
	Low  Level = 10
	High Level = 20
)

// Weight has numbers that follow each other, and more than those.
//
//profile:notenum
type Weight int

// Some weights.
const (
	Light Weight = 1
	Heavy Weight = 2
)

func gaps(n int) (Port, Level, Weight) {
	return Port(n), Level(n), Weight(n) // want GP503
}
