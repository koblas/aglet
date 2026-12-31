// Package kinds has types that need care to make.
package kinds

import (
	"io/fs"
	"math/rand/v2"
)

// Unit is a unit. Its numbers have a gap, so a comment says that it is an enum.
//
//profile:enum
type Unit int

// The units.
const (
	Metre Unit = 3
	Foot  Unit = 7
)

// Shape is a shape.
//
//sumtype:decl
type Shape interface{ isShape() }

// Square has a side that is not negative.
type Square struct{ side int }

// Side is its side.
func (s Square) Side() int { return s.side }

// Pair is two shapes.
type Pair struct{ A, B Shape }

func (Square) isShape() {}
func (Pair) isShape()   {}

// AnySquare makes squares.
//
//profile:arbitrary
func AnySquare(r *rand.Rand) Square { return Square{r.IntN(100)} }

// Find finds something for odd numbers.
//
//profile:errors *fs.PathError, fs.ErrNotExist
func Find(n int) error {
	switch n % 4 {
	case 1:
		return &fs.PathError{Op: "find", Path: "x", Err: fs.ErrExist}
	case 3:
		return fs.ErrNotExist
	}
	return nil
}
