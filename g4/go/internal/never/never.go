// Package never marks the places that no value reaches: the end of a switch
// that names every variant of a sum or every constant of an enum. The linters
// check that the switch does, and that a sum is not nil.
//
// It is the one package that may panic.
package never

import "fmt"

// Value stands for the result of a function after such a switch. what is the
// value that the switch was on.
//
//profile:pure
func Value[T any](what any) T {
	panic(fmt.Sprintf("internal defect: unexpected %T", what))
}
