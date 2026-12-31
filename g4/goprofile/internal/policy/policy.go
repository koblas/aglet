// Package policy is tool 1: it checks authority.toml against the authority
// that each package and dependency can reach.
//
// It searches a call graph of the whole program, the dependencies included.
// What the standard library reaches comes from the authority package. A call
// through an interface or a function value leads to every function that can
// flow there, and printing a value leads to its String method. Using a file or
// connection that was handed in through an interface does not count: whoever
// opened it had the authority.
package policy

import (
	"cmp"
	"errors"
	"fmt"
	"go/types"
	"io/fs"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/BurntSushi/toml"
	"golang.org/x/tools/go/callgraph/vta"
	"golang.org/x/tools/go/ssa"

	"goprofile/internal/authority"
	"goprofile/internal/core"
	"goprofile/internal/flow"
)

// FileName is the name of the policy file, beside go.mod.
const FileName = "authority.toml"

type entry struct {
	Allow []string `toml:"allow"`
}

type policy struct {
	Default    entry            `toml:"default"`
	Module     map[string]entry `toml:"module"`     // by package, from the root of the module
	Dependency map[string]entry `toml:"dependency"` // by package or module path
}

func read(file string) (policy, error) {
	var p policy
	meta, err := toml.DecodeFile(file, &p)
	if err == nil && len(meta.Undecoded()) > 0 {
		err = fmt.Errorf("unknown key %s", meta.Undecoded()[0])
	}
	return p, err
}

// Check reports the packages that reach what they are not allowed to, and the
// entries that allow more than is reached.
func Check(p *core.Program) error {
	rules, err := read(filepath.Join(p.Dir, FileName))
	if errors.Is(err, fs.ErrNotExist) {
		p.Add(core.Finding{Code: "GP103", File: FileName, Message: "there is no authority.toml"})
		return nil
	}
	if err != nil {
		p.Add(core.Finding{Code: "GP103", File: FileName, Message: err.Error()})
		return nil
	}
	reached := Reach(p)
	used := make(map[string]bool)
	for _, pkg := range p.Packages {
		key, e, found := rules.of(p, pkg)
		if found {
			used[key] = true
		}
		for _, k := range slices.Sorted(maps.Keys(reached[pkg])) {
			if !slices.Contains(e.Allow, k) {
				path := reached[pkg][k]
				p.Report("GP101", path[0].Pos(), nil, "package %s reaches %s, which %s does not allow: %s",
					pkg.PkgPath, k, FileName, describe(path))
			}
		}
	}
	rules.checkEntries(p, reached, used)
	return nil
}

// of returns the entry for a package and its key in the file.
func (r policy) of(p *core.Program, pkg *core.Package) (string, entry, bool) {
	if pkg.First {
		name := strings.TrimPrefix(strings.TrimPrefix(pkg.PkgPath, p.Module), "/")
		if name == "" {
			name = "."
		}
		if e, ok := r.Module[name]; ok {
			return "module." + name, e, true
		}
		return "", r.Default, false
	}
	for _, name := range []string{pkg.PkgPath, pkg.Module.Path} {
		if e, ok := r.Dependency[name]; ok {
			return "dependency." + name, e, true
		}
	}
	return "", r.Default, false
}

func (r policy) checkEntries(p *core.Program, reached map[*core.Package]map[string]Path, used map[string]bool) {
	report := func(code, format string, args ...any) {
		p.Add(core.Finding{Code: code, File: FileName, Message: fmt.Sprintf(format, args...)})
	}
	check := func(table string, entries map[string]entry) {
		for _, name := range slices.Sorted(maps.Keys(entries)) {
			key := table + "." + name
			if !used[key] {
				report("GP103", "[%s] is not a package of the program", key)
				continue
			}
			for _, k := range entries[name].Allow {
				if !slices.Contains(authority.Kinds, k) {
					report("GP103", "[%s] allows %q, which is not one of %s", key, k, strings.Join(authority.Kinds, ", "))
					continue
				}
				needed := false
				for pkg, kinds := range reached {
					if at, _, _ := r.of(p, pkg); at == key && kinds[k] != nil {
						needed = true
					}
				}
				if !needed {
					report("GP102", "[%s] allows %s, which it does not reach", key, k)
				}
			}
		}
	}
	for _, k := range r.Default.Allow {
		if !slices.Contains(authority.Kinds, k) {
			report("GP103", "[default] allows %q, which is not one of %s", k, strings.Join(authority.Kinds, ", "))
		}
	}
	check("module", r.Module)
	check("dependency", r.Dependency)
}

// Path is how a package reaches authority: its functions, then the name in the
// standard library.
type Path []step

type step struct {
	*ssa.Function
	leaf string
}

func describe(p Path) string {
	names := make([]string, len(p))
	for i, s := range p {
		names[i] = s.leaf
		if s.leaf == "" {
			names[i] = s.String()
		}
	}
	return strings.Join(names, " -> ")
}

// Reach returns the kinds that each package can reach, with a shortest path
// for each.
func Reach(p *core.Program) map[*core.Package]map[string]Path {
	edges := Graph(p)
	direct := make(map[*ssa.Function]map[string]string)
	for _, f := range p.Funcs {
		direct[f] = Direct(f)
	}
	out := make(map[*core.Package]map[string]Path)
	callers := make(map[*ssa.Function][]*ssa.Function)
	for _, f := range p.Funcs {
		for _, g := range edges[f] {
			callers[g] = append(callers[g], f)
		}
	}
	for _, kind := range authority.Kinds {
		// Search backwards from the functions that use the kind.
		paths := make(map[*ssa.Function]Path)
		var queue []*ssa.Function
		for _, f := range p.Funcs {
			if leaf, ok := direct[f][kind]; ok {
				paths[f] = Path{{Function: f}, {leaf: leaf}}
				queue = append(queue, f)
			}
		}
		for len(queue) > 0 {
			f := queue[0]
			queue = queue[1:]
			pkg := p.PackageOf(f)
			if out[pkg] == nil {
				out[pkg] = make(map[string]Path)
			}
			if _, ok := out[pkg][kind]; !ok {
				out[pkg][kind] = paths[f]
			}
			for _, c := range callers[f] {
				if _, ok := paths[c]; !ok {
					paths[c] = append(Path{{Function: c}}, paths[f]...)
					queue = append(queue, c)
				}
			}
		}
	}
	return out
}

// Direct returns the kinds that a function uses itself, each with the name of
// what gives it.
func Direct(f *ssa.Function) map[string]string {
	out := make(map[string]string)
	add := func(kinds []authority.Kind, name string) {
		for _, k := range kinds {
			if old, ok := out[k]; !ok || name < old {
				out[k] = name
			}
		}
	}
	use := func(o types.Object) {
		if o != nil && o.Pkg() != nil {
			add(authority.Of(o), authority.Name(o))
		}
	}
	var operands [8]*ssa.Value
	for _, b := range f.Blocks {
		for _, i := range b.Instrs {
			for _, o := range i.Operands(operands[:0]) {
				switch v := (*o).(type) {
				case *ssa.Function:
					if obj := core.Object(v); obj != nil {
						use(obj)
					}
				case *ssa.Global:
					use(v.Object())
				case *ssa.Builtin:
					if v.Name() == "print" || v.Name() == "println" {
						add([]authority.Kind{authority.Stdio}, v.Name())
					}
				}
			}
			switch i := i.(type) {
			case *ssa.Alloc:
				if k, ok := authority.MakerOf(i.Type().(*types.Pointer).Elem()); ok {
					add([]authority.Kind{k}, i.Type().(*types.Pointer).Elem().String()+"{}")
				}
			case *ssa.Convert:
				if isUnsafe(i.Type()) || isUnsafe(i.X.Type()) {
					add([]authority.Kind{authority.Unsafe}, "unsafe.Pointer")
				}
			}
			if c, ok := i.(ssa.CallInstruction); ok {
				if g := c.Common().StaticCallee(); g != nil && g.Blocks == nil {
					name := flow.Name(g)
					switch {
					case strings.HasPrefix(name, "(reflect.Value).Call"), strings.HasPrefix(name, "(reflect.Value).Method"):
						add([]authority.Kind{authority.Unsafe}, name)
					case g.Synthetic == "" && g.Pkg == f.Pkg && f.Pkg != nil: // assembly, or go:linkname
						add([]authority.Kind{authority.Unsafe}, name+" (no Go body)")
					}
				}
			}
		}
	}
	return out
}

func isUnsafe(t types.Type) bool {
	b, ok := t.Underlying().(*types.Basic)
	return ok && b.Kind() == types.UnsafePointer
}

// Graph returns the functions, outside the standard library, that each
// function can lead to: those it calls, and those it names, since a function
// value may be run by whoever receives it.
func Graph(p *core.Program) map[*ssa.Function][]*ssa.Function {
	known := make(map[*ssa.Function]bool)
	for _, f := range p.Funcs {
		known[f] = true
	}
	edges := make(map[*ssa.Function]map[*ssa.Function]bool)
	add := func(from, to *ssa.Function) {
		if !known[from] || !known[to] || from == to {
			return
		}
		// Every package runs the init functions of those it imports, which
		// answer for themselves.
		if from.Pkg != to.Pkg && to.Name() == "init" {
			return
		}
		if edges[from] == nil {
			edges[from] = make(map[*ssa.Function]bool)
		}
		edges[from][to] = true
	}

	all := make(map[*ssa.Function]bool)
	for _, f := range p.Funcs {
		all[f] = true
	}
	for f, n := range vta.CallGraph(all, nil).Nodes {
		for _, e := range n.Out {
			if f != nil {
				add(f, e.Callee.Func)
				// A wrapper stands for the method that it calls.
				if e.Callee.Func.Synthetic != "" {
					for _, o := range e.Callee.Out {
						add(f, o.Callee.Func)
					}
				}
			}
		}
	}
	var operands [8]*ssa.Value
	for _, f := range p.Funcs {
		for _, b := range f.Blocks {
			for _, i := range b.Instrs {
				for _, o := range i.Operands(operands[:0]) {
					if g, ok := (*o).(*ssa.Function); ok {
						add(f, g)
					}
				}
			}
		}
		flow.EachCall(f, func(c *ssa.CallCommon, _ ssa.Instruction) {
			for _, m := range methodsRun(c) {
				if g := p.Prog.FuncValue(m); g != nil {
					add(f, g)
				}
			}
		})
	}
	out := make(map[*ssa.Function][]*ssa.Function)
	for f, to := range edges {
		out[f] = slices.SortedFunc(maps.Keys(to), func(a, b *ssa.Function) int {
			return cmp.Or(cmp.Compare(a.Pos(), b.Pos()), strings.Compare(a.String(), b.String()))
		})
	}
	return out
}

// methodsRun returns the methods that the standard library may run on the
// values that a call hands it: those that the parameter's interface has, and
// those that print the value when the parameter is of type any.
func methodsRun(c *ssa.CallCommon) []*types.Func {
	f := c.StaticCallee()
	if c.IsInvoke() || f == nil || f.Blocks != nil || f.Pkg == nil {
		return nil
	}
	var out []*types.Func
	hand := func(v ssa.Value) {
		m, ok := v.(*ssa.MakeInterface)
		if !ok {
			return
		}
		i := m.Type().Underlying().(*types.Interface)
		if i.NumMethods() == 0 {
			out = append(out, core.FormatOf(m.X.Type()).Methods...)
			return
		}
		set := types.NewMethodSet(m.X.Type())
		for want := range i.Methods() {
			if sel := set.Lookup(want.Pkg(), want.Name()); sel != nil {
				out = append(out, sel.Obj().(*types.Func))
			}
		}
	}
	for n, a := range c.Args {
		hand(a)
		if n == len(c.Args)-1 && f.Signature.Variadic() {
			elems, _ := core.VariadicElements(a)
			for _, e := range elems {
				hand(e)
			}
		}
	}
	return out
}

// Exists reports whether a module has a policy file.
func Exists(dir string) bool {
	_, err := os.Stat(filepath.Join(dir, FileName))
	return err == nil
}
