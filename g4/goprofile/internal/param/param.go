// Package param is tool 2: outside main and the world package, no code may
// use the functions, variables and types of the standard library that create
// authority. It has to come in as an argument.
//
// Any mention counts, not only a call, so that a function cannot be renamed
// first. The methods of a value that was handed in are free to use. Tests are
// left out.
package param

import (
	"go/ast"
	"go/types"
	"strings"

	"goprofile/internal/authority"
	"goprofile/internal/core"
)

// Check reports each use.
func Check(p *core.Program) error {
	for _, pkg := range p.FirstParty() {
		if pkg.Name == "main" || pkg.PkgPath == p.Config.World {
			continue
		}
		c := checker{p: p, pkg: pkg}
		for _, file := range pkg.Syntax {
			ast.Inspect(file, c.visit)
		}
	}
	return nil
}

type checker struct {
	p   *core.Program
	pkg *core.Package
}

func (c checker) visit(n ast.Node) bool {
	switch n := n.(type) {
	case *ast.ImportSpec:
		switch path := strings.Trim(n.Path.Value, `"`); path {
		case "C", "plugin", "syscall", "unsafe":
			c.p.Report("GP201", n.Pos(), nil, "import of %s gives authority over everything; only main and the world package may do that", path)
		}
	case *ast.Ident:
		c.use(n)
	case *ast.CompositeLit:
		c.make(n, c.pkg.TypesInfo.TypeOf(n))
	case *ast.ValueSpec:
		if n.Type != nil {
			c.make(n, c.pkg.TypesInfo.TypeOf(n.Type))
		}
	case *ast.CallExpr:
		if id, ok := n.Fun.(*ast.Ident); ok && id.Name == "new" && len(n.Args) == 1 {
			if _, ok := c.pkg.TypesInfo.Uses[id].(*types.Builtin); ok {
				c.make(n, c.pkg.TypesInfo.TypeOf(n.Args[0]))
			}
		}
	}
	return true
}

func (c checker) use(id *ast.Ident) {
	o := c.pkg.TypesInfo.Uses[id]
	if b, ok := o.(*types.Builtin); ok && (b.Name() == "print" || b.Name() == "println") {
		c.p.Report("GP201", id.Pos(), nil, "%s writes to standard error; take an io.Writer as a parameter", b.Name())
		return
	}
	if o == nil || o.Pkg() == nil {
		return
	}
	// A method uses what its value was given. The exceptions reach past it.
	if authority.IsMethod(o) {
		switch o.(*types.Func).FullName() {
		case "(*log.Logger).Fatal", "(*log.Logger).Fatalf", "(*log.Logger).Fatalln", "(time.Time).Local":
		default:
			return
		}
	}
	if kinds := authority.Of(o); len(kinds) > 0 {
		c.p.Report("GP201", id.Pos(), nil, "%s gives %s; only main and the world package may use it: take the authority as a parameter",
			authority.Name(o), strings.Join(kinds, " and "))
	}
}

func (c checker) make(n ast.Node, t types.Type) {
	if t == nil {
		return
	}
	if kind, ok := authority.MakerOf(t); ok {
		c.p.Report("GP202", n.Pos(), nil, "a new %s has %s of its own; only main and the world package may make one: take it as a parameter", t, kind)
	}
}
