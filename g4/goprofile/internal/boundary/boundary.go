// Package boundary is tool 7: an exported function may not return or keep a
// slice, map or pointer of its caller without a copy, since a change on one
// side would then show on the other.
//
// It looks at what is handed over itself, as slices.Clone does: the slice in
// the result, not a slice that one of its elements holds. Free to pass are a
// method's own receiver, and pointers to values that cannot be copied, such as
// one with a lock, or to an opaque type of the standard library.
package boundary

import (
	"go/ast"
	"go/token"
	"go/types"
	"strings"

	"golang.org/x/tools/go/ssa"

	"goprofile/internal/core"
	"goprofile/internal/flow"
)

// Check looks at each exported function of the module.
func Check(p *core.Program, a *flow.Analysis) error {
	for _, u := range a.Units {
		pkg := p.PackageOf(u.Top)
		o := core.Object(u.Top)
		if !pkg.First || o == nil || !exported(o) || u.Top.Synthetic != "" && u.Top.Origin() == nil {
			continue
		}
		c := checker{Program: p, unit: u, pkg: pkg}
		c.results()
		c.stores()
	}
	return nil
}

func exported(o *types.Func) bool {
	if !o.Exported() {
		return false
	}
	r := o.Signature().Recv()
	if r == nil {
		return true
	}
	t := r.Type()
	if p, ok := t.(*types.Pointer); ok {
		t = p.Elem()
	}
	named, ok := types.Unalias(t).(*types.Named)
	return ok && named.Obj().Exported()
}

type checker struct {
	*core.Program
	unit *flow.Unit
	pkg  *core.Package
}

// reference reports whether t is one of the types that the rule is about, and
// what to call it.
func (c *checker) reference(t types.Type) (string, bool) {
	switch u := t.Underlying().(type) {
	case *types.Slice:
		return "slice", true
	case *types.Map:
		return "map", true
	case *types.Pointer:
		if !c.copyable(u.Elem(), nil) {
			return "", false
		}
		return "pointer", true
	}
	return "", false
}

// copyable reports whether a value of type t may be copied. It may not when it
// holds a lock, or belongs to the standard library, which has a function for
// it if it may.
func (c *checker) copyable(t types.Type, seen []types.Type) bool {
	for _, s := range seen {
		if s == t {
			return true
		}
	}
	seen = append(seen, t)
	if named, ok := types.Unalias(t).(*types.Named); ok && named.Obj().Pkg() != nil {
		s, isStruct := named.Underlying().(*types.Struct)
		if isStruct && c.Lookup(named.Obj().Pkg()) == nil {
			for f := range s.Fields() {
				if !f.Exported() {
					return false
				}
			}
		}
	}
	switch u := t.Underlying().(type) {
	case *types.Struct:
		for f := range u.Fields() {
			if !c.copyable(f.Type(), seen) {
				return false
			}
		}
	case *types.Array:
		return c.copyable(u.Elem(), seen)
	}
	return true
}

func (c *checker) param(n int) string {
	p := c.unit.Top.Params[n-1]
	if n == 1 && c.unit.Top.Signature.Recv() != nil {
		return "the receiver"
	}
	return "the caller's " + p.Name()
}

func (c *checker) fix(v ssa.Value, at token.Pos, kind string) []core.Edit {
	if kind == "pointer" {
		return nil
	}
	expr := c.expression(v, at)
	if expr == nil {
		return nil
	}
	clone := "slices.Clone("
	if kind == "map" {
		clone = "maps.Clone("
	}
	return []core.Edit{c.Edit(expr.Pos(), expr.Pos(), clone), c.Edit(expr.End(), expr.End(), ")")}
}

func advice(kind string) string {
	switch kind {
	case "slice":
		return "return or keep slices.Clone of it"
	case "map":
		return "return or keep maps.Clone of it"
	}
	return "use the value, or a pointer to a copy of it"
}

// results checks what the function returns.
func (c *checker) results() {
	f := c.unit.Top
	for _, b := range f.Blocks {
		r, ok := b.Instrs[len(b.Instrs)-1].(*ssa.Return)
		if !ok {
			continue
		}
		for n, v := range r.Results {
			if c.reportedElsewhere(v) {
				continue
			}
			if kind, ok := c.reference(v.Type()); ok {
				for o := range c.unit.Points(v) {
					if o.Param == 0 || c.isReceiver(v, o) {
						continue
					}
					c.Report("GP701", c.resultPos(r, n), c.fix(v, c.resultPos(r, n), kind),
						"%s returns a %s that belongs to %s; %s", f.Name(), kind, c.param(o.Param), advice(kind))
				}
			}
			for h := range c.unit.Holds(c.unit.Points(v)) {
				if h.Param == 0 || h.Whole || strings.Contains(h.Path, "*") && h.Inner {
					continue
				}
				if kind, ok := c.heldKind(h); ok {
					c.Report("GP701", c.resultPos(r, n), nil,
						"what %s returns holds a %s that belongs to %s; %s", f.Name(), kind, c.param(h.Param), advice(kind))
				}
			}
		}
	}
}

// reportedElsewhere reports whether v is the result of another exported
// function, which is checked on its own.
func (c *checker) reportedElsewhere(v ssa.Value) bool {
	if e, ok := v.(*ssa.Extract); ok {
		v = e.Tuple
	}
	call, ok := v.(*ssa.Call)
	if !ok {
		return false
	}
	g := call.Call.StaticCallee()
	if g == nil || g == c.unit.Top {
		return false
	}
	pkg := c.PackageOf(g)
	o := core.Object(g)
	return pkg != nil && pkg.First && o != nil && exported(o)
}

func (c *checker) isReceiver(v ssa.Value, o flow.Object) bool {
	r := c.unit.Top.Signature.Recv()
	return o.Param == 1 && r != nil && types.Identical(v.Type(), r.Type())
}

// heldKind returns what kind of reference a parameter is that ends up inside
// something else. The store that put it there knows its type.
func (c *checker) heldKind(h flow.Held) (string, bool) {
	kind, found := "", false
	c.unit.EachStore(func(_ flow.Set, value ssa.Value, _ token.Pos) {
		if found || !c.unit.Points(value)[h.Object] {
			return
		}
		if types.IsInterface(value.Type()) {
			return
		}
		kind, found = c.reference(value.Type())
	})
	if !found { // it was put there by a function that this one calls
		p := c.unit.Top.Params[h.Param-1]
		if h.Inner {
			return "", false
		}
		if r := c.unit.Top.Signature.Recv(); r != nil && h.Param == 1 {
			return "", false
		}
		return c.reference(p.Type())
	}
	return kind, found
}

// stores checks what the function puts into memory that outlives the call.
func (c *checker) stores() {
	f := c.unit.Top
	c.unit.EachStore(func(at flow.Set, value ssa.Value, pos token.Pos) {
		for to := range at {
			if to.Param == 0 && to.Global == nil {
				continue
			}
			where := "a package variable"
			if to.Param > 0 {
				where = c.param(to.Param)
			}
			if kind, ok := c.reference(value.Type()); ok {
				for from := range c.unit.Points(value) {
					if from.Param == 0 || from.Param == to.Param || c.isReceiver(value, from) {
						continue
					}
					c.Report("GP702", pos, c.fix(value, pos, kind),
						"%s keeps a %s that belongs to %s in %s; %s", f.Name(), kind, c.param(from.Param), where, advice(kind))
				}
			}
			for h := range c.unit.Holds(c.unit.Points(value)) {
				if h.Param == 0 || h.Param == to.Param || h.Whole || h.Inner {
					continue
				}
				if kind, ok := c.heldKind(h); ok {
					c.Report("GP702", pos, nil,
						"%s keeps a %s that belongs to %s in %s; %s", f.Name(), kind, c.param(h.Param), where, advice(kind))
				}
			}
		}
	})
	flowCalls(c)
}

// flowCalls checks the arguments of unexported functions that keep them.
func flowCalls(c *checker) {
	for _, g := range c.unit.Funcs {
		flow.EachCall(g, func(call *ssa.CallCommon, i ssa.Instruction) {
			callee := call.StaticCallee()
			if callee == nil {
				return
			}
			pkg, o := c.PackageOf(callee), core.Object(callee)
			if pkg == nil || !pkg.First || o == nil || exported(o) {
				return
			}
			args := flow.Args(call)
			for _, st := range c.unit.StoresOf(callee) {
				from, to := args[st[0]-1], args[st[1]-1]
				kind, ok := c.reference(from.Type())
				if !ok {
					continue
				}
				for a := range c.unit.Points(from) {
					for b := range c.unit.Points(to) {
						if a.Param > 0 && (b.Param > 0 || b.Global != nil) && a.Param != b.Param && !c.isReceiver(from, a) {
							c.Report("GP702", i.Pos(), nil, "%s keeps a %s that belongs to %s through %s; %s",
								c.unit.Top.Name(), kind, c.param(a.Param), callee.Name(), advice(kind))
						}
					}
				}
			}
		})
	}
}

// resultPos returns the place of a result in its return statement.
func (c *checker) resultPos(r *ssa.Return, n int) token.Pos {
	var pos token.Pos = r.Pos()
	c.inspect(r.Pos(), func(node ast.Node) {
		if s, ok := node.(*ast.ReturnStmt); ok && s.Pos() == r.Pos() && n < len(s.Results) {
			pos = s.Results[n].Pos()
		}
	})
	if !pos.IsValid() {
		return c.unit.Top.Pos()
	}
	return pos
}

func (c *checker) inspect(at token.Pos, f func(ast.Node)) {
	for _, file := range c.pkg.Syntax {
		if file.FileStart <= at && at < file.FileEnd {
			ast.Inspect(file, func(n ast.Node) bool {
				if n == nil || n.End() < at || n.Pos() > at {
					return false
				}
				f(n)
				return true
			})
		}
	}
}

// expression returns the expression at a place when it stands alone there: a
// result, the right side of an assignment or a field of a literal.
func (c *checker) expression(v ssa.Value, at token.Pos) ast.Expr {
	var found ast.Expr
	same := func(e ast.Expr) bool {
		t := c.pkg.TypesInfo.TypeOf(e)
		return t != nil && types.Identical(t, v.Type())
	}
	c.inspect(at, func(n ast.Node) {
		switch n := n.(type) {
		case *ast.ReturnStmt:
			for _, r := range n.Results {
				if r.Pos() == at && same(r) {
					found = r
				}
			}
		case *ast.AssignStmt:
			if len(n.Rhs) == 1 && (n.Pos() == at || n.TokPos == at || n.Lhs[0].Pos() == at || selectorAt(n.Lhs[0], at)) && same(n.Rhs[0]) {
				found = n.Rhs[0]
			}
		case *ast.KeyValueExpr:
			if (n.Colon == at || n.Pos() == at || n.Value.Pos() == at) && same(n.Value) {
				found = n.Value
			}
		}
	})
	return found
}

func selectorAt(e ast.Expr, at token.Pos) bool {
	s, ok := e.(*ast.SelectorExpr)
	return ok && s.Sel.Pos() == at
}
