// Package taskscope is the lint of tool 4: goroutines start only in the task
// package, whose tasks have a context, return an error and recover their own
// panics.
//
// It reads tests as well, and covers the library functions that start a
// goroutine for their caller.
package taskscope

import (
	"go/ast"
	"go/parser"
	"go/token"
	"go/types"
	"path/filepath"

	"goprofile/internal/core"
)

// starters run a function in a goroutine of its own.
var starters = map[string]bool{
	"(*sync.WaitGroup).Go": true, "time.AfterFunc": true, "context.AfterFunc": true,
	"(*golang.org/x/sync/errgroup.Group).Go": true, "(*golang.org/x/sync/errgroup.Group).TryGo": true,
	"(*golang.org/x/sync/singleflight.Group).DoChan": true, "(*net/rpc.Client).Go": true,
}

// Check reports each goroutine started outside the task package.
func Check(p *core.Program) error {
	for _, pkg := range p.FirstParty() {
		if pkg.PkgPath == p.Config.Task {
			continue
		}
		for _, file := range pkg.Syntax {
			ast.Inspect(file, func(n ast.Node) bool {
				switch n := n.(type) {
				case *ast.GoStmt:
					report(p, n.Pos(), "a bare go statement")
				case *ast.Ident:
					if f, ok := pkg.TypesInfo.Uses[n].(*types.Func); ok && starters[f.Origin().FullName()] {
						report(p, n.Pos(), f.FullName())
					}
				}
				return true
			})
		}
		if err := checkTests(p, pkg); err != nil {
			return err
		}
	}
	return nil
}

func report(p *core.Program, pos token.Pos, what string) {
	p.Report("GP401", pos, nil, "%s starts a goroutine that nothing waits for or recovers; use a task scope", what)
}

// checkTests looks for go statements in the test files, which are not loaded.
func checkTests(p *core.Program, pkg *core.Package) error {
	if len(pkg.GoFiles) == 0 {
		return nil
	}
	files, err := filepath.Glob(filepath.Join(filepath.Dir(pkg.GoFiles[0]), "*_test.go"))
	if err != nil {
		return err
	}
	for _, name := range files {
		file, err := parser.ParseFile(p.Fset, name, nil, parser.ParseComments|parser.SkipObjectResolution)
		if err != nil {
			return err
		}
		p.ReadAllowances(file)
		ast.Inspect(file, func(n ast.Node) bool {
			if g, ok := n.(*ast.GoStmt); ok {
				report(p, g.Pos(), "a bare go statement")
			}
			return true
		})
	}
	return nil
}
