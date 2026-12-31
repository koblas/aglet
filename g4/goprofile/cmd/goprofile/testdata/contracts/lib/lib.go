// Package lib has contracts.
package lib

import (
	"errors"
	"fmt"
	"io"
	"os"
	"strconv"
)

// ErrEmpty and the others are the errors of the package.
var (
	ErrEmpty = errors.New("empty")
	ErrFull  = errors.New("full")
)

// RangeError is a number outside its range.
type RangeError struct{ N int }

func (e *RangeError) Error() string { return "out of range: " + strconv.Itoa(e.N) }

// Half halves.
//
//profile:requires n >= 0 && n%2 == 0
//profile:ensures  h*2 == n
func Half(n int) (h int) { return n / 2 }

// Broken has contracts that make no sense.
//
//profile:requires m > 0
//profile:requires n +
//profile:requires n + 1
//profile:requires r > 0
//profile:ensures  noisy(r)
func Broken(n int) (r int) { return n }

func noisy(n int) bool { fmt.Fprintln(os.Stderr, n); return true }

// Exact declares what it returns.
//
//profile:errors ErrEmpty, *RangeError
func Exact(xs []int) error {
	if len(xs) == 0 {
		return ErrEmpty
	}
	return check(xs[0])
}

func check(n int) error {
	if n > 9 {
		return &RangeError{n}
	}
	return nil
}

// TooFew leaves one out.
//
//profile:errors ErrEmpty
func TooFew(xs []int) error {
	if len(xs) == 0 {
		return fmt.Errorf("too few: %w", ErrEmpty)
	}
	return check(xs[0]) // want GP802
}

// Unnamed makes one that has no name.
//
//profile:errors none
func Unnamed() error { return errors.New("oops") } // want GP802

// TooMany declares one that it never returns.
//
//profile:errors ErrEmpty, ErrFull
func TooMany() error { return ErrEmpty }

// Handled takes care of one of them.
//
//profile:errors *RangeError
func Handled(xs []int) error {
	err := Exact(xs)
	if errors.Is(err, ErrEmpty) {
		return nil
	}
	return err
}

// Foreign returns whatever a reader does.
//
//profile:errors ErrEmpty
func Foreign(r io.Reader) error {
	_, err := r.Read(nil)
	return err // want GP804
}

// Store is an interface that says what it can return.
type Store interface {
	// Get gets.
	//
	//profile:errors ErrFull
	Get() error
}

// Declared relies on that.
//
//profile:errors ErrFull
func Declared(s Store) error { return s.Get() }

// Number has the error of the standard library.
//
//profile:errors *strconv.NumError
func Number(s string) (int, error) { return strconv.Atoi(s) }

// Silent does not say.
func Silent() error { return ErrFull } // want GP805

// NoError has nothing to declare.
//
//profile:errors ErrFull
func NoError() int { return 0 }

// Bad is a sum of errors.
//
//sumtype:decl
type Bad interface {
	error
	isBad()
}

type (
	// Early is one.
	Early struct{}
	// Late is the other.
	Late struct{}
)

func (Early) Error() string { return "early" }
func (Late) Error() string  { return "late" }
func (Early) isBad()        {}
func (Late) isBad()         {}

// When has a type that says which errors there are.
func When(n int) Bad {
	if n < 0 {
		return Early{}
	}
	return nil
}

// OfSum declares them by the name of the sum.
//
//profile:errors Bad
func OfSum(n int) error {
	if err := When(n); err != nil {
		return err
	}
	return nil
}

// PartOfSum leaves one out.
//
//profile:errors Early
func PartOfSum(n int) error {
	if err := When(n); err != nil { // want GP802
		return err
	}
	return nil
}

// Each returns what its parameter returns.
//
//profile:errors ErrEmpty, f
func Each(xs []int, f func(int) error) error {
	if len(xs) == 0 {
		return ErrEmpty
	}
	for _, x := range xs {
		if err := f(x); err != nil {
			return err
		}
	}
	return nil
}

// Uses gives it a function whose errors are known.
//
//profile:errors ErrEmpty, *RangeError
func Uses(xs []int) error { return Each(xs, check) }

// UsesLiteral gives it another, and forgets that.
//
//profile:errors ErrEmpty
func UsesLiteral(xs []int) error {
	return Each(xs, func(int) error { return ErrFull }) // want GP802
}

// Collected keeps errors in a slice first.
//
//profile:errors *RangeError
func Collected(xs []int) error {
	errs := make([]error, len(xs))
	for i, x := range xs {
		func() { errs[i] = check(x) }()
	}
	for _, err := range errs {
		if err != nil {
			return err
		}
	}
	return nil
}

// Box holds an error.
type Box struct{ err error }

// Unwrap gives it, which is no failure.
func (b *Box) Unwrap() error { return b.err }

// Err returns it as one.
//
//profile:errors ErrFull
func (b *Box) Err() error { return b.err } // want GP804

func (b *Box) fill() { b.err = ErrFull }

// Filled lets another function fill it.
//
//profile:errors none
func Filled() error {
	b := &Box{}
	b.fill()
	return b.err // want GP804
}

// Loader has a method whose error is of another package.
type Loader interface {
	// Load loads.
	//
	//profile:errors *os.PathError, io.EOF
	Load() error
}

// Loads relies on that.
//
//profile:errors *os.PathError, io.EOF
func Loads(l Loader) error { return l.Load() }
