// Package lib hands slices and maps around.
package lib

import (
	"bytes"
	"maps"
	"slices"
	"sync"
)

// Line is a line.
type Line struct {
	Name string
	Tags []string
}

// Cart holds lines.
type Cart struct {
	lines []Line
	index map[string][]int
	owner *Line
	mu    *sync.Mutex
	buf   *bytes.Buffer
}

// Lines leaks its own slice.
func (c *Cart) Lines() []Line { return c.lines } // want GP701

// Copy does not.
func (c *Cart) Copy() []Line { return slices.Clone(c.lines) }

// Count returns no reference.
func (c *Cart) Count() int { return len(c.lines) }

// Index leaks an inner slice.
func (c *Cart) Index(k string) []int { return c.index[k] } // want GP701

// Set keeps the caller's slice.
func (c *Cart) Set(l []Line) { c.lines = l } // want GP702

// SetCopy keeps its own.
func (c *Cart) SetCopy(l []Line) { c.lines = append([]Line(nil), l...) }

// SetOwner keeps the caller's pointer.
func (c *Cart) SetOwner(l *Line) { c.owner = l } // want GP702

// SetOwnerCopy keeps a copy.
func (c *Cart) SetOwnerCopy(l *Line) {
	own := *l
	c.owner = &own
}

// Add returns its receiver, as builders do.
func (c *Cart) Add(l Line) *Cart {
	c.lines = append(c.lines, l)
	return c
}

// New keeps the caller's slice in what it returns.
func New(l []Line) *Cart { return &Cart{lines: l} } // want GP701

// NewCopy keeps a copy, and a lock that cannot be copied.
func NewCopy(l []Line, m map[string][]int, mu *sync.Mutex, b *bytes.Buffer) *Cart {
	return &Cart{lines: slices.Clone(l), index: maps.Clone(m), mu: mu, buf: b}
}

func build(l []Line) *Cart { return &Cart{lines: l} }

// NewByHelper keeps it through a helper.
func NewByHelper(l []Line) *Cart { return build(l) } // want GP701

func (c *Cart) replace(l []Line) { c.lines = l }

// Replace keeps it through a helper.
func (c *Cart) Replace(l []Line) { c.replace(l) } // want GP702

// Same returns its argument.
func Same(m map[string]int) map[string]int { return m } // want GP701

// Tail returns part of its argument.
func Tail(xs []int) []int { return xs[1:] } // want GP701

// With may write to the caller's array and returns it.
func With(xs []int, x int) []int { return append(xs, x) } // want GP701

// WithCapped always makes a new array.
func WithCapped(xs []int, x int) []int { return append(slices.Clip(xs), x) }

// Filter returns a new slice of the elements.
func Filter(ls []Line, name string) []Line {
	var out []Line
	for _, l := range ls {
		if l.Name == name {
			out = append(out, l)
		}
	}
	return out
}

// Rows keeps the caller's row in a new slice.
func Rows(row []string) [][]string { return [][]string{row} } // want GP701

// Maybe returns it on one path.
func Maybe(xs []int, sorted bool) []int {
	if sorted {
		return xs // want GP701
	}
	ys := slices.Clone(xs)
	slices.Sort(ys)
	return ys
}

var last []int

// Remember keeps it in a variable.
func Remember(xs []int) { last = xs } // want GP702

// Bytes makes a new slice of a text.
func Bytes(s string) []byte { return []byte(s) }

// Lazy keeps it in a function.
func Lazy(xs []int) func() int { return func() int { return len(xs) } } // want GP701

// Name copies a struct out of a slice.
func Name(ls []Line) Line { return ls[0] }

func internal(xs []int) []int { return xs }

// Total only looks.
func Total(xs []int) int {
	n := 0
	for _, x := range internal(xs) {
		n += x
	}
	return n
}
