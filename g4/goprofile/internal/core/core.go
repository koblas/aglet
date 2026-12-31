// Package core loads a Go module for the profile's tools and holds what they
// share: findings, the //profile: comments and the configuration.
package core

import (
	"fmt"
	"go/ast"
	"go/token"
	"go/types"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/BurntSushi/toml"
	"golang.org/x/tools/go/packages"
	"golang.org/x/tools/go/ssa"
	"golang.org/x/tools/go/ssa/ssautil"
)

// Config is profile.toml, beside the go.mod of the module that is checked.
type Config struct {
	// World is the path of the one package besides main that may create
	// authority.
	World string `toml:"world"`
	// Task is the path of the package that may start goroutines.
	Task string `toml:"task"`
	// Protected are globs, from the root of the repository part under check,
	// that need sign-off to edit, on top of those the tool always protects.
	Protected []string `toml:"protected"`
	// RequireErrors makes an errors comment compulsory on every exported
	// function that returns an error.
	RequireErrors bool `toml:"require_errors"`
}

// ConfigFile is the name of the configuration file.
const ConfigFile = "profile.toml"

// ReadConfig reads the configuration in dir. A missing file is an empty one.
func ReadConfig(dir string) (Config, error) {
	var c Config
	meta, err := toml.DecodeFile(filepath.Join(dir, ConfigFile), &c)
	if os.IsNotExist(err) {
		return c, nil
	}
	if err == nil && len(meta.Undecoded()) > 0 {
		err = fmt.Errorf("%s: unknown key %s", ConfigFile, meta.Undecoded()[0])
	}
	return c, err
}

// Edit replaces the bytes from Start to End of a file.
type Edit struct {
	File  string `json:"file"`
	Start int    `json:"start"`
	End   int    `json:"end"`
	New   string `json:"new"`
}

// Finding is one mistake. Its code is stable.
type Finding struct {
	Code    string `json:"code"`
	File    string `json:"file"`
	Line    int    `json:"line,omitempty"`
	Column  int    `json:"column,omitempty"`
	Message string `json:"message"`
	Fix     []Edit `json:"fix,omitempty"`
}

func (f Finding) String() string {
	return fmt.Sprintf("%s:%d:%d: %s: %s", f.File, f.Line, f.Column, f.Code, f.Message)
}

// Package is a package outside the standard library.
type Package struct {
	*packages.Package
	SSA   *ssa.Package
	First bool // part of the module that is checked
}

// Program is the module that is checked, with the source of every dependency
// outside the standard library. The standard library has types but no bodies.
type Program struct {
	Dir      string
	Module   string
	Config   Config
	Fset     *token.FileSet
	Packages []*Package // imports before importers
	Prog     *ssa.Program
	Funcs    []*ssa.Function // those with a body, outside the standard library

	byTypes  map[*types.Package]*Package
	findings []Finding
	allowed  map[string]map[int][]*allowance // by file and line
}

const listMode = packages.NeedName | packages.NeedImports | packages.NeedDeps | packages.NeedModule
const loadMode = packages.NeedName | packages.NeedFiles | packages.NeedCompiledGoFiles | packages.NeedImports |
	packages.NeedTypes | packages.NeedTypesSizes | packages.NeedSyntax | packages.NeedTypesInfo | packages.NeedModule

// Load loads the module in dir.
func Load(dir string) (*Program, error) {
	dir, err := filepath.Abs(dir)
	if err != nil {
		return nil, err
	}
	config, err := ReadConfig(dir)
	if err != nil {
		return nil, err
	}
	listed, err := packages.Load(&packages.Config{Mode: listMode, Dir: dir}, "./...")
	if err != nil {
		return nil, err
	}
	var paths []string
	packages.Visit(listed, nil, func(p *packages.Package) {
		if p.Module != nil {
			paths = append(paths, p.PkgPath)
		}
	})
	if len(paths) == 0 {
		return nil, fmt.Errorf("no packages in %s", dir)
	}
	fset := token.NewFileSet()
	loaded, err := packages.Load(&packages.Config{Mode: loadMode, Dir: dir, Fset: fset}, paths...)
	if err != nil {
		return nil, err
	}
	for _, p := range loaded {
		if len(p.Errors) > 0 {
			return nil, fmt.Errorf("%s does not compile: %v", p.PkgPath, p.Errors[0])
		}
	}
	prog, ssaPackages := ssautil.Packages(loaded, ssa.InstantiateGenerics)
	prog.Build()

	p := &Program{
		Dir: dir, Config: config, Fset: fset, Prog: prog,
		byTypes: make(map[*types.Package]*Package),
		allowed: make(map[string]map[int][]*allowance),
	}
	for i, l := range loaded {
		pkg := &Package{Package: l, SSA: ssaPackages[i], First: l.Module != nil && l.Module.Main}
		if pkg.First {
			p.Module = l.Module.Path
		}
		p.byTypes[l.Types] = pkg
	}
	p.sortPackages()
	functions := ssautil.AllFunctions(prog)
	// That leaves out the methods of a type that is never made into an
	// interface.
	var add func(f *ssa.Function)
	add = func(f *ssa.Function) {
		if f != nil && !functions[f] {
			functions[f] = true
			for _, g := range f.AnonFuncs {
				add(g)
			}
		}
	}
	for _, l := range loaded {
		for _, o := range l.TypesInfo.Defs {
			if f, ok := o.(*types.Func); ok {
				add(prog.FuncValue(f))
			}
		}
	}
	for f := range functions {
		if f.Blocks != nil && p.PackageOf(f) != nil {
			p.Funcs = append(p.Funcs, f)
		}
	}
	slices.SortFunc(p.Funcs, func(a, b *ssa.Function) int {
		if a.Pos() != b.Pos() {
			return int(a.Pos() - b.Pos())
		}
		return strings.Compare(a.String(), b.String())
	})
	p.readAllowances()
	return p, nil
}

func (p *Program) sortPackages() {
	done := make(map[*Package]bool)
	var visit func(pkg *Package)
	visit = func(pkg *Package) {
		if pkg == nil || done[pkg] {
			return
		}
		done[pkg] = true
		imports := slices.Clone(pkg.Types.Imports())
		slices.SortFunc(imports, func(a, b *types.Package) int { return strings.Compare(a.Path(), b.Path()) })
		for _, i := range imports {
			visit(p.byTypes[i])
		}
		p.Packages = append(p.Packages, pkg)
	}
	var all []*Package
	for _, pkg := range p.byTypes {
		all = append(all, pkg)
	}
	slices.SortFunc(all, func(a, b *Package) int { return strings.Compare(a.PkgPath, b.PkgPath) })
	for _, pkg := range all {
		visit(pkg)
	}
}

// Lookup returns the loaded package of a types package, or nil when it is part
// of the standard library.
func (p *Program) Lookup(t *types.Package) *Package { return p.byTypes[t] }

// PackageOf returns the package that a function was written in, or nil when
// that is the standard library.
func (p *Program) PackageOf(f *ssa.Function) *Package {
	for f.Parent() != nil {
		f = f.Parent()
	}
	if f.Origin() != nil {
		f = f.Origin()
	}
	if f.Pkg != nil {
		return p.byTypes[f.Pkg.Pkg]
	}
	if o := f.Object(); o != nil && o.Pkg() != nil {
		return p.byTypes[o.Pkg()]
	}
	return nil
}

// FirstParty returns the packages of the module that is checked.
func (p *Program) FirstParty() []*Package {
	var out []*Package
	for _, pkg := range p.Packages {
		if pkg.First {
			out = append(out, pkg)
		}
	}
	return out
}

// allowance is an allow comment.
type allowance struct {
	code string
	pos  token.Pos
	used bool
}

// ReportUnused reports the allow comments that allowed nothing. It is for the
// end of a run with every tool.
func (p *Program) ReportUnused() {
	seen := make(map[*allowance]bool)
	for _, lines := range p.allowed {
		for _, all := range lines {
			for _, a := range all {
				if !a.used && !seen[a] {
					seen[a] = true
					p.Report("GP001", a.pos, nil, "this allow comment has no %s to allow", a.code)
				}
			}
		}
	}
}

// Report adds a finding, unless an allow comment covers it.
func (p *Program) Report(code string, pos token.Pos, fix []Edit, format string, args ...any) {
	at := p.Fset.Position(pos)
	for _, a := range p.allowed[at.Filename][at.Line] {
		if a.code == code {
			a.used = true
			return
		}
	}
	p.Add(Finding{
		Code: code, File: p.Relative(at.Filename), Line: at.Line, Column: at.Column,
		Message: fmt.Sprintf(format, args...), Fix: fix,
	})
}

// Add adds a finding that has no place in the source.
func (p *Program) Add(f Finding) { p.findings = append(p.findings, f) }

// Relative returns a file's name as seen from the module.
func (p *Program) Relative(file string) string {
	if r, err := filepath.Rel(p.Dir, file); err == nil && !strings.HasPrefix(r, "..") {
		return r
	}
	return file
}

// Edit makes an edit of the source from pos to end.
func (p *Program) Edit(pos, end token.Pos, text string) Edit {
	a, b := p.Fset.Position(pos), p.Fset.Position(end)
	return Edit{File: p.Relative(a.Filename), Start: a.Offset, End: b.Offset, New: text}
}

// Findings returns what was reported, each once, by place.
func (p *Program) Findings() []Finding { return Sorted(p.findings) }

// Sorted puts findings in the order of their places and drops repeats, which
// arise when a generic function has several instances.
func Sorted(findings []Finding) []Finding {
	out := slices.Clone(findings)
	slices.SortStableFunc(out, func(a, b Finding) int {
		if c := strings.Compare(a.File, b.File); c != 0 {
			return c
		}
		if a.Line != b.Line {
			return a.Line - b.Line
		}
		if a.Column != b.Column {
			return a.Column - b.Column
		}
		if c := strings.Compare(a.Code, b.Code); c != 0 {
			return c
		}
		return strings.Compare(a.Message, b.Message)
	})
	return slices.CompactFunc(out, func(a, b Finding) bool {
		return a.File == b.File && a.Line == b.Line && a.Column == b.Column && a.Code == b.Code && a.Message == b.Message
	})
}

// Directive is a comment of the form //profile:name text.
type Directive struct {
	Name string
	Text string
	Pos  token.Pos
}

// Prefix starts each comment that is meant for the profile's tools.
const Prefix = "//profile:"

// names are the directives there are.
var names = []string{"allow", "pure", "requires", "ensures", "errors", "enum", "notenum", "parse", "arbitrary"}

// ParseDirective reads a comment.
func ParseDirective(c *ast.Comment) (Directive, bool) {
	rest, ok := strings.CutPrefix(c.Text, Prefix)
	if !ok {
		return Directive{}, false
	}
	name, text, _ := strings.Cut(rest, " ")
	return Directive{Name: name, Text: strings.TrimSpace(text), Pos: c.Slash}, true
}

// Directives reads those of a comment group that have a name.
func Directives(doc *ast.CommentGroup, name string) []Directive {
	if doc == nil {
		return nil
	}
	var out []Directive
	for _, c := range doc.List {
		if d, ok := ParseDirective(c); ok && d.Name == name {
			out = append(out, d)
		}
	}
	return out
}

// readAllowances finds the comments //profile:allow CODE reason. One covers its
// whole comment and the next line; in the comment of a
// declaration that is the line of its name.
func (p *Program) readAllowances() {
	for _, pkg := range p.FirstParty() {
		for _, file := range pkg.Syntax {
			p.ReadAllowances(file)
		}
	}
}

// ReadAllowances does so for a file that is not loaded with the program, such
// as one with tests.
func (p *Program) ReadAllowances(file *ast.File) {
	for _, group := range file.Comments {
		for _, c := range group.List {
			d, ok := ParseDirective(c)
			if !ok {
				continue
			}
			if !slices.Contains(names, d.Name) {
				p.Report("GP001", c.Slash, nil, "unknown comment %s%s", Prefix, d.Name)
				continue
			}
			if d.Name != "allow" {
				continue
			}
			code, reason, _ := strings.Cut(d.Text, " ")
			if !strings.HasPrefix(code, "GP") || strings.TrimSpace(reason) == "" {
				p.Report("GP001", c.Slash, nil, "an allow comment needs a code and a reason")
				continue
			}
			at := p.Fset.Position(c.Slash)
			lines := p.allowed[at.Filename]
			if lines == nil {
				lines = make(map[int][]*allowance)
				p.allowed[at.Filename] = lines
			}
			a := &allowance{code: code, pos: c.Slash}
			for line := p.Fset.Position(group.Pos()).Line; line <= p.Fset.Position(group.End()).Line+1; line++ {
				lines[line] = append(lines[line], a)
			}
		}
	}
}

// FuncDecls calls f for each function declaration of a package.
func (pkg *Package) FuncDecls(f func(*ast.FuncDecl, *types.Func)) {
	for _, file := range pkg.Syntax {
		for _, d := range file.Decls {
			if fd, ok := d.(*ast.FuncDecl); ok {
				if obj, ok := pkg.TypesInfo.Defs[fd.Name].(*types.Func); ok {
					f(fd, obj)
				}
			}
		}
	}
}
