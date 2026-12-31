// Package sumtype is tool 5. It has three rules: every sealed interface is
// declared as a sum with //sumtype:decl, so that gochecksumtype checks its
// switches; no value of a sum type is nil; and only an enum's parse function
// converts to the enum.
package sumtype

import (
	"go/ast"
	"go/constant"
	"go/token"
	"go/types"
	"slices"
	"strings"

	"golang.org/x/tools/go/ssa"

	"goprofile/internal/core"
)

const declaration = "//sumtype:decl"

type checker struct {
	*core.Program
	sums  map[*types.TypeName]bool
	enums map[*types.TypeName][]*types.Const
}

// Check applies the rules to the packages of the module.
func Check(p *core.Program) error {
	c := checker{Program: p, sums: map[*types.TypeName]bool{}, enums: map[*types.TypeName][]*types.Const{}}
	for _, pkg := range p.FirstParty() {
		c.declarations(pkg)
		c.findEnums(pkg)
	}
	for _, pkg := range p.FirstParty() {
		c.enumConversions(pkg)
		c.nilSyntax(pkg)
	}
	for _, f := range p.Funcs {
		if pkg := p.PackageOf(f); pkg.First {
			c.nilFlow(f)
		}
	}
	return nil
}

// Enums returns the enums of the module with their constants.
func Enums(p *core.Program) map[*types.TypeName][]*types.Const {
	c := checker{Program: p, sums: map[*types.TypeName]bool{}, enums: map[*types.TypeName][]*types.Const{}}
	for _, pkg := range p.FirstParty() {
		c.findEnums(pkg)
	}
	return c.enums
}

// declarations checks that sealed interfaces are declared as sums, and
// remembers the sums.
func (c *checker) declarations(pkg *core.Package) {
	for _, file := range pkg.Syntax {
		ast.Inspect(file, func(n ast.Node) bool {
			decl, ok := n.(*ast.GenDecl)
			if !ok || decl.Tok != token.TYPE {
				return true
			}
			for _, s := range decl.Specs {
				spec := s.(*ast.TypeSpec)
				obj, ok := pkg.TypesInfo.Defs[spec.Name].(*types.TypeName)
				if !ok || spec.Assign.IsValid() {
					continue
				}
				declared := hasLine(spec.Doc, declaration) || hasLine(spec.Comment, declaration) ||
					len(decl.Specs) == 1 && hasLine(decl.Doc, declaration)
				if _, sealed := core.Sealed(obj.Type()); !sealed {
					continue
				}
				c.sums[obj] = true
				if !declared {
					at := spec.Pos()
					if !decl.Lparen.IsValid() {
						at = decl.Pos()
					}
					c.Report("GP501", spec.Pos(), []core.Edit{c.Edit(at, at, declaration+"\n")},
						"sealed interface %s is not declared as a sum; add %s so that its switches are checked", obj.Name(), declaration)
				}
			}
			return true
		})
	}
}

func hasLine(doc *ast.CommentGroup, text string) bool {
	return doc != nil && slices.ContainsFunc(doc.List, func(c *ast.Comment) bool { return strings.HasPrefix(c.Text, text) })
}

// isSum reports whether t is a sum that may not be nil. A sum of errors may:
// as with every error in Go, nil says that nothing went wrong.
func (c *checker) isSum(t types.Type) bool {
	named, ok := types.Unalias(t).(*types.Named)
	return ok && !core.ImplementsError(t) && c.sums[named.Origin().Obj()]
}

// holdsSum returns the field through which the zero value of a struct holds a
// nil sum.
func (c *checker) holdsSum(t types.Type) (string, bool) {
	s, ok := t.Underlying().(*types.Struct)
	if !ok {
		if a, ok := t.Underlying().(*types.Array); ok {
			return c.zeroSum(a.Elem())
		}
		return "", false
	}
	for f := range s.Fields() {
		if c.isSum(f.Type()) {
			return f.Name(), true
		}
		if inner, ok := c.holdsSum(f.Type()); ok {
			return strings.TrimSuffix(f.Name()+"."+inner, "."), true
		}
	}
	return "", false
}

// zeroSum reports whether the zero value of t is or holds a nil sum.
func (c *checker) zeroSum(t types.Type) (string, bool) {
	if c.isSum(t) {
		return "", true
	}
	return c.holdsSum(t)
}

// nilFlow reports the places where a nil of a sum type goes somewhere: it is
// returned, passed, stored or joined with other values. Comparing with nil is
// free, and so is the value beside a failure.
func (c *checker) nilFlow(f *ssa.Function) {
	report := func(pos token.Pos, t types.Type, where string) {
		if !pos.IsValid() {
			pos = f.Pos()
		}
		c.Report("GP502", pos, nil, "nil is not a %s, and %s here; use one of its variants, or return an error or false beside it",
			name(t), where)
	}
	isNil := func(v ssa.Value) bool {
		switch v := v.(type) {
		case *ssa.Const:
			return v.Value == nil && c.isSum(v.Type())
		case *ssa.MakeInterface:
			k, ok := v.X.(*ssa.Const)
			_, pointer := v.X.Type().Underlying().(*types.Pointer)
			return ok && pointer && k.Value == nil && c.isSum(v.Type())
		}
		return false
	}
	for _, b := range f.Blocks {
		for _, i := range b.Instrs {
			switch i := i.(type) {
			case *ssa.Return:
				for _, r := range i.Results {
					if isNil(r) && !failed(i) {
						report(i.Pos(), r.Type(), "it is returned as one")
					}
				}
			case *ssa.Phi:
				for n, e := range i.Edges {
					if isNil(e) && !onlyFails(i, make(map[ssa.Value]bool)) {
						report(phiPos(i, n), i.Type(), "a variable may still hold it when it is used")
					}
				}
			case *ssa.Store:
				if isNil(i.Val) && i.Pos().IsValid() {
					if _, zero := i.Addr.(*ssa.Alloc); !zero || f.Syntax() == nil || !resultSlot(f, i.Addr) {
						report(i.Pos(), i.Val.Type(), "it is stored as one")
					}
				}
			case *ssa.MapUpdate:
				if isNil(i.Value) {
					report(i.Pos(), i.Value.Type(), "it is stored as one")
				}
			case *ssa.Send:
				if isNil(i.X) {
					report(i.Pos(), i.X.Type(), "it is sent as one")
				}
			case ssa.CallInstruction:
				for _, a := range i.Common().Args {
					if isNil(a) {
						report(i.Pos(), a.Type(), "it is passed as one")
					}
				}
			case *ssa.Lookup:
				if t := i.X.Type().Underlying(); ignoresOk(i, i.CommaOk) {
					if m, ok := t.(*types.Map); ok && c.isSum(m.Elem()) {
						report(i.Pos(), m.Elem(), "a key that is not in the map gives it; look at ok")
					}
				}
			case *ssa.TypeAssert:
				if i.CommaOk && ignoresOk(i, true) && c.isSum(i.AssertedType) {
					report(i.Pos(), i.AssertedType, "a value of another type gives it; look at ok")
				}
			case *ssa.Alloc:
				t := i.Type().(*types.Pointer).Elem()
				if at, ok := c.holdsSum(t); ok && neverFilled(i, t, at) {
					c.Report("GP502", i.Pos(), nil, "field %s of %s is still nil when it is used, and nil is not one of its variants", at, i.Comment)
				}
			}
		}
	}
}

// ignoresOk reports whether nobody looks at the second result of v.
func ignoresOk(v ssa.Value, has bool) bool {
	if !has {
		return true
	}
	for _, r := range *v.Referrers() {
		if e, ok := r.(*ssa.Extract); ok && e.Index == 1 && len(*e.Referrers()) > 0 {
			return false
		}
	}
	return true
}

// neverFilled reports whether a declared struct variable is read while nothing
// in the function can have set the field at the path that holds a sum.
func neverFilled(a *ssa.Alloc, t types.Type, path string) bool {
	switch a.Comment {
	case "", "complit", "new", "varargs", "slicelit", "arraylit":
		return false // nilSyntax looks at these
	}
	s, ok := t.Underlying().(*types.Struct)
	if !ok {
		return false
	}
	first, _, _ := strings.Cut(path, ".")
	read := false
	for _, r := range *a.Referrers() {
		switch r := r.(type) {
		case *ssa.FieldAddr:
			if s.Field(r.Field).Name() == first {
				return false
			}
		case *ssa.UnOp:
			read = read || !onlyFails(r, make(map[ssa.Value]bool))
		case *ssa.DebugRef:
		default:
			return false // it is stored to, or its address goes elsewhere
		}
	}
	return read
}

func name(t types.Type) string {
	return types.TypeString(t, func(p *types.Package) string { return p.Name() })
}

// resultSlot reports whether an address is that of a named result.
func resultSlot(f *ssa.Function, addr ssa.Value) bool {
	a, ok := addr.(*ssa.Alloc)
	if !ok {
		return false
	}
	for r := range f.Signature.Results().Variables() {
		if r.Name() == a.Comment {
			return true
		}
	}
	return false
}

func phiPos(p *ssa.Phi, edge int) token.Pos {
	if p.Pos().IsValid() {
		return p.Pos()
	}
	from := p.Block().Preds[edge]
	for n := len(from.Instrs) - 1; n >= 0; n-- {
		if from.Instrs[n].Pos().IsValid() {
			return from.Instrs[n].Pos()
		}
	}
	for _, r := range *p.Referrers() {
		if r.Pos().IsValid() {
			return r.Pos()
		}
	}
	return token.NoPos
}

// failed reports whether a return also gives an error that may be set, or
// false. Its other results then mean nothing.
func failed(r *ssa.Return) bool {
	if len(r.Results) < 2 {
		return false
	}
	switch last := r.Results[len(r.Results)-1].(type) {
	case *ssa.Const:
		return last.Value != nil && last.Value.Kind() == constant.Bool && !constant.BoolVal(last.Value)
	default:
		if core.ImplementsError(last.Type()) {
			return true
		}
		b, ok := last.Type().Underlying().(*types.Basic)
		return ok && b.Kind() == types.Bool
	}
}

// onlyFails reports whether every use of a joined value is a comparison or a
// return beside a failure.
func onlyFails(v ssa.Value, seen map[ssa.Value]bool) bool {
	if seen[v] {
		return true
	}
	seen[v] = true
	for _, r := range *v.Referrers() {
		switch r := r.(type) {
		case *ssa.Return:
			if !failed(r) {
				return false
			}
		case *ssa.BinOp, *ssa.DebugRef:
		case *ssa.Phi:
			if !onlyFails(r, seen) {
				return false
			}
		default:
			return false
		}
	}
	return true
}

// nilSyntax reports the literals and calls whose result holds a nil sum that
// nobody wrote down.
func (c *checker) nilSyntax(pkg *core.Package) {
	info := pkg.TypesInfo
	for _, file := range pkg.Syntax {
		var stack []ast.Node
		ast.Inspect(file, func(n ast.Node) bool {
			if n == nil {
				stack = stack[:len(stack)-1]
				return true
			}
			stack = append(stack, n)
			switch n := n.(type) {
			case *ast.CompositeLit:
				c.literal(info, n, stack)
			case *ast.CallExpr:
				id, ok := ast.Unparen(n.Fun).(*ast.Ident)
				if !ok {
					return true
				}
				if _, ok := info.Uses[id].(*types.Builtin); !ok {
					return true
				}
				switch {
				case id.Name == "make" && len(n.Args) > 1:
					s, ok := info.TypeOf(n.Args[0]).Underlying().(*types.Slice)
					length := info.Types[n.Args[1]].Value
					if ok && c.isSum(s.Elem()) && (length == nil || constant.Sign(length) != 0) {
						c.Report("GP502", n.Pos(), nil, "make fills the slice with nil, which is not a %s; make it with length 0 and append", name(s.Elem()))
					}
				case id.Name == "new" && len(n.Args) == 1 && info.Types[n.Args[0]].IsType():
					if at, ok := c.zeroSum(info.TypeOf(n.Args[0])); ok {
						c.Report("GP502", n.Pos(), nil, "new leaves %s nil, which is not one of its variants", describe(at))
					}
				}
			}
			return true
		})
	}
}

func describe(field string) string {
	if field == "" {
		return "the value"
	}
	return "field " + field
}

func (c *checker) literal(info *types.Info, n *ast.CompositeLit, stack []ast.Node) {
	t := info.TypeOf(n)
	s, ok := t.Underlying().(*types.Struct)
	if !ok {
		return
	}
	if len(n.Elts) > 0 {
		if _, keyed := n.Elts[0].(*ast.KeyValueExpr); !keyed {
			return // all fields are given
		}
	}
	if len(n.Elts) == 0 && besideFailure(info, stack) {
		return
	}
	given := make(map[string]bool)
	for _, e := range n.Elts {
		if id, ok := e.(*ast.KeyValueExpr).Key.(*ast.Ident); ok {
			given[id.Name] = true
		}
	}
	for f := range s.Fields() {
		if given[f.Name()] {
			continue
		}
		if at, ok := c.zeroSum(f.Type()); ok {
			c.Report("GP502", n.Pos(), nil, "this %s leaves field %s nil, which is not one of its variants",
				name(t), strings.TrimSuffix(f.Name()+"."+at, "."))
		}
	}
}

// besideFailure reports whether the innermost node is a result of a return
// statement whose last result is an error or a boolean other than nil or true.
func besideFailure(info *types.Info, stack []ast.Node) bool {
	if len(stack) < 2 {
		return false
	}
	r, ok := stack[len(stack)-2].(*ast.ReturnStmt)
	if !ok || len(r.Results) < 2 {
		return false
	}
	last := info.Types[r.Results[len(r.Results)-1]]
	if last.IsNil() {
		return false
	}
	if last.Value != nil {
		return last.Value.Kind() == constant.Bool && !constant.BoolVal(last.Value)
	}
	b, ok := last.Type.Underlying().(*types.Basic)
	return core.ImplementsError(last.Type) || ok && b.Info()&types.IsBoolean != 0
}

// findEnums finds the types whose constants are meant to be all their values:
// texts, characters, or numbers that follow each other. A comment
// //profile:enum or //profile:notenum on the type decides otherwise.
func (c *checker) findEnums(pkg *core.Package) {
	members := make(map[*types.TypeName][]*types.Const)
	scope := pkg.Types.Scope()
	for _, n := range scope.Names() {
		k, ok := scope.Lookup(n).(*types.Const)
		if !ok {
			continue
		}
		if named, ok := types.Unalias(k.Type()).(*types.Named); ok && named.Obj().Pkg() == pkg.Types {
			members[named.Obj()] = append(members[named.Obj()], k)
		}
	}
	for _, file := range pkg.Syntax {
		for _, d := range file.Decls {
			decl, ok := d.(*ast.GenDecl)
			if !ok || decl.Tok != token.TYPE {
				continue
			}
			for _, s := range decl.Specs {
				spec := s.(*ast.TypeSpec)
				obj, ok := pkg.TypesInfo.Defs[spec.Name].(*types.TypeName)
				if !ok {
					continue
				}
				doc := spec.Doc
				if doc == nil && len(decl.Specs) == 1 {
					doc = decl.Doc
				}
				if len(core.Directives(doc, "notenum")) > 0 {
					continue
				}
				if len(members[obj]) > 0 && (len(core.Directives(doc, "enum")) > 0 || looksClosed(pkg, members[obj])) {
					c.enums[obj] = members[obj]
				}
			}
		}
	}
}

func looksClosed(pkg *core.Package, members []*types.Const) bool {
	if len(members) < 2 {
		return false
	}
	var numbers []int64
	for _, m := range members {
		switch m.Val().Kind() {
		case constant.String:
			return true
		case constant.Int:
			n, ok := constant.Int64Val(m.Val())
			if !ok {
				return false
			}
			numbers = append(numbers, n)
		default:
			return false
		}
	}
	slices.Sort(numbers)
	numbers = slices.Compact(numbers)
	if len(numbers) > 1 && numbers[len(numbers)-1]-numbers[0] == int64(len(numbers)-1) {
		return true
	}
	return writtenAsCharacters(pkg, members)
}

func writtenAsCharacters(pkg *core.Package, members []*types.Const) bool {
	characters := 0
	for id, obj := range pkg.TypesInfo.Defs {
		k, ok := obj.(*types.Const)
		if !ok || !slices.Contains(members, k) || id.Obj == nil {
			continue
		}
		spec, ok := id.Obj.Decl.(*ast.ValueSpec)
		if !ok {
			continue
		}
		if n := slices.Index(spec.Names, id); n < len(spec.Values) {
			if lit, ok := spec.Values[n].(*ast.BasicLit); ok && lit.Kind == token.CHAR {
				characters++
			}
		}
	}
	return characters == len(members)
}

func (c *checker) enum(t types.Type) (*types.TypeName, bool) {
	named, ok := types.Unalias(t).(*types.Named)
	if !ok {
		return nil, false
	}
	_, ok = c.enums[named.Obj()]
	return named.Obj(), ok
}

func (c *checker) enumConversions(pkg *core.Package) {
	info := pkg.TypesInfo
	for _, file := range pkg.Syntax {
		for _, d := range file.Decls {
			var fn *ast.FuncDecl
			switch d := d.(type) {
			case *ast.FuncDecl:
				fn = d
			case *ast.GenDecl:
				if d.Tok == token.CONST {
					continue // this is where members are made
				}
			}
			ast.Inspect(d, func(n ast.Node) bool {
				switch n := n.(type) {
				case *ast.CallExpr:
					if !info.Types[n.Fun].IsType() || len(n.Args) != 1 {
						return true
					}
					enum, ok := c.enum(info.TypeOf(n))
					if !ok || types.Identical(info.TypeOf(n.Args[0]), info.TypeOf(n)) || parses(pkg, fn, enum) {
						return true
					}
					c.Report("GP503", n.Pos(), nil, "conversion to the enum %s outside its parse function; a value that is none of its constants would get through", enum.Name())
					return false
				case *ast.BasicLit:
					c.constant(info, n)
				case *ast.UnaryExpr:
					if info.Types[n].Value != nil {
						c.constant(info, n)
						return false
					}
				}
				return true
			})
		}
	}
}

// constant reports a bare number or text used as an enum.
func (c *checker) constant(info *types.Info, e ast.Expr) {
	tv := info.Types[e]
	enum, ok := c.enum(tv.Type)
	if !ok || tv.Value == nil {
		return
	}
	for _, m := range c.enums[enum] {
		if constant.Compare(m.Val(), token.EQL, tv.Value) {
			return
		}
	}
	c.Report("GP504", e.Pos(), nil, "%s is none of the constants of the enum %s", tv.Value, enum.Name())
}

// parses reports whether fn is a parse function of an enum: one in its package
// that is named parse or Parse and returns the enum with an error or a
// boolean, a method that decodes into it, or one with //profile:parse.
func parses(pkg *core.Package, fn *ast.FuncDecl, enum *types.TypeName) bool {
	if fn == nil || enum.Pkg() != pkg.Types {
		return false
	}
	obj, ok := pkg.TypesInfo.Defs[fn.Name].(*types.Func)
	if !ok {
		return false
	}
	results := obj.Signature().Results()
	if results.Len() == 0 {
		return false
	}
	last := results.At(results.Len() - 1).Type()
	b, isBasic := last.Underlying().(*types.Basic)
	reports := core.IsError(last) || isBasic && b.Kind() == types.Bool
	if r := obj.Signature().Recv(); r != nil {
		p, ok := r.Type().(*types.Pointer)
		return ok && types.Identical(p.Elem(), enum.Type()) && core.IsError(last) &&
			(strings.HasPrefix(fn.Name.Name, "Unmarshal") || fn.Name.Name == "Scan" || fn.Name.Name == "Set")
	}
	marked := len(core.Directives(fn.Doc, "parse")) > 0
	named := strings.HasPrefix(strings.ToLower(fn.Name.Name), "parse")
	return reports && results.Len() >= 2 && types.Identical(results.At(0).Type(), enum.Type()) && (marked || named)
}
