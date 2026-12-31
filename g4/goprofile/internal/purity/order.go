package purity

import (
	"go/ast"
	"go/token"
	"go/types"
	"slices"
	"strings"

	"golang.org/x/tools/go/ssa"
)

// mapOrder looks for a result that depends on the order in which a map is
// walked. A loop over a map is free of that when each round only fills a map,
// adds up whole numbers, keeps the largest or smallest, or appends to a slice
// that is sorted later in the function.
func (w *walker) mapOrder(f *ssa.Function) {
	if w.out.impure != nil || f.Syntax() == nil || f.Parent() != nil {
		return
	}
	pkg := w.facts.program.PackageOf(f)
	o := order{info: pkg.TypesInfo, body: f.Syntax()}
	ast.Inspect(o.body, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.RangeStmt:
			if o.isMapWalk(n.X) {
				if pos, why := o.depends(n); why != "" {
					w.impure(pos, "%s in the order of a map", why)
				}
			}
		case *ast.CallExpr:
			if name := o.callee(n); unordered[name] && !o.absorbed(n) {
				w.impure(n.Pos(), "it uses %s in the order of a map", name)
			}
		}
		return true
	})
}

// unordered are the functions that walk a map.
var unordered = map[string]bool{"maps.Keys": true, "maps.Values": true, "maps.All": true}

// absorbing are the functions whose result does not depend on the order of
// what they are given.
var absorbing = map[string]bool{
	"slices.Sorted": true, "slices.SortedFunc": true, "maps.Collect": true, "maps.Insert": true,
}

type order struct {
	info *types.Info
	body ast.Node
}

func (o *order) callee(c *ast.CallExpr) string {
	fun := ast.Unparen(c.Fun)
	if x, ok := fun.(*ast.IndexExpr); ok {
		fun = x.X
	}
	var id *ast.Ident
	switch f := fun.(type) {
	case *ast.SelectorExpr:
		id = f.Sel
	case *ast.Ident:
		id = f
	default:
		return ""
	}
	if f, ok := o.info.Uses[id].(*types.Func); ok {
		return f.FullName()
	}
	return ""
}

func (o *order) isMapWalk(x ast.Expr) bool {
	if _, ok := o.info.TypeOf(x).Underlying().(*types.Map); ok {
		return true
	}
	c, ok := ast.Unparen(x).(*ast.CallExpr)
	return ok && unordered[o.callee(c)]
}

// absorbed reports whether a walk of a map goes straight to something that
// does not depend on its order: a sort, another map, a loop, which is looked at
// on its own, or a slice that is sorted later.
func (o *order) absorbed(walk *ast.CallExpr) bool {
	done := false
	ast.Inspect(o.body, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.RangeStmt:
			done = done || ast.Unparen(n.X) == walk
		case *ast.CallExpr:
			if absorbing[o.callee(n)] && slices.Contains(n.Args, ast.Expr(walk)) {
				done = true
			}
		case *ast.AssignStmt:
			if len(n.Lhs) == 1 && len(n.Rhs) == 1 {
				if n.Rhs[0] != walk && o.gathers(n.Rhs[0], walk) {
					done = done || o.sortedLater(o.object(n.Lhs[0]), n.End())
				}
			}
		}
		return !done
	})
	return done
}

// gathers reports whether e puts all that a walk gives into one slice.
func (o *order) gathers(e, walk ast.Expr) bool {
	if e == walk {
		return true
	}
	c, ok := ast.Unparen(e).(*ast.CallExpr)
	return ok && (o.callee(c) == "slices.Collect" || o.callee(c) == "slices.AppendSeq") &&
		slices.ContainsFunc(c.Args, func(a ast.Expr) bool { return o.gathers(a, walk) })
}

func (o *order) object(e ast.Expr) types.Object {
	id, ok := ast.Unparen(e).(*ast.Ident)
	if !ok {
		return nil
	}
	return o.info.ObjectOf(id)
}

func (o *order) sortedLater(v types.Object, after token.Pos) bool {
	if v == nil {
		return false
	}
	found := false
	ast.Inspect(o.body, func(n ast.Node) bool {
		if c, ok := n.(*ast.CallExpr); ok && c.Pos() > after && len(c.Args) > 0 {
			name := o.callee(c)
			if (strings.HasPrefix(name, "slices.Sort") || strings.HasPrefix(name, "sort.")) && mentions(o.info, c.Args[0], v) {
				found = true
			}
		}
		return !found
	})
	return found
}

func mentions(info *types.Info, e ast.Node, v types.Object) bool {
	found := false
	ast.Inspect(e, func(n ast.Node) bool {
		if id, ok := n.(*ast.Ident); ok && info.ObjectOf(id) == v {
			found = true
		}
		return !found
	})
	return found
}

// depends returns the first statement in the body of a loop over a map whose
// effect depends on the order of the rounds, and what it does.
func (o *order) depends(loop *ast.RangeStmt) (pos token.Pos, why string) {
	inside := func(v types.Object) bool {
		return v != nil && v.Pos() >= loop.Pos() && v.Pos() <= loop.End()
	}
	blame := func(n ast.Node, what string) {
		if why == "" {
			pos, why = n.Pos(), what
		}
	}
	var loops int
	var stack []ast.Node
	ast.Inspect(loop.Body, func(n ast.Node) bool {
		if n == nil {
			switch stack[len(stack)-1].(type) {
			case *ast.ForStmt, *ast.RangeStmt, *ast.SwitchStmt, *ast.TypeSwitchStmt, *ast.SelectStmt:
				loops--
			}
			stack = stack[:len(stack)-1]
			return true
		}
		stack = append(stack, n)
		switch n := n.(type) {
		case *ast.ForStmt, *ast.RangeStmt, *ast.SwitchStmt, *ast.TypeSwitchStmt, *ast.SelectStmt:
			loops++
		case *ast.ReturnStmt:
			for _, r := range n.Results {
				if tv := o.info.Types[r]; tv.Value == nil && !tv.IsNil() {
					blame(n, "it returns the first match")
				}
			}
		case *ast.BranchStmt:
			if n.Tok == token.BREAK && loops == 0 || n.Tok == token.GOTO {
				blame(n, "it stops")
			}
		case *ast.AssignStmt:
			for i, l := range n.Lhs {
				o.assignment(loop, n, i, l, inside, blame)
			}
		case *ast.CallExpr:
			o.effectCall(n, inside, blame)
		}
		return true
	})
	return pos, why
}

// base returns the variable that an expression selects from, and whether a map
// is indexed on the way.
func (o *order) base(e ast.Expr) (types.Object, bool) {
	keyed := false
	for {
		switch x := ast.Unparen(e).(type) {
		case *ast.Ident:
			return o.info.ObjectOf(x), keyed
		case *ast.SelectorExpr:
			e = x.X
		case *ast.StarExpr:
			e = x.X
		case *ast.IndexExpr:
			if _, ok := o.info.TypeOf(x.X).Underlying().(*types.Map); ok {
				keyed = true
			}
			e = x.X
		default:
			return nil, keyed
		}
	}
}

func (o *order) assignment(loop *ast.RangeStmt, n *ast.AssignStmt, i int, l ast.Expr,
	inside func(types.Object) bool, blame func(ast.Node, string)) {
	if id, ok := l.(*ast.Ident); ok && id.Name == "_" {
		return
	}
	v, keyed := o.base(l)
	if n.Tok == token.DEFINE || inside(v) {
		return
	}
	switch n.Tok {
	case token.ADD_ASSIGN, token.SUB_ASSIGN, token.MUL_ASSIGN, token.OR_ASSIGN, token.AND_ASSIGN, token.XOR_ASSIGN, token.AND_NOT_ASSIGN:
		b, ok := o.info.TypeOf(l).Underlying().(*types.Basic)
		if ok && b.Info()&types.IsInteger != 0 {
			return
		}
		if keyed && o.byLoopKey(loop, l) {
			return
		}
		blame(n, "it adds up texts or fractions")
		return
	case token.ASSIGN:
	default:
		blame(n, "it computes")
		return
	}
	if keyed && o.byLoopKey(loop, l) {
		return
	}
	if len(n.Rhs) != len(n.Lhs) {
		blame(n, "it keeps the last value")
		return
	}
	r := ast.Unparen(n.Rhs[i])
	if tv := o.info.Types[r]; tv.Value != nil || tv.IsNil() {
		return // the same whichever round does it
	}
	if c, ok := r.(*ast.CallExpr); ok {
		if id, ok := ast.Unparen(c.Fun).(*ast.Ident); ok {
			if b, ok := o.info.Uses[id].(*types.Builtin); ok {
				switch b.Name() {
				case "max", "min":
					return
				case "append":
					if id, ok := l.(*ast.Ident); ok && o.sortedLater(o.info.ObjectOf(id), loop.End()) {
						return
					}
					if sel, ok := l.(*ast.SelectorExpr); ok && o.sortedLater(o.info.ObjectOf(sel.Sel), loop.End()) {
						return
					}
					blame(n, "it appends")
					return
				}
			}
		}
	}
	if !mentions(o.info, r, o.rangeVar(loop.Key)) && !mentions(o.info, r, o.rangeVar(loop.Value)) && !o.usesInside(r, inside) {
		return
	}
	blame(n, "it keeps the last value")
}

// byLoopKey reports whether the index of a map that is assigned to is the key
// of the loop, so that each round has an entry of its own. With another key,
// two rounds may write the same entry.
func (o *order) byLoopKey(loop *ast.RangeStmt, l ast.Expr) bool {
	key := o.rangeVar(loop.Key)
	found := false
	ast.Inspect(l, func(n ast.Node) bool {
		if x, ok := n.(*ast.IndexExpr); ok && key != nil && mentions(o.info, x.Index, key) {
			found = true
		}
		return !found
	})
	return found
}

func (o *order) usesInside(e ast.Expr, inside func(types.Object) bool) bool {
	found := false
	ast.Inspect(e, func(n ast.Node) bool {
		if id, ok := n.(*ast.Ident); ok && inside(o.info.ObjectOf(id)) {
			found = true
		}
		return !found
	})
	return found
}

func (o *order) rangeVar(e ast.Expr) types.Object {
	if e == nil {
		return nil
	}
	return o.object(e)
}

// effectCall blames a call that writes to something outside the loop, such as
// a builder.
func (o *order) effectCall(c *ast.CallExpr, inside func(types.Object) bool, blame func(ast.Node, string)) {
	name := o.callee(c)
	sel, ok := ast.Unparen(c.Fun).(*ast.SelectorExpr)
	if ok && o.info.Selections[sel] != nil {
		f, isFunc := o.info.Uses[sel.Sel].(*types.Func)
		if !isFunc || f.Signature().Recv() == nil {
			return
		}
		_, pointer := f.Signature().Recv().Type().Underlying().(*types.Pointer)
		v, _ := o.base(sel.X)
		if pointer && !inside(v) && !slices.Contains(readers, name) {
			if f.Pkg() != nil && slices.Contains(pureLibrary, f.Pkg().Path()) {
				blame(c, "it writes")
			}
		}
		return
	}
	if slices.Contains(writers, name) && len(c.Args) > 0 {
		arg := ast.Unparen(c.Args[0])
		if u, ok := arg.(*ast.UnaryExpr); ok {
			arg = u.X
		}
		if v, _ := o.base(arg); !inside(v) && !strings.HasPrefix(name, "maps.") {
			blame(c, "it writes")
		}
	}
}
