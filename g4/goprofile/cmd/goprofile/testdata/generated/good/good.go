// Package good keeps its contracts.
package good

import (
	"errors"
	"io"
	"math/rand/v2"
	"slices"
	"strconv"

	"example/kinds"
)

// ErrEmpty is returned for no numbers.
var ErrEmpty = errors.New("empty")

// Half halves.
//
//profile:requires n >= 0 && n%2 == 0
//profile:ensures  h*2 == n
func Half(n int) (h int) { return n / 2 }

// Largest finds the largest number.
//
//profile:ensures err != nil || slices.Contains(xs, m)
//profile:errors ErrEmpty
func Largest(xs []int) (m int, err error) {
	if len(xs) == 0 {
		return 0, ErrEmpty
	}
	return slices.Max(xs), nil
}

// Number reads a number, with results that have no names.
//
//profile:errors *strconv.NumError
func Number(s string) (int, error) { return strconv.Atoi(s) }

// Check has one result, and no parentheses.
//
//profile:errors ErrEmpty
func Check(xs ...int) error {
	_, err := Largest(xs)
	return err
}

// Area uses a sum, an enum and a struct of another package.
//
//profile:ensures a >= 0
func Area(s kinds.Shape, u kinds.Unit, by map[string]kinds.Square) (a int) {
	if u != kinds.Metre && u != kinds.Foot {
		panic("not a unit")
	}
	switch s := s.(type) {
	case kinds.Square:
		a = s.Side()
	case kinds.Pair:
		a = min(Area(s.A, u, by), Area(s.B, u, by))
	default:
		panic("not a shape")
	}
	return a
}

// Counter counts.
type Counter struct{ n uint8 }

// Add adds one.
//
//profile:requires c.n < 200
//profile:ensures  c.n > 0
func (c *Counter) Add() { c.n++ }

// Grow does not see what the body does to its parameter.
//
//profile:requires n > 0 && n < 100
//profile:ensures  r > n
func Grow(n int) (r int) {
	r = n + 1
	n = 1000
	return r
}

// First is generic: it has runtime checks and no generated test.
//
//profile:requires len(xs) > 0
func First[T any](xs []T) T { return xs[0] }

type hidden struct {
	w    io.Writer
	next *hidden
}

// Write has a parameter that nothing can make.
//
//profile:requires h.w != nil
func Write(h hidden) { _, _ = h.w.Write(nil) }

// Seeded is made by a function of its own.
type Seeded struct{ f func() int }

//profile:arbitrary
func anySeeded(r *rand.Rand) Seeded { n := r.IntN(5); return Seeded{func() int { return n }} }

// Call calls it.
//
//profile:ensures n < 5
func Call(s Seeded) (n int) { return s.f() }

// Elsewhere declares errors of packages that this file does not import.
//
//profile:errors fs.ErrNotExist, *fs.PathError, ErrEmpty
func Elsewhere(n int) error {
	if n == 0 {
		return ErrEmpty
	}
	return kinds.Find(n)
}
