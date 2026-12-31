package contract

import (
	"fmt"
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"maps"
	"slices"
	"strings"

	"golang.org/x/tools/go/ssa"

	"goprofile/internal/core"
	"goprofile/internal/flow"
)

// member is an error that a function can return. Exactly one of its parts is
// set.
type member struct {
	variable *types.Var // a package variable
	typ      string     // a type, as TypeString gives it
	param    int        // the error passed as this parameter, from 1, or those that a function passed there returns
	unnamed  string     // an error that nobody can name, and where it is made
	unknown  string     // the errors of something that cannot be looked into
}

func (m member) String() string {
	switch {
	case m.variable != nil:
		return m.variable.Pkg().Name() + "." + m.variable.Name()
	case m.typ != "":
		return shortType(m.typ)
	case m.param > 0:
		return fmt.Sprintf("the errors of parameter %d", m.param)
	case m.unnamed != "":
		return "an error without a name, made by " + m.unnamed
	}
	return "the errors of " + m.unknown
}

func shortType(s string) string {
	star := ""
	if rest, ok := strings.CutPrefix(s, "*"); ok {
		star, s = "*", rest
	}
	return star + s[strings.LastIndex(s, "/")+1:]
}

type set map[member]token.Pos // where the function gets it

// sets infers the errors that each function can return.
type sets struct {
	*core.Program
	of       map[*ssa.Function]set
	units    map[*ssa.Function]*flow.Unit
	declared map[*types.Func]set // by the errors comment; this is what a caller relies on
}

// library has the errors of functions of the standard library that are common
// and documented. The functions of a package can share an entry, "pkg.*".
var library = map[string]string{
	"strconv.*":                      "*strconv.NumError",
	"os.*":                           "*io/fs.PathError",
	"os.Rename":                      "*os.LinkError",
	"os.Link":                        "*os.LinkError",
	"os.Symlink":                     "*os.LinkError",
	"io.ReadFull":                    "io.EOF io.ErrUnexpectedEOF",
	"(context.Context).Err":          "context.Canceled context.DeadlineExceeded",
	"time.Parse":                     "*time.ParseError",
	"time.ParseInLocation":           "*time.ParseError",
	"net/url.Parse":                  "*net/url.Error",
	"(*strings.Builder).WriteString": "",
	"(*strings.Builder).WriteByte":   "",
	"(*strings.Builder).WriteRune":   "",
	"(*strings.Builder).Write":       "",
	"(*bytes.Buffer).WriteString":    "",
	"(*bytes.Buffer).Write":          "",
	"(*bytes.Buffer).WriteByte":      "",
	"(*bytes.Buffer).WriteRune":      "",
}

func infer(p *core.Program, a *flow.Analysis, contracts []*Contract) *sets {
	s := &sets{Program: p, of: make(map[*ssa.Function]set), units: make(map[*ssa.Function]*flow.Unit), declared: make(map[*types.Func]set)}
	s.interfaceMethods(p)
	for _, c := range contracts {
		if c.Declared {
			s.declared[c.Func] = c.members()
		}
	}
	for _, u := range a.Units {
		for _, f := range u.Funcs {
			s.units[f] = u
		}
	}
	var funcs []*ssa.Function
	for _, f := range p.Funcs {
		r := f.Signature.Results()
		if r.Len() > 0 && core.ImplementsError(r.At(r.Len()-1).Type()) {
			funcs = append(funcs, f)
			s.of[f] = make(set)
		}
	}
	for grown := true; grown; {
		grown = false
		for _, f := range funcs {
			t := tracer{sets: s, f: f, out: s.of[f], seen: make(map[ssa.Value]bool)}
			n := len(t.out)
			for _, b := range f.Blocks {
				if r, ok := b.Instrs[len(b.Instrs)-1].(*ssa.Return); ok {
					t.trace(r.Results[len(r.Results)-1], b, r.Pos())
				}
			}
			grown = grown || len(t.out) > n
		}
	}
	return s
}

// interfaceMethods reads the errors comments of the methods of interfaces,
// which stand for the functions behind them.
func (s *sets) interfaceMethods(p *core.Program) {
	for _, pkg := range p.FirstParty() {
		for _, file := range pkg.Syntax {
			ast.Inspect(file, func(n ast.Node) bool {
				i, ok := n.(*ast.InterfaceType)
				if !ok {
					return true
				}
				for _, m := range i.Methods.List {
					if len(m.Names) != 1 || len(core.Directives(m.Doc, "errors")) == 0 {
						continue
					}
					f, ok := pkg.TypesInfo.Defs[m.Names[0]].(*types.Func)
					if !ok {
						continue
					}
					c := &Contract{Pkg: pkg, Decl: &ast.FuncDecl{Name: m.Names[0]}, Func: f}
					reader{Program: p, c: c}.errors(m.Doc)
					s.declared[f] = c.members()
				}
				return true
			})
		}
	}
}

func (c *Contract) members() set {
	out := make(set)
	for i := range c.Errors {
		for _, m := range c.named(i) {
			out[m] = c.At.Pos
		}
	}
	return out
}

// named returns the errors that the i-th name of an errors comment stands for.
func (c *Contract) named(i int) []member {
	switch o := c.Errors[i].(type) {
	case *types.Var:
		if n := slices.Index(parameters(c.Func), o); n >= 0 {
			return []member{{param: n + 1}}
		}
		return []member{{variable: o}}
	case *types.TypeName:
		if c.Pointers[i] {
			return []member{{typ: "*" + types.TypeString(o.Type(), nil)}}
		}
		if sum := variants(o.Type()); sum != nil {
			return sum
		}
		return []member{{typ: types.TypeString(o.Type(), nil)}}
	}
	return nil
}

// variants returns the errors that a sum of errors can be.
func variants(t types.Type) []member {
	sum, ok := core.Sealed(t)
	if !ok || !core.ImplementsError(t) {
		return nil
	}
	var out []member
	for _, v := range core.Variants(sum) {
		out = append(out, member{typ: types.TypeString(v, nil)})
	}
	return out
}

// parameters returns the parameters of a function, the receiver first.
func parameters(f *types.Func) []*types.Var {
	var out []*types.Var
	if r := f.Signature().Recv(); r != nil {
		out = append(out, r)
	}
	return slices.AppendSeq(out, f.Signature().Params().Variables())
}

type tracer struct {
	*sets
	f    *ssa.Function
	out  set
	seen map[ssa.Value]bool
}

func (t *tracer) add(m member, pos token.Pos) {
	if _, ok := t.out[m]; !ok {
		t.out[m] = pos
	}
}

// trace adds the errors that v can be when control is in the block at.
func (t *tracer) trace(v ssa.Value, at *ssa.BasicBlock, pos token.Pos) {
	if t.seen[v] {
		return
	}
	switch v.(type) {
	case *ssa.Phi, *ssa.Alloc:
		t.seen[v] = true
	}
	if v.Pos().IsValid() {
		pos = v.Pos()
	}
	if c, ok := v.(*ssa.Const); ok && c.Value == nil && types.IsInterface(c.Type()) {
		return
	}
	if sum := variants(v.Type()); sum != nil {
		for _, m := range sum {
			t.add(m, pos)
		}
		return
	}
	switch v := v.(type) {
	case *ssa.Const:
	case *ssa.Phi:
		for n, e := range v.Edges {
			t.trace(e, v.Block().Preds[n], pos)
		}
	case *ssa.ChangeInterface:
		t.trace(v.X, at, pos)
	case *ssa.MakeInterface:
		if c, ok := v.X.(*ssa.Const); ok && c.IsNil() {
			t.add(member{unnamed: "a nil " + types.TypeString(v.X.Type(), nil)}, pos)
			return
		}
		t.add(member{typ: types.TypeString(v.X.Type(), nil)}, pos)
	case *ssa.TypeAssert:
		if types.IsInterface(v.AssertedType) {
			t.trace(v.X, at, pos)
		} else {
			t.add(member{typ: types.TypeString(v.AssertedType, nil)}, pos)
		}
	case *ssa.Extract:
		if c, ok := v.Tuple.(*ssa.Call); ok {
			t.call(c, v, at, pos)
			return
		}
		t.trace(v.Tuple, at, pos)
	case *ssa.Call:
		t.call(v, v, at, pos)
	case *ssa.Parameter:
		if v.Parent().Parent() != nil {
			t.add(member{unknown: "a function literal's parameter " + v.Name()}, pos)
			return
		}
		t.add(member{param: slices.Index(v.Parent().Params, v) + 1}, pos)
	case *ssa.UnOp:
		t.load(v, pos)
	default:
		if !types.IsInterface(v.Type()) && core.ImplementsError(v.Type()) {
			t.add(member{typ: types.TypeString(v.Type(), nil)}, pos)
			return
		}
		t.add(member{unknown: "a value whose origin is not clear"}, pos)
	}
}

func (t *tracer) load(v *ssa.UnOp, pos token.Pos) {
	switch from := v.X.(type) {
	case *ssa.Global:
		if o, ok := from.Object().(*types.Var); ok {
			t.add(member{variable: o}, pos)
		}
	case *ssa.Alloc:
		t.stores(from, pos)
	case *ssa.FreeVar:
		// A variable of the function around this one.
		f := from.Parent()
		n := slices.Index(f.FreeVars, from)
		for _, r := range *f.Referrers() {
			if m, ok := r.(*ssa.MakeClosure); ok {
				if a, ok := m.Bindings[n].(*ssa.Alloc); ok {
					t.stores(a, pos)
				}
			}
		}
	case *ssa.FieldAddr:
		if t.local(v, pos) {
			return
		}
		s := from.X.Type().Underlying().(*types.Pointer).Elem()
		t.add(member{unknown: "the field " + shortType(types.TypeString(s, nil)) + "." + s.Underlying().(*types.Struct).Field(from.Field).Name()}, pos)
	default:
		if !t.local(v, pos) {
			t.add(member{unknown: "a value read from memory"}, pos)
		}
	}
}

// local adds what the function puts into memory that it made itself, such as a
// slice of errors, and reports false when the memory may be another's.
func (t *tracer) local(v *ssa.UnOp, pos token.Pos) bool {
	u := t.units[t.f]
	if u == nil {
		return false
	}
	from := u.Points(v.X)
	for o := range from {
		if _, call := o.Site.(*ssa.Call); o.Site == nil || call {
			return false
		}
	}
	if len(from) == 0 || t.handedOn(u, from) {
		return false
	}
	if t.seen[v] {
		return true
	}
	t.seen[v] = true
	u.EachStore(func(at flow.Set, value ssa.Value, _ token.Pos) {
		if !types.Identical(value.Type(), v.Type()) {
			return
		}
		for o := range at {
			if from[o] {
				t.trace(value, nil, pos)
				return
			}
		}
	})
	return true
}

// stores adds what is put into a variable, by the function or a literal in it.
func (t *tracer) stores(a *ssa.Alloc, pos token.Pos) {
	if t.seen[a] {
		return
	}
	t.seen[a] = true
	var visit func(addr ssa.Value)
	visit = func(addr ssa.Value) {
		if addr.Referrers() == nil {
			return
		}
		for _, r := range *addr.Referrers() {
			switch r := r.(type) {
			case *ssa.Store:
				if r.Addr == addr {
					t.trace(r.Val, r.Block(), pos)
				}
			case *ssa.MakeClosure:
				for n, b := range r.Bindings {
					if b == addr {
						visit(r.Fn.(*ssa.Function).FreeVars[n])
					}
				}
			}
		}
	}
	visit(a)
}

// handedOn reports whether a function of the program, which may put errors into
// it, is given some of the memory.
func (t *tracer) handedOn(u *flow.Unit, memory flow.Set) bool {
	found := false
	for _, g := range u.Funcs {
		flow.EachCall(g, func(c *ssa.CallCommon, _ ssa.Instruction) {
			if _, builtin := c.Value.(*ssa.Builtin); builtin {
				return
			}
			if f := c.StaticCallee(); f != nil && t.PackageOf(f) == nil {
				return
			}
			for _, a := range flow.Args(c) {
				for o := range u.Points(a) {
					for m := range memory {
						found = found || o.Site != nil && o.Site == m.Site
					}
				}
			}
		})
	}
	return found
}

// call adds the errors of a call, less those that the code has ruled out.
func (t *tracer) call(c *ssa.Call, result ssa.Value, at *ssa.BasicBlock, pos token.Pos) {
	out := make(set)
	t.callErrors(c, out, pos)
	without := t.ruledOut(result, at)
	for m, p := range out {
		if !without[m] {
			t.add(m, p)
		}
	}
}

func (t *tracer) callErrors(c *ssa.Call, out set, pos token.Pos) {
	into := &tracer{sets: t.sets, f: t.f, out: out, seen: maps.Clone(t.seen)}
	args := flow.Args(&c.Call)
	if c.Call.IsInvoke() {
		if declared, ok := t.declared[c.Call.Method]; ok {
			for m := range declared {
				out[m] = pos
			}
			return
		}
		name := c.Call.Method.FullName()
		if !into.library(name, pos) {
			out[member{unknown: name}] = pos
		}
		return
	}
	f := c.Call.StaticCallee()
	if f == nil {
		into.function(c.Call.Value, pos)
		return
	}
	errs, known := t.of[f]
	if o := core.Object(f); known && o != nil {
		if declared, ok := t.declared[o]; ok {
			errs = declared
		}
	}
	name := flow.Name(f)
	switch {
	case known:
		for m := range errs {
			switch {
			case m.param == 0:
				out[m] = pos
			case types.IsInterface(args[m.param-1].Type()):
				into.trace(args[m.param-1], c.Block(), pos)
			default:
				into.function(args[m.param-1], pos)
			}
		}
	default:
		switch name {
		case "errors.New":
			out[member{unnamed: "errors.New"}] = pos
		case "errors.Join":
			elems, ok := core.VariadicElements(args[0])
			if !ok {
				out[member{unknown: "a slice given to errors.Join"}] = pos
			}
			for _, e := range elems {
				into.trace(e, c.Block(), pos)
			}
		case "errors.Unwrap":
			out[member{unknown: name}] = pos
		case "fmt.Errorf":
			into.wrapped(args, c, pos)
		default:
			if !into.library(name, pos) {
				out[member{unknown: name}] = pos
			}
		}
	}
}

// function adds the errors that a function value returns.
func (t *tracer) function(v ssa.Value, pos token.Pos) {
	u := t.units[t.f]
	if u == nil {
		t.add(member{unknown: "a function value"}, pos)
		return
	}
	found := false
	for o := range u.Points(v) {
		switch {
		case o.Func != nil:
			found = true
			errs, ok := t.of[o.Func]
			if !ok {
				t.add(member{unknown: o.Func.Name()}, pos)
			}
			for m := range errs {
				if m.param > 0 {
					m = member{unknown: "what " + o.Func.Name() + " is given"}
				}
				t.add(m, pos)
			}
		case o.Param > 0 && !o.Inner && isFunction(u.Top.Params[o.Param-1].Type()):
			found = true
			t.add(member{param: o.Param}, pos)
		}
	}
	if !found {
		t.add(member{unknown: "a function value"}, pos)
	}
}

func isFunction(t types.Type) bool {
	_, ok := t.Underlying().(*types.Signature)
	return ok
}

// wrapped adds the errors that fmt.Errorf wraps with %w. Without any, the
// error is one that nobody can name.
func (t *tracer) wrapped(args []ssa.Value, c *ssa.Call, pos token.Pos) {
	format, ok := args[0].(*ssa.Const)
	if !ok || !strings.Contains(constant.StringVal(format.Value), "%w") {
		t.add(member{unnamed: "fmt.Errorf"}, pos)
		return
	}
	elems, _ := core.VariadicElements(args[1])
	for _, e := range elems {
		switch v := e.(type) {
		case *ssa.ChangeInterface:
			if core.ImplementsError(v.X.Type()) {
				t.trace(v.X, c.Block(), pos)
			}
		case *ssa.MakeInterface:
			if core.ImplementsError(v.X.Type()) {
				t.trace(v, c.Block(), pos)
			}
		}
	}
}

func (t *tracer) library(name string, pos token.Pos) bool {
	errs, ok := library[name]
	if !ok && !strings.HasPrefix(name, "(") {
		errs, ok = library[name[:strings.LastIndex(name, ".")]+".*"]
	}
	if !ok {
		return false
	}
	for e := range strings.FieldsSeq(errs) {
		if strings.HasPrefix(e, "*") {
			t.add(member{typ: e}, pos)
			continue
		}
		dot := strings.LastIndex(e, ".")
		if v := t.variable(e[:dot], e[dot+1:]); v != nil {
			t.add(member{variable: v}, pos)
		}
	}
	return true
}

func (t *tracer) variable(pkg, name string) *types.Var {
	for _, p := range t.Packages {
		for _, i := range allImports(p.Types) {
			if i.Path() == pkg {
				v, _ := i.Scope().Lookup(name).(*types.Var)
				return v
			}
		}
	}
	return nil
}

// ruledOut returns the errors that v cannot be in a block, because the way
// there leads through a failed errors.Is or comparison with them.
func (t *tracer) ruledOut(v ssa.Value, at *ssa.BasicBlock) map[member]bool {
	out := make(map[member]bool)
	for b := at; b != nil; b = b.Idom() {
		d := b.Idom()
		if d == nil {
			break
		}
		branch, ok := d.Instrs[len(d.Instrs)-1].(*ssa.If)
		if !ok || d.Succs[1] != b || len(b.Preds) != 1 {
			continue
		}
		var target ssa.Value
		switch cond := branch.Cond.(type) {
		case *ssa.Call:
			f := cond.Call.StaticCallee()
			if f != nil && flow.Name(f) == "errors.Is" && cond.Call.Args[0] == v {
				target = cond.Call.Args[1]
			}
		case *ssa.BinOp:
			if cond.Op == token.EQL && cond.X == v {
				target = cond.Y
			}
		}
		if load, ok := target.(*ssa.UnOp); ok {
			if g, ok := load.X.(*ssa.Global); ok {
				if o, ok := g.Object().(*types.Var); ok {
					out[member{variable: o}] = true
				}
			}
		}
	}
	return out
}

func checkErrors(p *core.Program, a *flow.Analysis, contracts []*Contract) {
	sets := infer(p, a, contracts)
	byFunc := make(map[*types.Func]*Contract)
	for _, c := range contracts {
		byFunc[c.Func] = c
	}
	for _, f := range p.Funcs {
		o := core.Object(f)
		pkg := p.PackageOf(f)
		inferred, returns := sets.of[f]
		if o == nil || !pkg.First || !returns || f.Synthetic != "" && f.Origin() == nil {
			continue
		}
		c := byFunc[o]
		if c == nil || !c.Declared {
			results := o.Signature().Results()
			switch {
			case !p.Config.RequireErrors || !o.Exported() || pkg.Name == "main":
			case o.Name() == "Unwrap" && o.Signature().Recv() != nil: // it did not fail
			case variants(results.At(results.Len()-1).Type()) != nil: // the type says which
			default:
				p.Report("GP805", o.Pos(), nil, "%s returns an error but does not declare which; add //profile:errors %s", o.Name(), list(inferred))
			}
			continue
		}
		declared := c.members()
		open := false
		for _, m := range sorted(inferred) {
			if _, ok := declared[m]; ok {
				continue
			}
			switch {
			case m.unknown != "":
				open = true
				p.Report("GP804", inferred[m], nil, "%s declares its errors, but it returns %s, which are not known; turn them into an error of its own", o.Name(), m)
			case m.param > 0:
				open = true // the caller knows
			default:
				p.Report("GP802", inferred[m], nil, "%s can return %s, which its errors comment does not have", o.Name(), m)
			}
		}
		if open {
			continue
		}
		for i, e := range c.Errors {
			if !slices.ContainsFunc(c.named(i), func(m member) bool { _, ok := inferred[m]; return ok }) {
				p.Report("GP803", c.At.Pos, nil, "%s declares %s but never returns it", o.Name(), e.Name())
			}
		}
	}
}

func sorted(s set) []member {
	return slices.SortedFunc(maps.Keys(s), func(a, b member) int { return strings.Compare(a.String(), b.String()) })
}

func list(s set) string {
	if len(s) == 0 {
		return "none"
	}
	var names []string
	for _, m := range sorted(s) {
		names = append(names, m.String())
	}
	return strings.Join(names, ", ")
}
