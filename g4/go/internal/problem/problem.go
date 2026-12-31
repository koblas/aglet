// Package problem has the mistakes that input files can hold, with their text
// and their order.
package problem

import (
	"cmp"
	"fmt"
	"slices"
)

// Problem is what is wrong with one line of input. The types of this package
// that implement it are all there are.
//
//sumtype:decl
type Problem interface {
	error
	isProblem()
}

// The problems of a line on its own.
type (
	// NoKind is a line that does not start with a record kind.
	NoKind struct{}
	// MalformedField is a field that breaks the record format.
	MalformedField struct{ Column int }
	// RepeatedField is a field name used twice on a line.
	RepeatedField struct{ Name string }
	// UnknownKind is a record kind that does not belong in the file.
	UnknownKind struct{ Kind string }
	// UnknownField is a field that the record kind does not have.
	UnknownField struct{ Name string }
	// MissingField is a required field that is not there.
	MissingField struct{ Name string }
	// BadValue is a value that is not of its field's type or range.
	BadValue struct{ Name, Value string }
)

// The problems of keys and references.
type (
	// DuplicateKey is a key that an earlier line of the kind has.
	DuplicateKey struct{ Kind, Key string }
	// ReusedUsage is a usage id seen before with other values.
	ReusedUsage struct{ ID string }
	// NoSuch is a reference to something that no line defines.
	NoSuch struct{ Kind, ID string }
)

// The problems of an account's events in their order.
type (
	// AlreadySubscribed is a subscribe while a subscription runs.
	AlreadySubscribed struct{}
	// NotSubscribed is a change or cancel while none runs.
	NotSubscribed struct{}
	// CouponRedeemed is a coupon that the account redeemed before.
	CouponRedeemed struct{ ID string }
)

func (NoKind) isProblem()            {}
func (MalformedField) isProblem()    {}
func (RepeatedField) isProblem()     {}
func (UnknownKind) isProblem()       {}
func (UnknownField) isProblem()      {}
func (MissingField) isProblem()      {}
func (BadValue) isProblem()          {}
func (DuplicateKey) isProblem()      {}
func (ReusedUsage) isProblem()       {}
func (NoSuch) isProblem()            {}
func (AlreadySubscribed) isProblem() {}
func (NotSubscribed) isProblem()     {}
func (CouponRedeemed) isProblem()    {}

//profile:pure
func (NoKind) Error() string { return "expected a record kind" }

//profile:pure
func (p MalformedField) Error() string { return fmt.Sprintf("malformed field at column %d", p.Column) }

//profile:pure
func (p RepeatedField) Error() string { return fmt.Sprintf("field %s given twice", p.Name) }

//profile:pure
func (p UnknownKind) Error() string { return "unknown record kind: " + p.Kind }

//profile:pure
func (p UnknownField) Error() string { return "unknown field: " + p.Name }

//profile:pure
func (p MissingField) Error() string { return "missing field: " + p.Name }

// Error shows the value as it is after unquoting, without escaping it again.
//
//profile:pure
func (p BadValue) Error() string { return "bad " + p.Name + `: "` + p.Value + `"` }

//profile:pure
func (p DuplicateKey) Error() string { return fmt.Sprintf("duplicate %s: %s", p.Kind, p.Key) }

//profile:pure
func (p ReusedUsage) Error() string { return fmt.Sprintf("usage %s reused with other values", p.ID) }

//profile:pure
func (p NoSuch) Error() string { return fmt.Sprintf("no such %s: %s", p.Kind, p.ID) }

//profile:pure
func (AlreadySubscribed) Error() string { return "already subscribed" }

//profile:pure
func (NotSubscribed) Error() string { return "not subscribed" }

//profile:pure
func (p CouponRedeemed) Error() string { return "coupon already redeemed: " + p.ID }

// Position is a line of an input file. File is the file's place in the order
// of reading, and Name its path.
type Position struct {
	File int
	Name string
	Line int
}

// Located is a problem and the line that has it.
type Located struct {
	Position
	Problem Problem
}

// String prints l as it is shown to the user.
//
//profile:pure
func (l Located) String() string {
	return fmt.Sprintf("%s:%d: %s", l.Name, l.Line, l.Problem.Error())
}

// Sort puts problems in the order of files and lines.
func Sort(problems []Located) {
	slices.SortStableFunc(problems, func(a, b Located) int {
		return cmp.Or(cmp.Compare(a.File, b.File), cmp.Compare(a.Line, b.Line))
	})
}

// ListError is the failure of an input that has problems.
type ListError struct {
	Problems []Located
}

//profile:pure
func (e *ListError) Error() string {
	if len(e.Problems) == 1 {
		return "1 problem in the input"
	}
	return fmt.Sprintf("%d problems in the input", len(e.Problems))
}
