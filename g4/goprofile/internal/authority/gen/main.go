// Command gen writes the list of what gives authority in the standard library.
//
//	go run ./internal/authority/gen > internal/authority/std.txt
package main

import (
	"cmp"
	"fmt"
	"go/types"
	"log"
	"os"
	"slices"
	"strings"

	"github.com/google/capslock/interesting"
	"golang.org/x/tools/go/packages"
	"golang.org/x/tools/go/ssa"
	"golang.org/x/tools/go/ssa/ssautil"

	"goprofile/internal/authority"
)

func main() {
	log.SetFlags(0)
	if err := run(); err != nil {
		log.Fatal(err)
	}
}

func run() error {
	os.Setenv("CGO_ENABLED", "0")
	loaded, err := packages.Load(&packages.Config{Mode: packages.LoadAllSyntax}, "std")
	if err != nil {
		return err
	}
	prog, _ := ssautil.AllPackages(loaded, ssa.InstantiateGenerics)
	prog.Build()

	kinds := make(map[*ssa.Function][]authority.Kind)
	decided := make(map[*ssa.Function]bool)
	calls := make(map[*ssa.Function][]*ssa.Function)
	var all []*ssa.Function
	for f := range ssautil.AllFunctions(prog) {
		all = append(all, f)
		kinds[f], decided[f] = classify(f)
		if !decided[f] {
			var used []authority.Kind
			calls[f], used = uses(f)
			kinds[f] = silent(used)
		}
	}
	for changed := true; changed; {
		changed = false
		for _, f := range all {
			if decided[f] {
				continue
			}
			for _, c := range calls[f] {
				if merged := authority.Merge(kinds[f], silent(kinds[c])); len(merged) > len(kinds[f]) {
					kinds[f], changed = merged, true
				}
			}
		}
	}

	lines := make(map[string]string)
	add := func(o types.Object, k []authority.Kind) {
		if len(k) > 0 {
			name := authority.Name(o)
			lines[name] = strings.Join(k, ",") + " " + name
		}
	}
	for _, f := range all {
		if f.Synthetic != "" && f.Origin() == nil {
			continue // a wrapper for a type of another package that embeds this one
		}
		if o, ok := f.Object().(*types.Func); ok && o.Exported() && public(o.Pkg()) {
			add(o, kinds[f])
		}
	}
	for _, pkg := range prog.AllPackages() {
		if !public(pkg.Pkg) {
			continue
		}
		for _, name := range pkg.Pkg.Scope().Names() {
			if v, ok := pkg.Pkg.Scope().Lookup(name).(*types.Var); ok && v.Exported() {
				if k, ok := authority.Rule(pkg.Pkg.Path(), name); ok && !core(v) {
					add(v, k)
				}
			}
		}
	}
	sorted := make([]string, 0, len(lines))
	for _, l := range lines {
		sorted = append(sorted, l)
	}
	slices.SortFunc(sorted, func(a, b string) int {
		_, x, _ := strings.Cut(a, " ")
		_, y, _ := strings.Cut(b, " ")
		return cmp.Compare(x, y)
	})
	fmt.Println("# Written by gen. Do not edit: change rules.go and run gen again.")
	fmt.Println(strings.Join(sorted, "\n"))
	return nil
}

// silent drops the standard streams. Library code that prints does so to trace
// itself or to report a defect, and is not a way to print.
func silent(kinds []authority.Kind) []authority.Kind {
	return slices.DeleteFunc(slices.Clone(kinds), func(k authority.Kind) bool { return k == authority.Stdio })
}

// core reports whether v is an error value, which gives nothing.
func core(v *types.Var) bool {
	return types.Identical(v.Type(), types.Universe.Lookup("error").Type())
}

func public(pkg *types.Package) bool {
	if pkg == nil {
		return false
	}
	for part := range strings.SplitSeq(pkg.Path(), "/") {
		if part == "internal" || part == "vendor" {
			return false
		}
	}
	return true
}

func classify(f *ssa.Function) ([]authority.Kind, bool) {
	for f.Parent() != nil {
		f = f.Parent()
	}
	if f.Origin() != nil {
		f = f.Origin()
	}
	if f.Pkg == nil && (f.Object() == nil || f.Object().Pkg() == nil) {
		return nil, false
	}
	var pkg string
	if f.Pkg != nil {
		pkg = f.Pkg.Pkg.Path()
	} else {
		pkg = f.Object().Pkg().Path()
	}
	// (*os.File).Read is (*File).Read in the rules.
	if k, ok := authority.Rule(pkg, strings.ReplaceAll(strings.TrimPrefix(f.String(), pkg+"."), pkg+".", "")); ok {
		return k, true
	}
	c := interesting.ClassifierExcludingUnanalyzed(interesting.DefaultClassifier()).FunctionCategory(pkg, f.String())
	if c == "" {
		return nil, false
	}
	if k, ok := authority.FromCapslock[c]; ok {
		return []authority.Kind{k}, true
	}
	return nil, true
}

// uses returns the functions that f names, and what the variables it names
// give. Calls of a value or through an interface are left out: what they run
// was handed to f.
func uses(f *ssa.Function) (functions []*ssa.Function, kinds []authority.Kind) {
	var operands [8]*ssa.Value
	for _, b := range f.Blocks {
		for _, i := range b.Instrs {
			for _, o := range i.Operands(operands[:0]) {
				switch v := (*o).(type) {
				case *ssa.Function:
					functions = append(functions, v)
				case *ssa.Global:
					if v.Object() != nil && !core(v.Object().(*types.Var)) {
						k, _ := authority.Rule(v.Pkg.Pkg.Path(), v.Name())
						kinds = authority.Merge(kinds, k)
					}
				}
			}
		}
	}
	return functions, kinds
}
