// Package purity is tool 6: it infers which functions are pure, and checks
// each //profile:pure comment against that.
//
// A pure function reaches no authority, writes no package variable and reads
// none that changes, starts no task, does not write through a parameter, and
// gives a result that does not depend on the order of a map. A call of a
// function that is not known counts as impure. The Error method of an error
// is taken to be pure, and an impure one is a finding of its own.
package purity

import (
	"cmp"
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"slices"
	"strings"

	"golang.org/x/tools/go/ssa"

	"goprofile/internal/authority"
	"goprofile/internal/core"
	"goprofile/internal/flow"
)

// reason is why a function is not pure.
type reason struct {
	pos  token.Pos
	what string
}

type effects struct {
	impure *reason
	writes map[int]reason // by parameter, from 1
	calls  map[int]bool   // the parameters that are functions it runs
}

// Facts are the effects of each function outside the standard library.
type Facts struct {
	program *core.Program
	effects map[*ssa.Function]*effects
	changed map[*ssa.Global]bool // package variables written outside init
}

// Infer finds the effects of every function of a program.
func Infer(p *core.Program, a *flow.Analysis) *Facts {
	facts := &Facts{program: p, effects: make(map[*ssa.Function]*effects), changed: make(map[*ssa.Global]bool)}
	for _, u := range a.Units {
		facts.effects[u.Top] = &effects{writes: map[int]reason{}, calls: map[int]bool{}}
		if u.Top.Name() == "init" || strings.HasPrefix(u.Top.Name(), "init#") {
			continue
		}
		u.EachStore(func(at flow.Set, _ ssa.Value, _ token.Pos) {
			for o := range at {
				if o.Global != nil {
					facts.changed[o.Global] = true
				}
			}
		})
	}
	// Every function starts out pure, and loses that to a reason. That way
	// functions that call each other can be pure.
	for grown := true; grown; {
		grown = false
		for _, u := range a.Units {
			w := walker{facts: facts, unit: u, out: facts.effects[u.Top]}
			w.walk()
			grown = grown || w.grown
		}
	}
	return facts
}

// Check compares the comments with the facts.
func Check(p *core.Program, a *flow.Analysis) error {
	facts := Infer(p, a)
	for _, pkg := range p.FirstParty() {
		pkg.FuncDecls(func(d *ast.FuncDecl, o *types.Func) {
			marked := len(core.Directives(d.Doc, "pure")) > 0
			isError := d.Recv != nil && d.Name.Name == "Error" && core.ImplementsError(o.Signature().Recv().Type())
			if !marked && !isError {
				return
			}
			why, impure := facts.Why(o)
			switch {
			case impure && marked:
				p.Report("GP601", d.Name.Pos(), nil, "%s is marked pure, but %s", d.Name.Name, why)
			case impure:
				p.Report("GP602", d.Name.Pos(), nil, "the Error method of %s is not pure: %s", o.Signature().Recv().Type(), why)
			}
		})
	}
	return nil
}

// Why returns why a function is not pure, if so. A function that is not known
// is not.
func (f *Facts) Why(o *types.Func) (string, bool) {
	if o.Pkg() == nil || f.program.Lookup(o.Pkg()) == nil {
		w := walker{facts: f}
		if why, ok := w.library(o); !ok {
			return why, true
		}
		return "", false
	}
	found := false
	for g, e := range f.effects {
		if core.Object(g) != o.Origin() || g.Synthetic != "" && g.Origin() == nil {
			continue
		}
		found = true
		if r := e.first(); r != nil {
			return fmt.Sprintf("%s (line %d)", r.what, f.program.Fset.Position(r.pos).Line), true
		}
	}
	if !found {
		return "it has no body", true
	}
	return "", false
}

// first returns the reason that comes first in the source.
func (e *effects) first() *reason {
	var all []reason
	if e.impure != nil {
		all = append(all, *e.impure)
	}
	for _, r := range e.writes {
		all = append(all, r)
	}
	if len(all) == 0 {
		return nil
	}
	r := slices.MinFunc(all, func(a, b reason) int {
		return cmp.Or(cmp.Compare(a.pos, b.pos), strings.Compare(a.what, b.what))
	})
	return &r
}

type walker struct {
	facts *Facts
	unit  *flow.Unit
	out   *effects
	grown bool
}

func (w *walker) impure(pos token.Pos, format string, args ...any) {
	if w.out.impure == nil {
		w.out.impure = &reason{pos: pos, what: fmt.Sprintf(format, args...)}
		w.grown = true
	}
}

// write notes that the memory of some objects changes.
func (w *walker) write(pos token.Pos, at flow.Set, how string) {
	for o := range at {
		switch {
		case o.Param > 0:
			if _, ok := w.out.writes[o.Param]; !ok {
				p := w.unit.Top.Params[o.Param-1]
				w.out.writes[o.Param] = reason{pos, how + " the caller's " + p.Name()}
				w.grown = true
			}
		case o.Global != nil:
			w.impure(pos, "%s the package variable %s", how, o.Global.Name())
		case o.Unknown():
			w.impure(pos, "%s memory of unknown origin", how)
		}
	}
}

func (w *walker) walk() {
	for _, f := range w.unit.Funcs {
		w.mapOrder(f)
		for _, b := range f.Blocks {
			for _, i := range b.Instrs {
				w.instruction(i)
			}
		}
	}
}

func (w *walker) instruction(i ssa.Instruction) {
	switch i := i.(type) {
	case *ssa.Store:
		w.write(i.Pos(), w.unit.Points(i.Addr), "it writes to")
	case *ssa.MapUpdate:
		w.write(i.Pos(), w.unit.Points(i.Map), "it writes to")
	case *ssa.Go:
		w.impure(i.Pos(), "it starts a goroutine")
	case *ssa.Send:
		w.impure(i.Pos(), "it sends on a channel")
	case *ssa.Select:
		w.impure(i.Pos(), "it waits on channels")
	case *ssa.UnOp:
		if i.Op == token.ARROW {
			w.impure(i.Pos(), "it receives from a channel")
		}
		if i.Op == token.MUL {
			for o := range w.unit.Points(i.X) {
				if o.Global != nil && w.facts.changed[o.Global] {
					w.impure(i.Pos(), "it reads the package variable %s, which changes", o.Global.Name())
				}
				if o.Global != nil {
					w.uses(i.Pos(), o.Global.Object())
				}
			}
		}
	case *ssa.Range:
		if _, ok := i.X.Type().Underlying().(*types.Chan); ok {
			w.impure(i.Pos(), "it receives from a channel")
		}
	case ssa.CallInstruction:
		w.call(i.Common(), i.Pos())
	}
}

func (w *walker) uses(pos token.Pos, o types.Object) {
	if o == nil || o.Pkg() == nil || w.facts.program.Lookup(o.Pkg()) != nil {
		return
	}
	if kinds := authority.Of(o); len(kinds) > 0 {
		w.impure(pos, "it reaches %s through %s", strings.Join(kinds, " and "), authority.Name(o))
	}
}

func (w *walker) call(c *ssa.CallCommon, pos token.Pos) {
	args := flow.Args(c)
	if b, ok := c.Value.(*ssa.Builtin); ok {
		switch b.Name() {
		case "append":
			if !flow.Capped(args[0]) {
				w.write(pos, w.unit.Points(args[0]), "append can write to the spare room of")
			}
		case "copy", "clear", "delete":
			w.write(pos, w.unit.Points(args[0]), b.Name()+" changes")
		case "close":
			w.impure(pos, "it closes a channel")
		case "print", "println":
			w.impure(pos, "it reaches stdio through %s", b.Name())
		case "recover":
		}
		return
	}
	if c.IsInvoke() {
		w.invoke(c, pos)
		return
	}
	if f := c.StaticCallee(); f != nil {
		w.run(f, args, pos)
		return
	}
	w.value(c.Value, args, pos)
}

// value runs a function value.
func (w *walker) value(v ssa.Value, args []ssa.Value, pos token.Pos) {
	known := false
	for o := range w.unit.Points(v) {
		switch {
		case o.Func != nil:
			known = true
			w.run(o.Func, args, pos)
		case o.Param > 0 && !o.Inner && isFunction(w.unit.Top.Params[o.Param-1].Type()):
			known = true
			if !w.out.calls[o.Param] {
				w.out.calls[o.Param] = true
				w.grown = true
			}
		case w.fromLibrary(o):
			known = true
		}
	}
	if !known {
		w.impure(pos, "it calls a function value that is not known")
	}
}

func isFunction(t types.Type) bool {
	_, ok := t.Underlying().(*types.Signature)
	return ok
}

// fromLibrary reports whether a function value was made by a pure function of
// the standard library, such as maps.Keys. It does what that was given does,
// which counts where it is given.
func (w *walker) fromLibrary(o flow.Object) bool {
	c, ok := o.Site.(*ssa.Call)
	if !ok || c.Call.StaticCallee() == nil {
		return false
	}
	f := core.Object(c.Call.StaticCallee())
	if f == nil || f.Pkg() == nil || w.facts.program.Lookup(f.Pkg()) != nil {
		return false
	}
	_, pure := w.library(f)
	return pure
}

// run adds the effects of calling f. The literals of this function are left
// out, since their bodies are walked as part of it.
func (w *walker) run(f *ssa.Function, args []ssa.Value, pos token.Pos) {
	if slices.Contains(w.unit.Funcs, f) && f != w.unit.Top {
		return
	}
	o := core.Object(f)
	e := w.facts.effects[f]
	if e == nil && f.Parent() != nil {
		e = w.facts.literal(f)
	}
	if e == nil {
		switch {
		case o == nil:
			w.impure(pos, "it calls %s, which is not known", f)
		case w.facts.program.Lookup(o.Pkg()) != nil:
			w.impure(pos, "it calls %s, which has no Go body", o.Name())
		default:
			w.libraryCall(o, args, pos)
		}
		return
	}
	if e.impure != nil {
		w.impure(pos, "it calls %s, and %s", f.Name(), e.impure.what)
	}
	for n := range e.writes {
		if n <= len(args) {
			w.write(pos, w.unit.Points(args[n-1]), "calling "+f.Name()+" writes to")
		}
	}
	for n := range e.calls {
		if n <= len(args) {
			w.value(args[n-1], nil, pos)
		}
	}
}

// literal returns the effects of a function literal that another function made:
// no more than those of the function around it. It is nil when that does not
// say enough, because the literal gets or keeps memory of others.
func (f *Facts) literal(g *ssa.Function) *effects {
	for _, p := range g.Params {
		if core.HasRefs(p.Type()) {
			return nil
		}
	}
	top := g
	for top.Parent() != nil {
		top = top.Parent()
	}
	e := f.effects[top]
	if e == nil || len(e.writes)+len(e.calls) > 0 {
		return nil
	}
	return e
}

// invoke runs a method through an interface. All types that implement a sealed
// interface are known; those of another are not.
func (w *walker) invoke(c *ssa.CallCommon, pos token.Pos) {
	t := c.Value.Type()
	if core.IsError(t) || c.Method.Name() == "Error" && core.ImplementsError(t) {
		return
	}
	sum, ok := core.Sealed(t)
	if !ok || w.facts.program.Lookup(sum.Pkg()) == nil {
		w.impure(pos, "it calls %s through the interface %s, whose types are not known", c.Method.Name(), types.TypeString(t, types.RelativeTo(w.unit.Top.Pkg.Pkg)))
		return
	}
	args := flow.Args(c)
	for _, v := range core.Variants(sum) {
		sel := types.NewMethodSet(v).Lookup(c.Method.Pkg(), c.Method.Name())
		if sel == nil {
			continue
		}
		if f := w.facts.program.Prog.FuncValue(sel.Obj().(*types.Func)); f != nil {
			w.run(f, args, pos)
		}
	}
}

// pureLibrary are the packages of the standard library whose functions are
// pure, apart from what they write through a parameter and run for a caller.
var pureLibrary = strings.Fields(`bufio bytes cmp container/heap container/list container/ring crypto/md5
	crypto/sha1 crypto/sha256 crypto/sha512 encoding/base32 encoding/base64 encoding/binary encoding/csv
	encoding/hex errors fmt hash hash/adler32 hash/crc32 hash/crc64 hash/fnv html io iter maps math math/big math/bits
	math/cmplx math/rand math/rand/v2 net/netip net/url path path/filepath regexp regexp/syntax slices sort
	strconv strings text/tabwriter time unicode unicode/utf16 unicode/utf8`)

// library reports whether a function of the standard library is pure when what
// it is given is.
func (w *walker) library(o *types.Func) (string, bool) {
	if o.Pkg() == nil {
		return "", true // the Error method of the built-in error
	}
	if kinds := authority.Of(o); len(kinds) > 0 {
		return fmt.Sprintf("it reaches %s through %s", strings.Join(kinds, " and "), authority.Name(o)), false
	}
	if !slices.Contains(pureLibrary, o.Pkg().Path()) {
		return fmt.Sprintf("it calls %s, which is not known to be pure", authority.Name(o)), false
	}
	return "", true
}

// readers are methods with a pointer receiver that do not change it.
var readers = strings.Fields(`(*strings.Builder).String (*strings.Builder).Len (*strings.Builder).Cap
	(*bytes.Buffer).String (*bytes.Buffer).Len (*bytes.Buffer).Bytes (*bytes.Buffer).Cap (*strings.Replacer).Replace
	(*math/big.Int).String (*math/big.Int).Cmp (*math/big.Int).Sign (*math/big.Int).Int64 (*math/big.Int).IsInt64
	(*math/big.Rat).String (*math/big.Rat).Cmp (*math/big.Rat).Sign (*net/url.URL).String (*net/url.URL).Query
	(*strconv.NumError).Error (*strconv.NumError).Unwrap (*container/list.List).Len (*container/list.List).Front
	(*container/list.List).Back (*container/list.Element).Next (*container/list.Element).Prev`)

// writers are functions that write through their first argument. Of the
// methods, all with a pointer receiver do, but for readers and those of a
// regexp.
var writers = strings.Fields(`slices.Sort slices.SortFunc slices.SortStableFunc slices.Reverse slices.Insert
	slices.Delete slices.DeleteFunc slices.Replace slices.Compact slices.CompactFunc slices.AppendSeq slices.Grow
	maps.Copy maps.DeleteFunc maps.Insert sort.Sort sort.Stable sort.Slice sort.SliceStable sort.Ints sort.Strings
	sort.Float64s container/heap.Init container/heap.Push container/heap.Pop container/heap.Fix container/heap.Remove
	fmt.Fprint fmt.Fprintf fmt.Fprintln io.WriteString io.Copy strconv.AppendInt strconv.AppendUint strconv.AppendFloat
	strconv.AppendBool strconv.AppendQuote strconv.AppendQuoteRune utf8.AppendRune unicode/utf8.AppendRune fmt.Append
	fmt.Appendf fmt.Appendln encoding/binary.PutUvarint encoding/binary.PutVarint unicode/utf8.EncodeRune
	encoding/binary.Write encoding/binary.AppendUvarint encoding/binary.AppendVarint encoding/hex.Encode`)

// secondWriters write through their second argument.
var secondWriters = strings.Fields(`io.ReadFull io.ReadAtLeast fmt.Sscan fmt.Sscanf fmt.Sscanln fmt.Fscan encoding/binary.Read`)

func (w *walker) libraryCall(o *types.Func, args []ssa.Value, pos token.Pos) {
	if why, ok := w.library(o); !ok {
		w.impure(pos, "%s", why)
		return
	}
	name := o.Origin().FullName()
	if o.Signature().Recv() != nil {
		w.libraryMethod(o, args[0], pos)
	} else if len(args) > 0 {
		if slices.Contains(writers, name) {
			w.write(pos, w.unit.Points(args[0]), name+" changes")
		}
		if slices.Contains(secondWriters, name) {
			for _, a := range args[1:] {
				w.write(pos, w.unit.Points(a), name+" writes to")
			}
		}
	}
	// The library runs the functions it is handed, and prints values with
	// their own methods.
	for n, a := range args {
		if _, ok := a.Type().Underlying().(*types.Signature); ok {
			if k, isNil := a.(*ssa.Const); !isNil || k.Value != nil {
				w.value(a, args, pos)
			}
			continue
		}
		if o.Signature().Variadic() && n == len(args)-1 {
			elems, ok := core.VariadicElements(a)
			if !ok && types.IsInterface(a.Type().Underlying().(*types.Slice).Elem()) {
				w.impure(pos, "%s prints values whose types are not known", name)
			}
			verbs := verbsOf(name, args)
			for i, e := range elems {
				if i < len(verbs) && (verbs[i] == 'T' || verbs[i] == 'p') {
					continue // these look at the type or the address
				}
				w.handed(e, name, pos)
			}
			continue
		}
		w.handed(a, name, pos)
	}
}

// verbsOf returns the verb of each value given to a function such as Sprintf,
// or nothing when the format is not known or does not take them in order.
func verbsOf(name string, args []ssa.Value) []byte {
	if !strings.HasPrefix(name, "fmt.") || !strings.HasSuffix(name, "f") || len(args) < 2 {
		return nil
	}
	c, ok := args[len(args)-2].(*ssa.Const)
	if !ok || c.Value == nil || c.Value.Kind() != constant.String {
		return nil
	}
	format := constant.StringVal(c.Value)
	if strings.ContainsAny(format, "*[") {
		return nil
	}
	var out []byte
	for {
		_, rest, found := strings.Cut(format, "%")
		if !found {
			return out
		}
		rest = strings.TrimLeft(rest, "+-# 0123456789.")
		if rest == "" {
			return out
		}
		if rest[0] != '%' {
			out = append(out, rest[0])
		}
		format = rest[1:]
	}
}

// libraryMethod adds the effects of a method of the standard library on its
// receiver.
func (w *walker) libraryMethod(o *types.Func, receiver ssa.Value, pos token.Pos) {
	if why, ok := w.library(o); !ok {
		w.impure(pos, "%s", why)
		return
	}
	name := o.Origin().FullName()
	_, pointer := o.Signature().Recv().Type().Underlying().(*types.Pointer)
	if pointer && !slices.Contains(readers, name) && o.Pkg().Path() != "regexp" {
		w.write(pos, w.unit.Points(receiver), name+" changes")
	}
}

// handed adds the effects of the methods that the library may run on a value
// that it is given as an interface.
func (w *walker) handed(v ssa.Value, name string, pos token.Pos) {
	for {
		c, ok := v.(*ssa.ChangeInterface)
		if !ok {
			break
		}
		v = c.X
	}
	if !types.IsInterface(v.Type()) || core.IsError(v.Type()) {
		return
	}
	if c, ok := v.(*ssa.Const); ok && c.Value == nil {
		return
	}
	i := v.Type().Underlying().(*types.Interface)
	var run []*types.Func
	m, made := v.(*ssa.MakeInterface)
	switch {
	case !made && i.NumMethods() == 0:
		w.impure(pos, "%s is given a value whose type is not known", name)
		return
	case !made:
		sum, ok := core.Sealed(v.Type())
		if !ok || w.facts.program.Lookup(sum.Pkg()) == nil {
			w.impure(pos, "%s runs the methods of an interface whose types are not known", name)
			return
		}
		f := core.FormatOf(v.Type())
		run = f.Methods
	case i.NumMethods() == 0:
		f := core.FormatOf(m.X.Type())
		if f.Unknown {
			w.impure(pos, "%s prints a value that holds an interface whose types are not known", name)
			return
		}
		run = f.Methods
	default:
		set := types.NewMethodSet(m.X.Type())
		for want := range i.Methods() {
			if sel := set.Lookup(want.Pkg(), want.Name()); sel != nil {
				run = append(run, sel.Obj().(*types.Func))
			}
		}
	}
	args := []ssa.Value{v}
	for _, method := range run {
		if method.Pkg() == nil || w.facts.program.Lookup(method.Pkg()) == nil {
			w.libraryMethod(method, v, pos)
			continue
		}
		if g := w.facts.program.Prog.FuncValue(method); g != nil {
			// A method that writes to its receiver writes to v's memory; the
			// other parameters belong to the library.
			w.run(g, args, pos)
		}
	}
}
