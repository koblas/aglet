// Package integrity is tool 3: it compares a change with the commit it starts
// from, and stops one that makes the checks weaker unless somebody signs off.
//
// It stops a new suppression, a test that is gone or checks less, a contract
// that is gone or different, and an edit of the lint configuration or the
// authority file.
package integrity

import (
	"bufio"
	"cmp"
	"errors"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"maps"
	"os"
	"os/exec"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"strings"

	"goprofile/internal/core"
)

// protected are the files that decide what is checked.
var protected = []string{
	".golangci.y*ml", ".golangci.toml", ".golangci.json", "authority.toml", core.ConfigFile,
	"staticcheck.conf", ".go-arch-lint.yml", ".github/workflows/*", "CODEOWNERS", ".github/CODEOWNERS",
}

// Tree is the files of one side of the change, by name from the module.
type Tree map[string]string

// Options say what to compare.
type Options struct {
	Dir      string // the module
	Base     string // the commit that the change starts from
	Signoffs string // a file outside the module, with the findings that somebody accepted
}

// Check compares the module in the working tree with the base.
func Check(o Options) ([]core.Finding, error) {
	config, err := core.ReadConfig(o.Dir)
	if err != nil {
		return nil, err
	}
	before, err := baseTree(o.Dir, o.Base)
	if err != nil {
		return nil, err
	}
	// The configuration of the base decides too, so that a change cannot take a
	// file off the list and edit it.
	after, err := workingTree(o.Dir)
	if err != nil {
		return nil, err
	}
	extra := append(slices.Clone(config.Protected), protectedIn(before[core.ConfigFile])...)
	findings := Compare(before, after, extra)
	signed, err := readSignoffs(o)
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(findings, func(f core.Finding) bool { return signed[f.Code+" "+f.File] }), nil
}

func readSignoffs(o Options) (map[string]bool, error) {
	out := make(map[string]bool)
	if o.Signoffs == "" {
		return out, nil
	}
	root, err := git(o.Dir, "rev-parse", "--show-toplevel")
	if err != nil {
		return nil, err
	}
	file, err := filepath.EvalSymlinks(o.Signoffs)
	if err != nil {
		return nil, err
	}
	if file, err = filepath.Abs(file); err != nil {
		return nil, err
	}
	if r, err := filepath.Rel(strings.TrimSpace(root), file); err == nil && !strings.HasPrefix(r, "..") {
		return nil, errors.New("the sign-off file is part of the repository, where the author of the change can write it")
	}
	text, err := os.ReadFile(file)
	if err != nil {
		return nil, err
	}
	// Each line is a code, a file and who accepted it.
	for line := range strings.Lines(string(text)) {
		words := strings.Fields(line)
		if len(words) == 0 || strings.HasPrefix(words[0], "#") {
			continue
		}
		if len(words) < 3 {
			return nil, fmt.Errorf("sign-off %q needs a code, a file and a name", strings.TrimSpace(line))
		}
		out[words[0]+" "+words[1]] = true
	}
	return out, nil
}

func git(dir string, args ...string) (string, error) {
	c := exec.Command("git", args...)
	c.Dir = dir
	var stderr strings.Builder
	c.Stderr = &stderr
	out, err := c.Output()
	if err != nil {
		return "", fmt.Errorf("git %s: %w: %s", args[0], err, strings.TrimSpace(stderr.String()))
	}
	return string(out), nil
}

func baseTree(dir, base string) (Tree, error) {
	list, err := git(dir, "ls-tree", "-r", "-z", "--name-only", base, "--", ".")
	if err != nil {
		return nil, err
	}
	out := make(Tree)
	for name := range strings.SplitSeq(list, "\x00") {
		if name == "" {
			continue
		}
		text, err := git(dir, "show", base+":./"+name)
		if err != nil {
			return nil, err
		}
		out[name] = text
	}
	return out, nil
}

func workingTree(dir string) (Tree, error) {
	list, err := git(dir, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", ".")
	if err != nil {
		return nil, err
	}
	out := make(Tree)
	for name := range strings.SplitSeq(list, "\x00") {
		if name == "" {
			continue
		}
		text, err := os.ReadFile(filepath.Join(dir, name))
		if os.IsNotExist(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		out[name] = string(text)
	}
	return out, nil
}

func protectedIn(config string) []string {
	var out []string
	if _, rest, ok := strings.Cut(config, "protected"); ok {
		if _, rest, ok = strings.Cut(rest, "["); ok {
			list, _, _ := strings.Cut(rest, "]")
			for q := range strings.SplitSeq(list, ",") {
				if q = strings.Trim(strings.TrimSpace(q), `"'`); q != "" {
					out = append(out, q)
				}
			}
		}
	}
	return out
}

type comparison struct {
	before, after Tree
	findings      []core.Finding
}

func (c *comparison) report(code, file string, line int, format string, args ...any) {
	c.findings = append(c.findings, core.Finding{Code: code, File: file, Line: line, Message: fmt.Sprintf(format, args...)})
}

// Compare reports what the change weakens. extra are more protected files.
func Compare(before, after Tree, extra []string) []core.Finding {
	c := &comparison{before: before, after: after}
	c.config(append(slices.Clone(protected), extra...))
	c.suppressions()
	old, new := collect(before), collect(after)
	c.tests(old, new)
	c.testData()
	c.contracts(old, new)
	return core.Sorted(c.findings)
}

func (c *comparison) config(patterns []string) {
	names := slices.Sorted(maps.Keys(c.before))
	for n := range c.after {
		if _, ok := c.before[n]; !ok {
			names = append(names, n)
		}
	}
	for _, n := range names {
		is := slices.ContainsFunc(patterns, func(p string) bool {
			whole, _ := path.Match(p, n)
			base, _ := path.Match(p, path.Base(n))
			return whole || base && !strings.Contains(p, "/")
		})
		if !is {
			continue
		}
		old, had := c.before[n]
		new, has := c.after[n]
		switch {
		case !has:
			c.report("GP305", n, 0, "the change deletes %s, which decides what is checked", n)
		case had && old != new:
			c.report("GP305", n, 0, "the change edits %s, which decides what is checked", n)
		case !had && path.Dir(n) != ".":
			// A file further down can loosen the rules for its part.
			c.report("GP305", n, 0, "the change adds %s, which decides what is checked", n)
		}
	}
}

// suppression matches the comments that silence a check.
var suppression = regexp.MustCompile(`//\s*nolint\b.*|//lint:(file-)?ignore\b.*|#nosec\b.*|//\s*exhaustive:ignore\b.*|//\s*exhaustive:ignore-default-case-required\b.*|//profile:(allow|notenum|parse)\b.*|//\s*nilaway:.*|//\s*\+checklocks(ignore|force)\b.*|//go:build\s+ignore\b.*|//go:linkname\b.*`)

func (c *comparison) suppressions() {
	count := func(t Tree) map[string]int {
		out := make(map[string]int)
		for n, text := range t {
			if strings.HasSuffix(n, ".go") {
				for _, s := range comments(text) {
					out[s.text]++
				}
			}
		}
		return out
	}
	old, new := count(c.before), count(c.after)
	for _, n := range slices.Sorted(maps.Keys(c.after)) {
		if !strings.HasSuffix(n, ".go") {
			continue
		}
		had := make(map[string]int)
		for _, s := range comments(c.before[n]) {
			had[s.text]++
		}
		for _, s := range comments(c.after[n]) {
			if had[s.text] > 0 {
				had[s.text]--
				continue
			}
			if new[s.text] > old[s.text] { // one that only moved is not new
				c.report("GP301", n, s.line, "the change adds a suppression: %s", s.text)
			}
		}
	}
}

type comment struct {
	text string
	line int
}

// comments returns the suppressions in a file. It reads real comments, so that
// a string that looks like one is left alone; a file that does not parse is
// searched as text.
func comments(text string) []comment {
	if !suppression.MatchString(text) {
		return nil
	}
	var out []comment
	fset := token.NewFileSet()
	file, err := parser.ParseFile(fset, "", text, parser.ParseComments|parser.SkipObjectResolution)
	if err != nil {
		s := bufio.NewScanner(strings.NewReader(text))
		for line := 1; s.Scan(); line++ {
			if m := suppression.FindString(s.Text()); m != "" {
				out = append(out, comment{strings.TrimSpace(m), line})
			}
		}
		return out
	}
	for _, g := range file.Comments {
		for _, c := range g.List {
			if m := suppression.FindString(c.Text); m != "" {
				out = append(out, comment{strings.TrimSpace(m), fset.Position(c.Pos()).Line})
			}
		}
	}
	return out
}

// function is what the tool knows of a function on one side of the change.
type function struct {
	file      string
	line      int
	fails     int            // calls that can fail the test
	skips     int            // calls that skip it, and returns without a value
	literals  map[string]int // numbers and texts: inputs and expected results
	calls     map[string]int // helpers it uses
	compares  int
	contracts []string
}

type functions map[string]*function // by package directory and name

func collect(t Tree) functions {
	out := make(functions)
	for _, n := range slices.Sorted(maps.Keys(t)) {
		if !strings.HasSuffix(n, ".go") {
			continue
		}
		fset := token.NewFileSet()
		file, err := parser.ParseFile(fset, n, t[n], parser.ParseComments|parser.SkipObjectResolution)
		if err != nil {
			continue // the build reports it
		}
		for _, d := range file.Decls {
			switch d := d.(type) {
			case *ast.FuncDecl:
				key := path.Dir(n) + "." + receiver(d) + d.Name.Name
				f := measure(d)
				f.file, f.line = n, fset.Position(d.Pos()).Line
				out[key] = f
			case *ast.GenDecl:
				out.methods(n, fset, d)
				// Tables that stand outside the test functions.
				if strings.HasSuffix(n, "_test.go") && d.Tok == token.VAR {
					for _, s := range d.Specs {
						v := s.(*ast.ValueSpec)
						f := measure(v)
						f.file, f.line = n, fset.Position(v.Pos()).Line
						out[path.Dir(n)+".var "+v.Names[0].Name] = f
					}
				}
			}
		}
	}
	return out
}

// methods notes the contracts on the methods of interfaces.
func (fs functions) methods(file string, fset *token.FileSet, d *ast.GenDecl) {
	for _, s := range d.Specs {
		t, ok := s.(*ast.TypeSpec)
		if !ok {
			continue
		}
		f := &function{file: file, line: fset.Position(t.Pos()).Line, contracts: append(contracts(d.Doc), contracts(t.Doc)...)}
		if i, ok := t.Type.(*ast.InterfaceType); ok {
			for _, m := range i.Methods.List {
				if len(m.Names) == 1 {
					fs[path.Dir(file)+"."+t.Name.Name+"."+m.Names[0].Name] = &function{
						file: file, line: fset.Position(m.Pos()).Line, contracts: contracts(m.Doc),
					}
				}
			}
		}
		fs[path.Dir(file)+".type "+t.Name.Name] = f
	}
}

func receiver(d *ast.FuncDecl) string {
	if d.Recv == nil || len(d.Recv.List) == 0 {
		return ""
	}
	t := d.Recv.List[0].Type
	if s, ok := t.(*ast.StarExpr); ok {
		t = s.X
	}
	switch x := t.(type) {
	case *ast.IndexExpr:
		t = x.X
	case *ast.IndexListExpr:
		t = x.X
	}
	if id, ok := t.(*ast.Ident); ok {
		return id.Name + "."
	}
	return ""
}

var contractComment = regexp.MustCompile(`^//(profile:(requires|ensures|errors|pure|enum)|sumtype:decl|exhaustive:enforce)\b.*`)

func contracts(doc *ast.CommentGroup) []string {
	if doc == nil {
		return nil
	}
	var out []string
	for _, c := range doc.List {
		if contractComment.MatchString(c.Text) {
			out = append(out, strings.Join(strings.Fields(c.Text), " "))
		}
	}
	return out
}

var failing = regexp.MustCompile(`^(Error|Errorf|Fatal|Fatalf|Fail|FailNow|Equal\w*|NotEqual\w*|True|False|Nil|NotNil|NoError|ErrorIs|ErrorAs|Contains|Len|Empty|Panics|Diff)$`)
var skipping = regexp.MustCompile(`^(Skip|Skipf|SkipNow)$`)

func measure(n ast.Node) *function {
	f := &function{literals: make(map[string]int), calls: make(map[string]int)}
	if d, ok := n.(*ast.FuncDecl); ok {
		f.contracts = contracts(d.Doc)
	}
	ast.Inspect(n, func(n ast.Node) bool {
		switch n := n.(type) {
		case *ast.CallExpr:
			var name string
			switch fun := n.Fun.(type) {
			case *ast.SelectorExpr:
				name = fun.Sel.Name
			case *ast.Ident:
				name = fun.Name
			}
			f.calls[name]++
			if failing.MatchString(name) {
				f.fails++
				// The text of a message is free to change.
				if x, ok := n.Fun.(*ast.SelectorExpr); ok && x.Sel.Name != "Equal" && len(n.Args) > 0 {
					if l, ok := n.Args[0].(*ast.BasicLit); ok {
						f.literals[l.Value]--
					}
				}
			}
			if skipping.MatchString(name) {
				f.skips++
			}
		case *ast.ReturnStmt:
			if len(n.Results) == 0 {
				f.skips++
			}
		case *ast.BinaryExpr:
			switch n.Op {
			case token.EQL, token.NEQ, token.LSS, token.LEQ, token.GTR, token.GEQ, token.LAND, token.LOR:
				f.compares++
			}
		case *ast.BasicLit:
			f.literals[n.Value]++
		case *ast.Ident:
			if n.Name == "true" || n.Name == "false" || n.Name == "nil" {
				f.literals[n.Name]++
			}
		}
		return true
	})
	return f
}

var testName = regexp.MustCompile(`\.(Test|Fuzz|Example)[^a-z.]*[^.]*$`)

func (c *comparison) tests(old, new functions) {
	// A test that moved to another file or package under its own name is not
	// gone.
	names := make(map[string]int)
	for k := range new {
		names[k[strings.LastIndex(k, ".")+1:]]++
	}
	for _, k := range slices.Sorted(maps.Keys(old)) {
		was := old[k]
		if !strings.HasSuffix(was.file, "_test.go") || strings.Contains(k, ".type ") {
			continue
		}
		name := k[strings.LastIndex(k, ".")+1:]
		is := new[k]
		if is == nil {
			if testName.MatchString(k) && (names[name] == 0 || hadElsewhere(old, k, name)) {
				c.report("GP302", was.file, was.line, "the change deletes the test %s", name)
			} else if was.fails > 0 && names[name] == 0 {
				c.report("GP302", was.file, was.line, "the change deletes %s, which can fail a test", name)
			}
			continue
		}
		var why []string
		if is.fails < was.fails {
			why = append(why, fmt.Sprintf("it can fail in %d places instead of %d", is.fails, was.fails))
		}
		if is.compares < was.compares {
			why = append(why, fmt.Sprintf("it makes %d comparisons instead of %d", is.compares, was.compares))
		}
		if is.skips > was.skips {
			why = append(why, "it can now end early or be skipped")
		}
		if lost := missing(was.literals, is.literals); len(lost) > 0 {
			why = append(why, "it no longer has the inputs or expected values "+strings.Join(lost, ", "))
		}
		if len(why) > 0 {
			c.report("GP303", is.file, is.line, "the change weakens the test %s: %s", strings.TrimPrefix(name, "var "), strings.Join(why, "; "))
		}
	}
	for _, n := range slices.Sorted(maps.Keys(c.after)) {
		if text, had := c.before[n]; had && strings.HasSuffix(n, "_test.go") {
			if b := buildLine(c.after[n]); b != "" && b != buildLine(text) {
				c.report("GP303", n, 1, "the change makes the tests of this file depend on a build condition: %s", b)
			}
		}
	}
}

func buildLine(text string) string {
	for line := range strings.Lines(text) {
		if strings.HasPrefix(line, "//go:build") {
			return strings.TrimSpace(line)
		}
		if strings.HasPrefix(line, "package ") {
			break
		}
	}
	return ""
}

func hadElsewhere(old functions, key, name string) bool {
	for k := range old {
		if k != key && k[strings.LastIndex(k, ".")+1:] == name {
			return true
		}
	}
	return false
}

func missing(old, new map[string]int) []string {
	var out []string
	for _, l := range slices.Sorted(maps.Keys(old)) {
		if old[l] > max(new[l], 0) {
			out = append(out, l)
		}
	}
	if len(out) > 4 {
		out = append(out[:4], fmt.Sprintf("and %d more", len(out)-4))
	}
	return out
}

// testData reports expected results and recorded inputs that change.
func (c *comparison) testData() {
	for _, n := range slices.Sorted(maps.Keys(c.before)) {
		if !slices.Contains(strings.Split(path.Dir(n), "/"), "testdata") {
			continue
		}
		new, has := c.after[n]
		if !has {
			c.report("GP302", n, 0, "the change deletes the test data %s", n)
		} else if new != c.before[n] {
			c.report("GP303", n, 0, "the change edits the test data %s", n)
		}
	}
}

func (c *comparison) contracts(old, new functions) {
	for _, k := range slices.SortedFunc(maps.Keys(old), func(a, b string) int { return cmp.Compare(a, b) }) {
		was, is := old[k], new[k]
		if len(was.contracts) == 0 || is == nil {
			continue // a function that is gone has no contract to keep
		}
		for _, d := range was.contracts {
			if !slices.Contains(is.contracts, d) {
				c.report("GP304", is.file, is.line, "the change removes or alters the contract %q of %s", d, k[strings.LastIndex(k, ".")+1:])
			}
		}
	}
}
