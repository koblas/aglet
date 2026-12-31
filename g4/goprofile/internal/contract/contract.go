// Package contract is tool 8. It reads the comments requires, ensures and
// errors of a function:
//
//	//profile:requires o.Total > 0
//	//profile:ensures  err != nil || r.OrderID == o.ID
//	//profile:errors   ErrDuplicate, *StoreError
//
// It checks that they make sense, compares the declared errors with those that
// the function can return, and writes the code that tests them: a check inside
// the function, a property test and a fuzz target.
package contract

import (
	"go/ast"
	"go/parser"
	"go/types"
	"slices"
	"strings"

	"goprofile/internal/core"
	"goprofile/internal/flow"
	"goprofile/internal/purity"
)

// Clause is a requires or ensures.
type Clause struct {
	core.Directive
	Expr ast.Expr
}

// Contract is what the comments of a function say.
type Contract struct {
	Pkg      *core.Package
	Decl     *ast.FuncDecl
	Func     *types.Func
	Requires []Clause
	Ensures  []Clause
	// Errors is the declared set, or nil when there is none. Declared tells
	// an empty set from no set.
	Errors   []types.Object // variables, and type names
	Pointers []bool         // whether the type was written with a star
	Declared bool
	Passed   bool           // a parameter is among them
	At       core.Directive // the first errors comment
}

// Read reads the contracts of the module, and reports those that are wrong.
func Read(p *core.Program, a *flow.Analysis) []*Contract {
	facts := purity.Infer(p, a)
	var out []*Contract
	for _, pkg := range p.FirstParty() {
		pkg.FuncDecls(func(d *ast.FuncDecl, f *types.Func) {
			c := &Contract{Pkg: pkg, Decl: d, Func: f}
			r := reader{Program: p, facts: facts, c: c}
			c.Requires = r.clauses("requires")
			c.Ensures = r.clauses("ensures")
			r.errors(d.Doc)
			if len(c.Requires)+len(c.Ensures) > 0 || c.Declared {
				out = append(out, c)
			}
		})
	}
	return out
}

type reader struct {
	*core.Program
	facts *purity.Facts
	c     *Contract
}

func (r reader) clauses(name string) []Clause {
	var out []Clause
	for _, d := range core.Directives(r.c.Decl.Doc, name) {
		if r.c.Decl.Body == nil {
			r.Report("GP801", d.Pos, nil, "a function without a body cannot have a contract")
			return nil
		}
		e, err := parser.ParseExpr(d.Text)
		if err != nil {
			r.Report("GP801", d.Pos, nil, "%s is not an expression: %v", name, err)
			continue
		}
		info := &types.Info{Types: map[ast.Expr]types.TypeAndValue{}, Uses: map[*ast.Ident]types.Object{}, Selections: map[*ast.SelectorExpr]*types.Selection{}}
		if err := types.CheckExpr(r.Fset, r.c.Pkg.Types, r.c.Decl.Body.Lbrace+1, e, info); err != nil {
			text := err.Error()
			if te, ok := err.(types.Error); ok {
				text = te.Msg
			}
			r.Report("GP801", d.Pos, nil, "%s does not compile: %s", name, text)
			continue
		}
		if b, ok := info.TypeOf(e).Underlying().(*types.Basic); !ok || b.Info()&types.IsBoolean == 0 {
			r.Report("GP801", d.Pos, nil, "%s must be true or false, and this is a %s", name, info.TypeOf(e))
			continue
		}
		if !r.sound(name, d, e, info) {
			continue
		}
		out = append(out, Clause{Directive: d, Expr: e})
	}
	return out
}

// sound checks that an expression only looks: it calls pure functions, and a
// requires does not mention results, which do not exist yet.
func (r reader) sound(name string, d core.Directive, e ast.Expr, info *types.Info) bool {
	ok := true
	results := r.c.Func.Signature().Results()
	ast.Inspect(e, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.FuncLit:
			r.Report("GP801", d.Pos, nil, "%s holds a function literal; write a named function", name)
			ok = false
			return false
		case *ast.Ident:
			o := info.Uses[n]
			if v, isVar := o.(*types.Var); isVar && name == "requires" {
				for x := range results.Variables() {
					if x == v {
						r.Report("GP801", d.Pos, nil, "requires mentions the result %s, which has no value yet", n.Name)
						ok = false
					}
				}
			}
			if f, isFunc := o.(*types.Func); isFunc {
				if types.IsInterface(receiver(f)) {
					return true
				}
				if why, impure := r.facts.Why(f); impure {
					r.Report("GP801", d.Pos, nil, "%s calls %s, which is not pure: %s", name, f.Name(), why)
					ok = false
				}
			}
		}
		return true
	})
	return ok
}

func receiver(f *types.Func) types.Type {
	if r := f.Signature().Recv(); r != nil {
		return r.Type()
	}
	return types.Typ[types.Int]
}

// errors reads the declared error set: names of error variables and types,
// with a star for a pointer, separated by commas. "none" is the empty set.
func (r reader) errors(doc *ast.CommentGroup) {
	for i, d := range core.Directives(doc, "errors") {
		if i == 0 {
			r.c.At, r.c.Declared = d, true
		}
		if d.Text == "none" {
			continue
		}
		for text := range strings.SplitSeq(d.Text, ",") {
			text = strings.TrimSpace(text)
			name, pointer := strings.CutPrefix(text, "*")
			// The name of a parameter stands for that error, or for those that
			// the function passed there returns.
			if i := slices.IndexFunc(parameters(r.c.Func), func(v *types.Var) bool { return v.Name() == text && givesErrors(v.Type()) }); i >= 0 {
				r.c.Errors = append(r.c.Errors, parameters(r.c.Func)[i])
				r.c.Pointers = append(r.c.Pointers, false)
				r.c.Passed = true
				continue
			}
			o := r.lookup(name)
			t, known := errorOf(o, pointer)
			if !known {
				r.Report("GP801", d.Pos, nil, "%q is not an error variable or type", text)
				continue
			}
			if tn, isType := o.(*types.TypeName); isType && !core.ImplementsError(t) {
				r.Report("GP801", d.Pos, nil, "%s is not an error; its pointer may be: *%s", text, tn.Name())
				continue
			}
			r.c.Errors = append(r.c.Errors, o)
			r.c.Pointers = append(r.c.Pointers, pointer)
		}
	}
	if !r.c.Declared {
		return
	}
	results := r.c.Func.Signature().Results()
	if results.Len() == 0 || !core.IsError(results.At(results.Len()-1).Type()) {
		r.Report("GP801", r.c.At.Pos, nil, "%s declares errors, but its last result is not an error", r.c.Func.Name())
		r.c.Declared = false
	}
}

func givesErrors(t types.Type) bool {
	if s, ok := t.Underlying().(*types.Signature); ok {
		return s.Results().Len() > 0 && core.IsError(s.Results().At(s.Results().Len()-1).Type())
	}
	return core.ImplementsError(t)
}

func errorOf(o types.Object, pointer bool) (types.Type, bool) {
	switch o := o.(type) {
	case *types.Var:
		return o.Type(), !pointer && core.ImplementsError(o.Type())
	case *types.TypeName:
		if pointer {
			return types.NewPointer(o.Type()), true
		}
		return o.Type(), true
	}
	return nil, false
}

// lookup finds a name as the file of the function sees it.
func (r reader) lookup(name string) types.Object {
	pkgName, member, qualified := strings.Cut(name, ".")
	scope := r.c.Pkg.Types.Scope()
	if !qualified {
		return scope.Lookup(name)
	}
	for _, file := range r.c.Pkg.Syntax {
		if file.FileStart <= r.c.Decl.Name.Pos() && r.c.Decl.Name.Pos() < file.FileEnd {
			if p, ok := r.c.Pkg.TypesInfo.Scopes[file].Lookup(pkgName).(*types.PkgName); ok {
				return p.Imported().Scope().Lookup(member)
			}
		}
	}
	// A comment does not need the import: any package that is loaded will do.
	for _, i := range allImports(r.c.Pkg.Types) {
		if i.Name() == pkgName {
			if o := i.Scope().Lookup(member); o != nil {
				return o
			}
		}
	}
	return nil
}

func allImports(p *types.Package) []*types.Package {
	var out []*types.Package
	var visit func(p *types.Package)
	visit = func(p *types.Package) {
		for _, i := range p.Imports() {
			if !slices.Contains(out, i) {
				out = append(out, i)
				visit(i)
			}
		}
	}
	visit(p)
	return out
}

// Check checks the comments and the error sets.
func Check(p *core.Program, a *flow.Analysis) error {
	contracts := Read(p, a)
	checkErrors(p, a, contracts)
	return nil
}
