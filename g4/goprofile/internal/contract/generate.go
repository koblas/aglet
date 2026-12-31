package contract

import (
	"bytes"
	_ "embed"
	"encoding/json"
	"fmt"
	"go/ast"
	"go/format"
	"go/types"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"goprofile/internal/core"
	"goprofile/internal/flow"
	"goprofile/internal/sumtype"
)

//go:embed source.go.txt
var sourceText string

// Note says why a contract has no generated test.
type Note struct {
	Function string
	Why      string
}

const (
	helperFile = "zz_profile_contracts.go"
	testFile   = "zz_profile_contracts_test.go"
)

// Generate writes to dir the sources with their contracts built in, a property
// test and a fuzz target for each contract, and overlay.json, which makes the
// go command use them: go test -overlay dir/overlay.json ./...
func Generate(p *core.Program, a *flow.Analysis, dir string) (notes []Note, err error) {
	replace := make(map[string]string)
	write := func(target string, text []byte) error {
		name := filepath.Join(dir, fmt.Sprintf("%d_%s", len(replace), filepath.Base(target)))
		replace[target] = name
		return os.WriteFile(name, text, 0o666)
	}
	enums := sumtype.Enums(p)
	byPackage := make(map[*core.Package][]*Contract)
	for _, c := range Read(p, a) {
		byPackage[c.Pkg] = append(byPackage[c.Pkg], c)
	}
	for _, pkg := range p.FirstParty() {
		contracts := byPackage[pkg]
		if len(contracts) == 0 {
			continue
		}
		folder := filepath.Dir(pkg.GoFiles[0])
		for _, file := range pkg.GoFiles {
			text, changed, err := instrument(p, file, contracts)
			if err != nil {
				return nil, err
			}
			if changed {
				if err := write(file, text); err != nil {
					return nil, err
				}
			}
		}
		if err := write(filepath.Join(folder, helperFile), helper(pkg, contracts)); err != nil {
			return nil, err
		}
		g := generator{pkg: pkg, enums: enums, made: make(map[string]string), imports: make(map[string]string), program: p}
		text, n, err := g.tests(contracts)
		if err != nil {
			return nil, err
		}
		notes = append(notes, n...)
		if err := write(filepath.Join(folder, testFile), text); err != nil {
			return nil, err
		}
	}
	overlay, err := json.MarshalIndent(map[string]any{"Replace": replace}, "", "  ")
	if err != nil {
		return nil, err
	}
	return notes, os.WriteFile(filepath.Join(dir, "overlay.json"), overlay, 0o666)
}

const helperText = `
func profileIs(err, target error) bool { return profileerrors.Is(err, target) }

func profileAs[T error](err error) bool {
	var target T
	return profileerrors.As(err, &target)
}
`

// helper writes the file with the declared error sets. It has imports of its
// own, since a comment may name a package that its file does not import.
func helper(pkg *core.Package, contracts []*Contract) []byte {
	names := &generator{pkg: pkg, imports: make(map[string]string)}
	var functions strings.Builder
	for _, c := range contracts {
		if !c.Declared || c.Passed {
			continue
		}
		terms := []string{"false"}
		for i, o := range c.Errors {
			switch o := o.(type) {
			case *types.Var:
				terms = append(terms, fmt.Sprintf("profileIs(err, %s)", names.objectName(o)))
			case *types.TypeName:
				t := o.Type()
				if c.Pointers[i] {
					t = types.NewPointer(t)
				}
				terms = append(terms, fmt.Sprintf("profileAs[%s](err)", names.typeName(t)))
			}
		}
		fmt.Fprintf(&functions, "\nfunc profileDeclared_%s(err error) bool { return %s }\n", c.name(), strings.Join(terms, " || "))
	}
	var out strings.Builder
	fmt.Fprintf(&out, "package %s\n\nimport profileerrors \"errors\"\n", pkg.Name)
	for path, name := range names.imports {
		fmt.Fprintf(&out, "import %s %q\n", name, path)
	}
	out.WriteString(helperText)
	out.WriteString(functions.String())
	return []byte(out.String())
}

type insertion struct {
	at   int
	text string
}

// instrument builds the contracts into a file. What it adds stays on the line
// where it goes, so that the lines of the file keep their numbers.
func instrument(p *core.Program, file string, contracts []*Contract) ([]byte, bool, error) {
	text, err := os.ReadFile(file)
	if err != nil {
		return nil, false, err
	}
	var add []insertion
	var after strings.Builder
	for _, c := range contracts {
		at := p.Fset.Position(c.Decl.Body.Lbrace)
		if at.Filename != file {
			continue
		}
		where := fmt.Sprintf("%s:%d", p.Relative(file), p.Fset.Position(c.Decl.Name.Pos()).Line)
		source := func(n ast.Node) string {
			return string(text[p.Fset.Position(n.Pos()).Offset:p.Fset.Position(n.End()).Offset])
		}
		var body strings.Builder
		for _, r := range c.Requires {
			fmt.Fprintf(&body, " if !(%s) { panic(%q) };", r.Text, fmt.Sprintf("%s: %s was called against its contract: requires %s", where, c.Func.Name(), r.Text))
		}
		var checks strings.Builder
		for _, e := range c.Ensures {
			fmt.Fprintf(&checks, " if !(%s) { panic(%q) };", e.Text, fmt.Sprintf("%s: %s broke its contract: ensures %s", where, c.Func.Name(), e.Text))
		}
		results := c.Decl.Type.Results
		if c.Declared && !c.Passed {
			errName := ""
			last := results.List[len(results.List)-1]
			switch {
			case len(last.Names) > 0 && last.Names[len(last.Names)-1].Name != "_":
				errName = last.Names[len(last.Names)-1].Name
			case len(last.Names) == 0:
				errName = "profileErr"
				for i, f := range results.List {
					name := "_ "
					if i == len(results.List)-1 {
						name = errName + " "
					}
					if !results.Opening.IsValid() {
						name = "(" + name
						add = append(add, insertion{p.Fset.Position(f.End()).Offset, ")"})
					}
					add = append(add, insertion{p.Fset.Position(f.Pos()).Offset, name})
				}
			}
			if errName != "" {
				fmt.Fprintf(&checks, " if %s != nil && !(%s) { panic(%q + %s.Error()) };", errName, "profileDeclared_"+c.name()+"("+errName+")",
					fmt.Sprintf("%s: %s broke its contract: errors %s, but it returned ", where, c.Func.Name(), c.At.Text), errName)
			}
		}
		if checks.Len() > 0 {
			// The checks see the parameters as they came in.
			var params, args []string
			for _, f := range fields(c.Decl) {
				for _, n := range f.Names {
					if n.Name == "_" || !mentioned(c.Ensures, n.Name) {
						continue
					}
					params = append(params, n.Name+" "+strings.Replace(source(f.Type), "...", "[]", 1))
					args = append(args, n.Name)
				}
			}
			fmt.Fprintf(&body, " defer func(%s) { if e := recover(); e != nil { panic(e) };%s }(%s);",
				strings.Join(params, ", "), checks.String(), strings.Join(args, ", "))
		}
		add = append(add, insertion{at.Offset + 1, body.String()})

		// The tests ask whether an input is valid, with the names that this
		// file can see.
		if generic(c.Func) {
			continue
		}
		var params []string
		for _, f := range fields(c.Decl) {
			names := f.Names
			if len(names) == 0 {
				names = []*ast.Ident{ast.NewIdent("_")}
			}
			for _, n := range names {
				params = append(params, n.Name+" "+strings.Replace(source(f.Type), "...", "[]", 1))
			}
		}
		condition := "true"
		if len(c.Requires) > 0 {
			var all []string
			for _, r := range c.Requires {
				all = append(all, "("+r.Text+")")
			}
			condition = strings.Join(all, " && ")
		}
		fmt.Fprintf(&after, "\nfunc profileRequires_%s(%s) bool { return %s }\n", c.name(), strings.Join(params, ", "), condition)
	}
	if len(add) == 0 {
		return text, false, nil
	}
	slices.SortStableFunc(add, func(a, b insertion) int { return a.at - b.at })
	var out bytes.Buffer
	last := 0
	for _, i := range add {
		out.Write(text[last:i.at])
		out.WriteString(i.text)
		last = i.at
	}
	out.Write(text[last:])
	out.WriteString(after.String())
	return out.Bytes(), true, nil
}

func fields(d *ast.FuncDecl) []*ast.Field {
	var out []*ast.Field
	if d.Recv != nil {
		out = append(out, d.Recv.List...)
	}
	return append(out, d.Type.Params.List...)
}

func mentioned(clauses []Clause, name string) bool {
	found := false
	for _, c := range clauses {
		ast.Inspect(c.Expr, func(n ast.Node) bool {
			if id, ok := n.(*ast.Ident); ok && id.Name == name {
				found = true
			}
			return !found
		})
	}
	return found
}

func generic(f *types.Func) bool {
	return f.Signature().TypeParams().Len() > 0 || f.Signature().RecvTypeParams().Len() > 0
}

func (c *Contract) name() string {
	if r := c.Func.Signature().Recv(); r != nil {
		t := r.Type()
		if p, ok := t.(*types.Pointer); ok {
			t = p.Elem()
		}
		return types.Unalias(t).(*types.Named).Obj().Name() + "_" + c.Func.Name()
	}
	return c.Func.Name()
}

// generator writes the test file of a package.
type generator struct {
	program *core.Program
	pkg     *core.Package
	enums   map[*types.TypeName][]*types.Const
	made    map[string]string // the functions that make values, by type
	code    []string
	imports map[string]string // name by path
}

func (g *generator) typeName(t types.Type) string { return types.TypeString(t, g.packageName) }

func (g *generator) objectName(o types.Object) string {
	if name := g.packageName(o.Pkg()); name != "" {
		return name + "." + o.Name()
	}
	return o.Name()
}

// packageName returns the name that the file imports a package by.
func (g *generator) packageName(p *types.Package) string {
	if p == g.pkg.Types {
		return ""
	}
	if _, ok := g.imports[p.Path()]; !ok {
		g.imports[p.Path()] = fmt.Sprintf("p%d_%s", len(g.imports), p.Name())
	}
	return g.imports[p.Path()]
}

func (g *generator) tests(contracts []*Contract) ([]byte, []Note, error) {
	var tests []string
	var notes []Note
	for _, c := range contracts {
		note := func(why string) { notes = append(notes, Note{g.pkg.PkgPath + "." + c.name(), why}) }
		if generic(c.Func) {
			note("it is generic")
			continue
		}
		s := c.Func.Signature()
		var names, makes []string
		var failed error
		// What is made for a contract that turns out to have no test goes.
		code, made, imports := len(g.code), maps.Clone(g.made), maps.Clone(g.imports)
		params := slices.Collect(s.Params().Variables())
		if s.Recv() != nil {
			params = append([]*types.Var{s.Recv()}, params...)
		}
		for i, v := range params {
			make, err := g.value(v.Type())
			if err != nil {
				failed = fmt.Errorf("no value can be made for parameter %s: %w", v.Name(), err)
				break
			}
			names = append(names, fmt.Sprintf("a%d", i))
			makes = append(makes, fmt.Sprintf("\ta%d := %s\n", i, make))
		}
		if failed != nil {
			note(failed.Error())
			g.code, g.made, g.imports = g.code[:code], made, imports
			continue
		}
		args := names
		call := c.Func.Name() + "("
		if s.Recv() != nil {
			call = names[0] + "." + c.Func.Name() + "("
			args = names[1:]
		}
		call += strings.Join(args, ", ")
		if s.Variadic() {
			call += "..."
		}
		tests = append(tests, fmt.Sprintf(`
func profileCase_%[1]s(t *profiletesting.T, s *profileSource) bool {
%[2]s	if !profileRequires_%[1]s(%[3]s) {
		return false
	}
	defer func() {
		if e := recover(); e != nil {
			t.Logf("input: %[4]s"%[5]s)
			panic(e)
		}
	}()
	%[6]s)
	return true
}

func TestProfile_%[1]s(t *profiletesting.T) {
	profileRun(t, func(s *profileSource) bool { return profileCase_%[1]s(t, s) })
}

func FuzzProfile_%[1]s(f *profiletesting.F) {
	f.Add([]byte("\x05\x01\x06\x02\x07\x03\x05\x04"))
	f.Fuzz(func(t *profiletesting.T, data []byte) { profileCase_%[1]s(t, &profileSource{data: data}) })
}
`, c.name(), strings.Join(makes, ""), strings.Join(names, ", "),
			strings.TrimSuffix(strings.Repeat("%#v, ", len(names)), ", "), strings.Join(append([]string{""}, names...), ", "), call))
	}
	var out strings.Builder
	fmt.Fprintf(&out, "package %s\n\nimport (\n\tprofiledebug \"runtime/debug\"\n\tprofilerand \"math/rand/v2\"\n\tprofiletesting \"testing\"\n", g.pkg.Name)
	for path, name := range g.imports {
		fmt.Fprintf(&out, "\t%s %q\n", name, path)
	}
	out.WriteString(")\n")
	if len(tests) == 0 {
		return []byte("package " + g.pkg.Name + "\n"), notes, nil
	}
	out.WriteString(sourceText)
	out.WriteString(strings.Join(g.code, ""))
	out.WriteString(strings.Join(tests, ""))
	text, err := format.Source([]byte(out.String()))
	return text, notes, err
}

// value returns an expression that makes a value of type t from the source s.
func (g *generator) value(t types.Type) (string, error) {
	key := types.TypeString(t, nil)
	if name, ok := g.made[key]; ok {
		return name + "(s)", nil
	}
	name := fmt.Sprintf("profileMake%d", len(g.made))
	g.made[key] = name
	body, err := g.body(t)
	if err != nil {
		delete(g.made, key)
		return "", err
	}
	g.code = append(g.code, fmt.Sprintf("\nfunc %s(s *profileSource) %s {\n\ts.depth++\n\tdefer func() { s.depth-- }()\n%s}\n", name, g.typeName(t), body))
	return name + "(s)", nil
}

func (g *generator) body(t types.Type) (string, error) {
	name := g.typeName(t)
	if named, ok := types.Unalias(t).(*types.Named); ok {
		o := named.Obj()
		if o.Pkg() != nil && o.Pkg() != g.pkg.Types && !o.Exported() {
			return "", fmt.Errorf("%s is not exported", t)
		}
		if f := g.arbitrary(named); f != "" {
			return "\treturn " + f + "(profilerand.New(profilerand.NewPCG(s.bits(), s.bits())))\n", nil
		}
		if members := g.enums[o]; len(members) > 0 {
			var values []string
			for _, m := range members {
				if m.Exported() || m.Pkg() == g.pkg.Types {
					values = append(values, fmt.Sprintf("%s(%s)", name, m.Val().ExactString()))
				}
			}
			return fmt.Sprintf("\tall := []%s{%s}\n\treturn all[s.below(len(all))]\n", name, strings.Join(values, ", ")), nil
		}
		if o.Pkg() != nil && o.Pkg().Path() == "context" && o.Name() == "Context" {
			return "\treturn " + g.typeName(t)[:strings.LastIndex(g.typeName(t), ".")] + ".Background()\n", nil
		}
		if sum, ok := core.Sealed(t); ok {
			return g.sum(name, sum)
		}
	}
	switch u := t.Underlying().(type) {
	case *types.Basic:
		info := u.Info()
		switch {
		case info&types.IsBoolean != 0:
			return fmt.Sprintf("\treturn %s(s.below(2) == 1)\n", name), nil
		case info&types.IsString != 0:
			return fmt.Sprintf("\treturn %s(s.text())\n", name), nil
		case info&types.IsInteger != 0:
			bits := map[types.BasicKind]int{types.Int8: 8, types.Uint8: 8, types.Int16: 16, types.Uint16: 16, types.Int32: 32, types.Uint32: 32}[u.Kind()]
			if bits == 0 {
				bits = 64
			}
			return fmt.Sprintf("\treturn %s(s.integer(%d, %t))\n", name, bits, info&types.IsUnsigned == 0), nil
		case info&types.IsFloat != 0:
			return fmt.Sprintf("\treturn %s(s.float())\n", name), nil
		}
	case *types.Pointer:
		make, err := g.value(u.Elem())
		return fmt.Sprintf("\tv := %s\n\treturn &v\n", make), err
	case *types.Slice:
		make, err := g.value(u.Elem())
		return fmt.Sprintf("\tvar out %s\n\tfor range s.length() {\n\t\tout = append(out, %s)\n\t}\n\treturn out\n", name, make), err
	case *types.Array:
		make, err := g.value(u.Elem())
		return fmt.Sprintf("\tvar out %s\n\tfor i := range out {\n\t\tout[i] = %s\n\t}\n\treturn out\n", name, make), err
	case *types.Map:
		key, err := g.value(u.Key())
		if err != nil {
			return "", err
		}
		make, err := g.value(u.Elem())
		return fmt.Sprintf("\tout := %s{}\n\tfor range s.length() {\n\t\tout[%s] = %s\n\t}\n\treturn out\n", name, key, make), err
	case *types.Struct:
		var b strings.Builder
		fmt.Fprintf(&b, "\tvar out %s\n", name)
		for f := range u.Fields() {
			if !f.Exported() && f.Pkg() != g.pkg.Types {
				return "", fmt.Errorf("%s has unexported fields; mark a function that makes one with %sarbitrary", t, core.Prefix)
			}
			if f.Name() == "_" {
				continue
			}
			make, err := g.value(f.Type())
			if err != nil {
				return "", err
			}
			fmt.Fprintf(&b, "\tout.%s = %s\n", f.Name(), make)
		}
		b.WriteString("\treturn out\n")
		return b.String(), nil
	}
	return "", fmt.Errorf("%s is a kind of type that has no generator", t)
}

// sum picks one of the variants. Deep inside a value it takes the first that
// does not hold the sum again.
func (g *generator) sum(name string, sum *types.TypeName) (string, error) {
	var cases []string
	variants := core.Variants(sum)
	slices.SortStableFunc(variants, func(a, b types.Type) int { return holds(a, sum) - holds(b, sum) })
	for _, v := range variants {
		make, err := g.value(v)
		if err != nil {
			return "", err
		}
		cases = append(cases, make)
	}
	if len(cases) == 0 {
		return "", fmt.Errorf("%s has no variants", sum.Name())
	}
	var b strings.Builder
	fmt.Fprintf(&b, "\tn := s.below(%d)\n\tif s.depth > 4 {\n\t\tn = 0\n\t}\n\tswitch n {\n", len(cases))
	for i, c := range cases[1:] {
		fmt.Fprintf(&b, "\tcase %d:\n\t\treturn %s\n", i+1, c)
	}
	fmt.Fprintf(&b, "\t}\n\treturn %s\n", cases[0])
	return b.String(), nil
}

func holds(t types.Type, sum *types.TypeName) int {
	if p, ok := t.(*types.Pointer); ok {
		t = p.Elem()
	}
	if s, ok := t.Underlying().(*types.Struct); ok {
		for f := range s.Fields() {
			if types.Identical(f.Type(), sum.Type()) {
				return 1
			}
		}
	}
	return 0
}

// arbitrary finds the function, marked //profile:arbitrary, that makes values
// of a type from a *rand.Rand of math/rand/v2.
func (g *generator) arbitrary(t *types.Named) string {
	if t.Obj().Pkg() == nil {
		return ""
	}
	pkg := g.program.Lookup(t.Obj().Pkg())
	if pkg == nil {
		return ""
	}
	name := ""
	pkg.FuncDecls(func(d *ast.FuncDecl, f *types.Func) {
		s := f.Signature()
		if len(core.Directives(d.Doc, "arbitrary")) > 0 && s.Recv() == nil && s.Params().Len() == 1 &&
			types.TypeString(s.Params().At(0).Type(), nil) == "*math/rand/v2.Rand" &&
			s.Results().Len() == 1 && types.Identical(s.Results().At(0).Type(), t) {
			name = f.Name()
		}
	})
	if name != "" && pkg != g.pkg {
		n := g.typeName(t)
		return n[:strings.LastIndex(n, ".")+1] + name
	}
	return name
}
