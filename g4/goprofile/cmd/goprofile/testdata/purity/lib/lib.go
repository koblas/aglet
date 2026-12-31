// Package lib has pure and impure functions.
package lib

import (
	"errors"
	"fmt"
	"maps"
	"os"
	"slices"
	"sort"
	"strings"
	"time"
)

type item struct {
	name string
	tags []string
	n    int
}

var counter int

var table = map[string]int{"a": 1}

//profile:pure
func total(items []item) int {
	sum := 0
	for _, i := range items {
		sum += i.n
	}
	return sum
}

//profile:pure
func render(items []item) string {
	var b strings.Builder
	sorted := slices.Clone(items)
	slices.SortFunc(sorted, func(a, b item) int { return strings.Compare(a.name, b.name) })
	for _, i := range sorted {
		fmt.Fprintf(&b, "%s %d\n", i.name, i.n)
	}
	return b.String()
}

//profile:pure
func sortsArgument(items []item) []item { // want GP601
	slices.SortFunc(items, func(a, b item) int { return a.n - b.n })
	return items
}

//profile:pure
func writesElement(items []item) { items[0].n = 1 } // want GP601

//profile:pure
func writesCopy(i item) item {
	i.n = 2
	i.name = "x"
	return i
}

//profile:pure
func writesInside(i item) item { // want GP601
	i.tags[0] = "x"
	return i
}

//profile:pure
func appends(xs []int) []int { return append(xs, 1) } // want GP601

//profile:pure
func appendsCapped(xs []int) []int { return append(xs[:len(xs):len(xs)], 1) }

//profile:pure
func counts() int { // want GP601
	counter++
	return counter
}

//profile:pure
func readsChanging() int { return counter } // want GP601

//profile:pure
func readsFixed(s string) int { return table[s] }

//profile:pure
func clock() time.Time { return time.Now() } // want GP601

//profile:pure
func viaHelper() string { return helper() } // want GP601

func helper() string { return os.Getenv("X") }

//profile:pure
func task(f func()) { go f() } // want GP601

type loud struct{}

func (loud) String() string { return os.Getenv("LOUD") }

//profile:pure
func printsLoud() string { return fmt.Sprint(loud{}) } // want GP601

//profile:pure
func printsQuiet(n int) string { return fmt.Sprintf("%05d %v", n, item{}) }

//profile:pure
func printsAnything(v any) string { return fmt.Sprint(v) } // want GP601

type reader interface{ Read() string }

//profile:pure
func unknownCallee(r reader) string { return r.Read() } // want GP601

//profile:pure
func unknownFunction(f func() int) int { return apply(f) }

func apply(f func() int) int { return f() }

//profile:pure
func passesImpure() int { return apply(counts) } // want GP601

type shape interface {
	area() int
	isShape()
}

type square struct{ side int }

func (s square) area() int { return s.side * s.side }
func (square) isShape()    {}

//profile:pure
func sealedCallee(s shape) int { return s.area() }

//profile:pure
func keysInOrder(m map[string]int) []string { // want GP601
	var out []string
	for k := range m {
		out = append(out, k)
	}
	return out
}

//profile:pure
func keysSorted(m map[string]int) []string {
	var out []string
	for k := range m {
		out = append(out, k)
	}
	sort.Strings(out)
	return out
}

//profile:pure
func keysByLibrary(m map[string]int) []string { return slices.Sorted(maps.Keys(m)) }

//profile:pure
func keysUnsorted(m map[string]int) []string { return slices.Collect(maps.Keys(m)) } // want GP601

//profile:pure
func joins(m map[string]string) string { // want GP601
	s := ""
	for _, v := range m {
		s += v
	}
	return s
}

//profile:pure
func builds(m map[string]string) string { // want GP601
	var b strings.Builder
	for _, v := range m {
		b.WriteString(v)
	}
	return b.String()
}

//profile:pure
func firstMatch(m map[string]int) string { // want GP601
	for k, v := range m {
		if v > 1 {
			return k
		}
	}
	return ""
}

//profile:pure
func sums(m map[string]int) (int, bool, map[int]string) {
	n, found := 0, false
	inverse := make(map[string]int)
	for k, v := range m {
		n += v
		inverse[k] = v
		if v == 7 {
			found = true
		}
	}
	return n, found, nil
}

//profile:pure
func collides(m map[string]int) map[int]string { // want GP601
	out := make(map[int]string)
	for k, v := range m {
		out[v] = k
	}
	return out
}

//profile:pure
func even(n int) bool {
	if n == 0 {
		return true
	}
	return odd(n - 1)
}

func odd(n int) bool {
	if n == 0 {
		return false
	}
	return even(n - 1)
}

type badError struct{}

func (badError) Error() string { return os.Getenv("LANG") } // want GP602

//profile:pure
func wraps(err error) error { return fmt.Errorf("x: %w", errors.Join(err)) }

type index struct{ byName map[string][]int }

func newIndex() *index { return &index{byName: make(map[string][]int)} }

func (x *index) add(name string, n int) { x.byName[name] = append(x.byName[name], n) }

//profile:pure
func builder(names []string) *index {
	x := newIndex()
	for i, n := range names {
		x.add(n, i)
	}
	return x
}

//profile:pure
func (x *index) reset() { x.byName = nil } // want GP601

//profile:pure
func gathers(a, b map[string]int) []string {
	keys := slices.AppendSeq(slices.Collect(maps.Keys(a)), maps.Keys(b))
	slices.Sort(keys)
	return slices.Compact(keys)
}

//profile:pure
func gathersUnsorted(a, b map[string]int) []string { // want GP601
	keys := slices.AppendSeq(slices.Collect(maps.Keys(a)), maps.Keys(b))
	return slices.Compact(keys)
}

//profile:pure
func namesType(v any) string { return fmt.Sprintf("100%% %T %d", v, 1) }

//profile:pure
func printsBoth(v any) string { return fmt.Sprintf("%T %v", v, v) } // want GP601

func adder(n int) func(int) int { return func(m int) int { return n + m } }

func teller() func(int) int {
	return func(m int) int { return m + time.Now().Second() }
}

func writer() func([]int) { return func(xs []int) { xs[0] = 1 } }

//profile:pure
func usesAdder() int { return adder(1)(2) }

//profile:pure
func usesTeller() int { return teller()(2) } // want GP601

//profile:pure
func usesWriter(xs []int) { writer()(xs) } // want GP601

//profile:allow GP601 the clock is only for the log
//profile:pure
func allowed() time.Time { return time.Now() }

func sortedKeys[V any](m map[string]V) []string { return slices.Sorted(maps.Keys(m)) }

//profile:pure
func usesSortedKeys(m map[string]*item) []string { return sortedKeys(m) }
