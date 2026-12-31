// Package bad breaks its contracts.
package bad

import (
	"errors"
	"fmt"
)

var (
	errKnown = errors.New("known")
	errOther = errors.New("other")
)

// Abs is wrong for the smallest number.
//
//profile:ensures r >= 0
func Abs(n int32) (r int32) {
	if n < 0 {
		return -n
	}
	return n
}

func positive(n int) int { return half(n) }

// half may only be called with even numbers.
//
//profile:requires n%2 == 0
func half(n int) int { return n / 2 }

// Double calls half with any number.
//
//profile:ensures r == n
func Double(n int) (r int) { return positive(n) * 2 }

// Undeclared returns an error that it does not declare.
//
//profile:errors errKnown
func Undeclared(n int) error {
	if n > 1000 {
		return fmt.Errorf("x: %w", errOther)
	}
	return nil
}
