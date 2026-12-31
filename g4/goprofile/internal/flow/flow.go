// Package flow says which memory a value may lead to: that of a parameter, a
// package variable, or something the function made itself. The purity and
// boundary tools are built on it.
//
// It is a points-to analysis of one declared function at a time, with the
// function literals inside it. It ignores the order of statements, and tells
// the fields of an object apart but not the elements of a slice or map. What a
// called function does with its arguments comes from its summary.
package flow

import (
	"cmp"
	"go/token"
	"go/types"
	"maps"
	"slices"
	"strings"

	"golang.org/x/tools/go/ssa"

	"goprofile/internal/core"
)

// Object is some memory. The zero value is memory that nothing is known of.
type Object struct {
	// Param is the parameter, from 1, whose memory this is. Inner is set for
	// what an element of it leads to: a caller's slice is not inner, but a
	// slice held by one of its elements is.
	Param int
	Inner bool
	// Global is a package variable and what it leads to.
	Global *ssa.Global
	// Func is a function.
	Func *ssa.Function
	// Site is the instruction that made the memory, and Path the place in it:
	// ".2" is its third field, "*" an element, "#1" the second result of a call.
	Site ssa.Value
	Path string
}

// Unknown reports whether nothing is known of the memory.
func (o Object) Unknown() bool { return o == Object{} }

// Set is a set of objects.
type Set map[Object]bool

func (s Set) add(t Set) bool {
	n := len(s)
	for o := range t {
		s[o] = true
	}
	return len(s) > n
}

// Held is something found inside memory that the function made.
type Held struct {
	Object
	Path string // where in the memory
	// Whole is set when it is a struct that was copied in. Its fields then
	// lead to the object, but it is not itself a reference.
	Whole bool
}

// Summary is what a caller needs to know of a function. Parameters count from
// 1, the receiver first.
type Summary struct {
	Returns map[int]Set           // by result, what it may be other than new memory
	Holds   map[int]map[Held]bool // by result, what new memory it returns leads to
	Stores  map[[2]int]bool       // memory of the first parameter is put in the second's
}

func newSummary() *Summary {
	return &Summary{Returns: map[int]Set{}, Holds: map[int]map[Held]bool{}, Stores: map[[2]int]bool{}}
}

func (s *Summary) size() int {
	n := len(s.Stores)
	for _, r := range s.Returns {
		n += len(r)
	}
	for _, h := range s.Holds {
		n += len(h)
	}
	return n
}

// Unit is a declared function with the literals inside it.
type Unit struct {
	Top   *ssa.Function
	Funcs []*ssa.Function // Top first

	points   map[ssa.Value]Set
	refs     map[Object]Set // the references kept at a place
	wholes   map[Object]Set // the structs copied to a place
	places   map[ssa.Value][]Object
	literals map[*ssa.Function]Set // what the parameters of a literal lead to
	analysis *Analysis
	changed  bool
}

// Analysis holds the units and summaries of a program.
type Analysis struct {
	Units     []*Unit
	Summaries map[*ssa.Function]*Summary
}

// Analyze analyzes all functions of a program.
func Analyze(p *core.Program) *Analysis {
	a := &Analysis{Summaries: make(map[*ssa.Function]*Summary)}
	for _, f := range p.Funcs {
		if f.Parent() == nil {
			u := &Unit{
				Top: f, analysis: a,
				points: make(map[ssa.Value]Set), refs: make(map[Object]Set), wholes: make(map[Object]Set),
				places: make(map[ssa.Value][]Object), literals: make(map[*ssa.Function]Set),
			}
			u.collect(f)
			a.Units = append(a.Units, u)
			a.Summaries[f] = newSummary()
		}
	}
	for grown := true; grown; {
		grown = false
		for _, u := range a.Units {
			u.solve()
			if u.summarize(a.Summaries[u.Top]) {
				grown = true
			}
		}
	}
	return a
}

func (u *Unit) collect(f *ssa.Function) {
	u.Funcs = append(u.Funcs, f)
	for _, g := range f.AnonFuncs {
		u.collect(g)
	}
}

func aggregate(t types.Type) bool {
	switch t.Underlying().(type) {
	case *types.Struct, *types.Array:
		return true
	}
	return false
}

// Points returns the objects that v leads to. It is empty for a value without
// references, such as a number or a string. A struct leads to the memory that
// holds it.
func (u *Unit) Points(v ssa.Value) Set {
	switch v := v.(type) {
	case nil, *ssa.Const, *ssa.Builtin:
		return nil
	case *ssa.Global:
		return Set{{Global: v}: true}
	case *ssa.Function:
		return Set{{Func: v}: true}
	case *ssa.Parameter:
		if !core.HasRefs(v.Type()) {
			return nil
		}
		if v.Parent() != u.Top {
			return u.literals[v.Parent()]
		}
		return Set{{Param: slices.Index(u.Top.Params, v) + 1}: true}
	}
	return u.points[v]
}

func (u *Unit) solve() {
	for {
		u.changed = false
		for _, f := range u.Funcs {
			for _, b := range f.Blocks {
				for _, i := range b.Instrs {
					u.step(i)
				}
			}
		}
		if !u.changed {
			return
		}
	}
}

func (u *Unit) set(v ssa.Value, s Set) {
	if len(s) == 0 || !core.HasRefs(v.Type()) {
		return
	}
	if u.points[v] == nil {
		u.points[v] = make(Set)
	}
	if u.points[v].add(s) {
		u.changed = true
	}
}

const maxPath = 24 // keeps a type that holds itself from making endless paths

func (o Object) at(path string) Object {
	if o.Param > 0 && strings.Contains(path, "*") {
		o.Inner = true
	}
	if o.Site != nil && len(o.Path)+len(path) <= maxPath {
		o.Path += path
	}
	return o
}

func places(s Set, path string) Set {
	out := make(Set, len(s))
	for o := range s {
		out[o.at(path)] = true
	}
	return out
}

// load returns what a value of type t leads to when it is read from the places
// in s.
func (u *Unit) load(s Set, t types.Type) Set {
	out := make(Set)
	if !core.HasRefs(t) {
		return out
	}
	seen := make(Set)
	var read func(o Object)
	read = func(o Object) {
		if seen[o] {
			return
		}
		seen[o] = true
		if o.Site == nil || aggregate(t) {
			out[o] = true
			return
		}
		out.add(u.refs[o])
		for i := 0; i <= len(o.Path); i++ {
			whole := o
			whole.Path = o.Path[:i]
			for w := range u.wholes[whole] {
				read(w.at(o.Path[i:]))
			}
		}
		if _, ok := o.Site.(*ssa.Call); ok {
			out[o] = true // memory that the called function made
		}
	}
	for o := range s {
		read(o)
	}
	return out
}

func (u *Unit) store(at, value Set, whole bool) {
	in := u.refs
	if whole {
		in = u.wholes
	}
	for o := range at {
		if o.Site == nil || len(value) == 0 {
			continue
		}
		if in[o] == nil {
			in[o] = make(Set)
			if !slices.Contains(u.places[o.Site], o) {
				u.places[o.Site] = append(u.places[o.Site], o)
			}
		}
		if in[o].add(value) {
			u.changed = true
		}
	}
}

func valueType(t types.Type) types.Type {
	if tuple, ok := t.(*types.Tuple); ok {
		return tuple.At(0).Type()
	}
	return t
}

func field(n int) string { return "." + string(rune('0'+n)) }

func result(n int) string { return "#" + string(rune('0'+n)) }

func (u *Unit) step(i ssa.Instruction) {
	switch i := i.(type) {
	case *ssa.Alloc:
		u.set(i, Set{{Site: i}: true})
	case *ssa.MakeMap:
		u.set(i, Set{{Site: i}: true})
	case *ssa.MakeSlice:
		u.set(i, Set{{Site: i}: true})
	case *ssa.MakeChan:
		u.set(i, Set{{Site: i}: true})
	case *ssa.MakeClosure:
		f := i.Fn.(*ssa.Function)
		u.set(i, Set{{Func: f}: true})
		for n, b := range i.Bindings {
			u.set(i, u.Points(b))
			u.set(f.FreeVars[n], u.Points(b))
		}
	case *ssa.Phi:
		for _, e := range i.Edges {
			u.set(i, u.Points(e))
		}
	case *ssa.UnOp:
		switch i.Op {
		case token.MUL:
			u.set(i, u.load(u.Points(i.X), i.Type()))
		case token.ARROW:
			u.set(i, u.load(places(u.Points(i.X), "*"), valueType(i.Type())))
		}
	case *ssa.FieldAddr:
		u.set(i, places(u.Points(i.X), field(i.Field)))
	case *ssa.Field:
		u.set(i, u.load(places(u.Points(i.X), field(i.Field)), i.Type()))
	case *ssa.IndexAddr:
		u.set(i, places(u.Points(i.X), "*"))
	case *ssa.Index:
		u.set(i, u.load(places(u.Points(i.X), "*"), i.Type()))
	case *ssa.Lookup:
		u.set(i, u.load(places(u.Points(i.X), "*"), valueType(i.Type())))
	case *ssa.Range:
		u.set(i, u.Points(i.X))
	case *ssa.Extract:
		switch t := i.Tuple.(type) {
		case *ssa.Next:
			if !t.IsString {
				u.set(i, u.load(places(u.Points(t.Iter.(*ssa.Range).X), "*"), i.Type()))
			}
		case *ssa.Call:
			u.set(i, u.results(t, i.Index))
		default:
			u.set(i, u.Points(i.Tuple))
		}
	case *ssa.Slice:
		u.set(i, u.Points(i.X))
	case *ssa.SliceToArrayPointer:
		u.set(i, u.Points(i.X))
	case *ssa.ChangeType:
		u.set(i, u.Points(i.X))
	case *ssa.Convert:
		if core.HasRefs(i.X.Type()) {
			u.set(i, u.Points(i.X))
		} else {
			u.set(i, Set{{Site: i}: true})
		}
	case *ssa.MultiConvert:
		u.set(i, u.Points(i.X))
	case *ssa.ChangeInterface:
		u.set(i, u.Points(i.X))
	case *ssa.MakeInterface:
		u.set(i, u.Points(i.X))
	case *ssa.TypeAssert:
		u.set(i, u.Points(i.X))
	case *ssa.Store:
		u.store(u.Points(i.Addr), u.Points(i.Val), aggregate(i.Val.Type()))
	case *ssa.MapUpdate:
		at := places(u.Points(i.Map), "*")
		u.store(at, u.Points(i.Value), aggregate(i.Value.Type()))
		u.store(at, u.Points(i.Key), aggregate(i.Key.Type()))
	case *ssa.Send:
		u.store(places(u.Points(i.Chan), "*"), u.Points(i.X), aggregate(i.X.Type()))
	case *ssa.Call:
		u.call(&i.Call)
		if i.Call.Signature().Results().Len() == 1 {
			u.set(i, u.results(i, 0))
		}
	case *ssa.Go:
		u.call(&i.Call)
	case *ssa.Defer:
		u.call(&i.Call)
	case *ssa.Select:
		for _, st := range i.States {
			if st.Send != nil {
				u.store(places(u.Points(st.Chan), "*"), u.Points(st.Send), aggregate(st.Send.Type()))
			} else {
				u.set(i, u.load(places(u.Points(st.Chan), "*"), st.Chan.Type().Underlying().(*types.Chan).Elem()))
			}
		}
	}
}

// Args returns the arguments of a call, the receiver of a method first.
func Args(c *ssa.CallCommon) []ssa.Value {
	if c.IsInvoke() {
		return append([]ssa.Value{c.Value}, c.Args...)
	}
	return c.Args
}

// Literals returns the functions of the unit that v may be.
func (u *Unit) Literals(v ssa.Value) []*ssa.Function {
	var out []*ssa.Function
	for o := range u.Points(v) {
		if o.Func != nil && slices.Contains(u.Funcs, o.Func) && o.Func != u.Top {
			out = append(out, o.Func)
		}
	}
	return out
}

// call does what a call does to memory. results has what it returns.
func (u *Unit) call(c *ssa.CallCommon) {
	args := Args(c)
	if b, ok := c.Value.(*ssa.Builtin); ok {
		if b.Name() == "copy" {
			u.moveElements(u.Points(args[0]), args[1])
		}
		return
	}
	// The parameters of a literal lead to whatever it is called with, or
	// whatever stands beside it when it is passed along.
	for n, a := range append([]ssa.Value{c.Value}, args...) {
		if n == 0 && c.IsInvoke() {
			continue
		}
		for _, f := range u.Literals(a) {
			if u.literals[f] == nil {
				u.literals[f] = make(Set)
			}
			for _, b := range args {
				if b == a {
					continue
				}
				s := u.Points(b)
				if n > 0 { // the library hands it the elements
					s = places(s, "*")
					if u.literals[f].add(u.load(s, anyType)) {
						u.changed = true
					}
				}
				if u.literals[f].add(s) {
					u.changed = true
				}
			}
		}
	}
	if f := c.StaticCallee(); f != nil {
		if sum := u.analysis.Summaries[f]; sum != nil {
			for st := range sum.Stores {
				u.store(u.Points(args[st[1]-1]), u.Points(args[st[0]-1]), true)
			}
		}
	}
}

var anyType = types.Universe.Lookup("any").Type()

// moveElements puts the elements of from into the memory of to.
func (u *Unit) moveElements(to Set, from ssa.Value) {
	var elem types.Type
	switch t := from.Type().Underlying().(type) {
	case *types.Slice:
		elem = t.Elem()
	case *types.Signature: // an iterator leads to what it walks
		if t.Params().Len() != 1 {
			return
		}
		yield, ok := t.Params().At(0).Type().Underlying().(*types.Signature)
		if !ok || yield.Params().Len() == 0 {
			return
		}
		elem = yield.Params().At(yield.Params().Len() - 1).Type()
	default:
		return
	}
	if !core.HasRefs(elem) {
		return
	}
	u.store(places(to, "*"), u.load(places(u.Points(from), "*"), elem), aggregate(elem))
}

// results returns what the n-th result of a call leads to.
func (u *Unit) results(v *ssa.Call, n int) Set {
	c := &v.Call
	args := Args(c)
	made := Object{Site: v}
	if c.Signature().Results().Len() > 1 {
		made.Path = result(n)
	}
	out := make(Set)
	if b, ok := c.Value.(*ssa.Builtin); ok {
		if b.Name() == "append" {
			out[made] = true
			if !Capped(args[0]) {
				out.add(u.Points(args[0]))
			}
			u.moveElements(out, args[0])
			u.moveElements(out, args[1])
		}
		return out
	}
	for _, f := range u.Literals(c.Value) {
		for _, r := range Returns(f) {
			out.add(u.Points(r[n]))
		}
	}
	if len(out) > 0 {
		return out
	}
	f := c.StaticCallee()
	if f != nil {
		if sum := u.analysis.Summaries[f]; sum != nil {
			out[made] = true
			for o := range sum.Returns[n] {
				out.add(u.translate(o, args))
			}
			for h := range sum.Holds[n] {
				u.store(Set{made.at(h.Path): true}, u.translate(h.Object, args), h.Whole)
			}
			return out
		}
		if Name(f) == "slices.AppendSeq" {
			out[made] = true
			if !Capped(args[0]) {
				out.add(u.Points(args[0]))
			}
			u.moveElements(out, args[0])
			u.moveElements(out, args[1])
			return out
		}
		if slices.Contains(copying, Name(f)) {
			out[made] = true
			for _, a := range args {
				u.moveElements(out, a)
			}
			return out
		}
	}
	// Any other function may hand back what it was given.
	out[made] = true
	for _, a := range args {
		out.add(u.Points(a))
	}
	return out
}

// translate turns an object of a summary into those of the caller.
func (u *Unit) translate(o Object, args []ssa.Value) Set {
	if o.Param == 0 {
		return Set{o: true}
	}
	s := u.Points(args[o.Param-1])
	if o.Inner {
		return u.load(places(s, "*"), anyType)
	}
	return s
}

// Returns returns the values of each return statement of a function.
func Returns(f *ssa.Function) [][]ssa.Value {
	var out [][]ssa.Value
	for _, b := range f.Blocks {
		if r, ok := b.Instrs[len(b.Instrs)-1].(*ssa.Return); ok {
			out = append(out, r.Results)
		}
	}
	return out
}

// Capped reports whether appending to v always makes a new array, because v is
// a slice cut to its length: s[:n:n] or slices.Clip(s).
func Capped(v ssa.Value) bool {
	switch v := v.(type) {
	case *ssa.Slice:
		return v.Max != nil && v.High != nil && same(v.High, v.Max)
	case *ssa.Call:
		f := v.Call.StaticCallee()
		return f != nil && Name(f) == "slices.Clip"
	case *ssa.Const:
		return true
	}
	return false
}

func same(a, b ssa.Value) bool {
	if a == b {
		return true
	}
	if x, y := lengthOf(a), lengthOf(b); x != nil && x == y {
		return true
	}
	c, ok := a.(*ssa.Const)
	d, ok2 := b.(*ssa.Const)
	return ok && ok2 && c.Value != nil && d.Value != nil && c.Int64() == d.Int64()
}

func lengthOf(v ssa.Value) ssa.Value {
	if c, ok := v.(*ssa.Call); ok && len(c.Call.Args) == 1 {
		if b, ok := c.Call.Value.(*ssa.Builtin); ok && b.Name() == "len" {
			return c.Call.Args[0]
		}
	}
	return nil
}

// Name returns the full name of a function, as in "slices.Clone" or
// "(*bytes.Buffer).Write".
func Name(f *ssa.Function) string {
	if o := core.Object(f); o != nil {
		return o.FullName()
	}
	return f.String()
}

// copying are the functions of the standard library whose result has a new
// array or map, with the elements of what they are given.
var copying = strings.Fields(`slices.Clone slices.Concat slices.Repeat slices.Collect slices.Sorted
	slices.SortedFunc slices.SortedStableFunc maps.Clone maps.Collect bytes.Clone bytes.Join bytes.Repeat
	bytes.Replace bytes.ReplaceAll bytes.ToUpper bytes.ToLower bytes.Map`)

// Holds returns what the memory made by the function in s leads to.
func (u *Unit) Holds(s Set) map[Held]bool {
	out := make(map[Held]bool)
	seen := make(Set)
	var walk func(o Object, path string, whole bool)
	walk = func(o Object, path string, whole bool) {
		if o.Site == nil {
			out[Held{Object: o, Path: path, Whole: whole}] = true
			return
		}
		if seen[o] || len(path) > maxPath {
			return
		}
		seen[o] = true
		for _, at := range u.places[o.Site] {
			rest, ok := strings.CutPrefix(at.Path, o.Path)
			if !ok {
				continue
			}
			for c := range u.refs[at] {
				walk(c, path+rest, false)
			}
			for c := range u.wholes[at] {
				walk(c, path+rest, true)
			}
		}
	}
	for o := range s {
		if o.Site != nil {
			walk(o, "", false)
		}
	}
	return out
}

func (u *Unit) summarize(s *Summary) bool {
	before := s.size()
	for _, values := range Returns(u.Top) {
		for n, v := range values {
			if s.Returns[n] == nil {
				s.Returns[n] = make(Set)
				s.Holds[n] = make(map[Held]bool)
			}
			for o := range u.Points(v) {
				if o.Site == nil {
					s.Returns[n][o] = true
				}
			}
			for h := range u.Holds(u.Points(v)) {
				s.Holds[n][h] = true
			}
		}
	}
	u.EachStore(func(at Set, value ssa.Value, _ token.Pos) {
		for to := range at {
			if to.Param == 0 {
				continue
			}
			for from := range u.Points(value) {
				if from.Param > 0 && from.Param != to.Param {
					s.Stores[[2]int{from.Param, to.Param}] = true
				}
			}
			for from := range u.Holds(u.Points(value)) {
				if from.Param > 0 && from.Param != to.Param {
					s.Stores[[2]int{from.Param, to.Param}] = true
				}
			}
		}
	})
	for _, f := range u.Funcs {
		EachCall(f, func(c *ssa.CallCommon, _ ssa.Instruction) {
			if f := c.StaticCallee(); f != nil && u.analysis.Summaries[f] != nil {
				args := Args(c)
				for st := range u.analysis.Summaries[f].Stores {
					for from := range u.Points(args[st[0]-1]) {
						for to := range u.Points(args[st[1]-1]) {
							if from.Param > 0 && to.Param > 0 && from.Param != to.Param {
								s.Stores[[2]int{from.Param, to.Param}] = true
							}
						}
					}
				}
			}
		})
	}
	return s.size() > before
}

// EachStore calls f for each place where a value is put into memory, with the
// objects that the memory belongs to.
func (u *Unit) EachStore(f func(at Set, value ssa.Value, pos token.Pos)) {
	for _, g := range u.Funcs {
		for _, b := range g.Blocks {
			for _, i := range b.Instrs {
				switch i := i.(type) {
				case *ssa.Store:
					f(u.Points(i.Addr), i.Val, i.Pos())
				case *ssa.MapUpdate:
					f(places(u.Points(i.Map), "*"), i.Value, i.Pos())
				case *ssa.Send:
					f(places(u.Points(i.Chan), "*"), i.X, i.Pos())
				case *ssa.Call:
					if b, ok := i.Call.Value.(*ssa.Builtin); ok && b.Name() == "append" {
						if elems, ok := core.VariadicElements(i.Call.Args[1]); ok {
							for _, e := range elems {
								f(places(u.Points(i.Call.Args[0]), "*"), e, i.Pos())
							}
						}
					}
				}
			}
		}
	}
}

// EachCall calls f for each call, go and defer statement of a function.
func EachCall(g *ssa.Function, f func(*ssa.CallCommon, ssa.Instruction)) {
	for _, b := range g.Blocks {
		for _, i := range b.Instrs {
			if c, ok := i.(ssa.CallInstruction); ok {
				f(c.Common(), i)
			}
		}
	}
}

// StoresOf returns which parameters a called function keeps in which others.
func (u *Unit) StoresOf(f *ssa.Function) [][2]int {
	s := u.analysis.Summaries[f]
	if s == nil {
		return nil
	}
	return slices.SortedFunc(maps.Keys(s.Stores), func(a, b [2]int) int {
		return cmp.Or(a[0]-b[0], a[1]-b[1])
	})
}
