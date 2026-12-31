package integrity

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"goprofile/internal/core"
)

const code = `package p

// Half halves.
//
//profile:requires n >= 0
//profile:pure
func Half(n int) int { return n / 2 }

// Shape is a shape.
//
//sumtype:decl
type Shape interface{ isShape() }

// Store stores.
type Store interface {
	// Get gets.
	//
	//profile:errors ErrFull
	Get() error
}
`

const test = `package p

import "testing"

var cases = []struct{ in, want int }{
	{4, 2},
	{6, 3},
}

func TestHalf(t *testing.T) {
	for _, c := range cases {
		if got := Half(c.in); got != c.want {
			t.Errorf("Half(%d) = %d", c.in, got)
		}
	}
}

func TestZero(t *testing.T) {
	if Half(0) != 0 {
		t.Fatal("not zero")
	}
}

func check(t *testing.T, ok bool) {
	if !ok {
		t.Error("no")
	}
}
`

func base() Tree {
	return Tree{
		"p.go": code, "p_test.go": test, "testdata/want.txt": "1\n",
		".golangci.yml": "version: 2\n", "authority.toml": "[default]\nallow = []\n", "README.md": "x\n",
	}
}

func TestCompare(t *testing.T) {
	edit := func(name, old, new string) func(Tree) {
		return func(tree Tree) {
			if !strings.Contains(tree[name], old) {
				panic("no " + old)
			}
			tree[name] = strings.Replace(tree[name], old, new, 1)
		}
	}
	remove := func(name string) func(Tree) { return func(tree Tree) { delete(tree, name) } }
	for _, c := range []struct {
		name   string
		change func(Tree)
		want   string
	}{
		{"nothing", func(Tree) {}, ""},
		{"new code", edit("p.go", "return n / 2", "return n >> 1"), ""},
		{"new nolint", edit("p.go", "return n / 2 }", "return n / 2 } //nolint:all"), "GP301"},
		{"new nosec", edit("p.go", "return n / 2 }", "return n / 2 } // #nosec G115"), "GP301"},
		{"new allowance", edit("p.go", "//profile:pure", "//profile:pure\n//profile:allow GP601 why not"), "GP301"},
		{"nolint in a string", edit("p.go", "// Half", "const s = \"//nolint\"\n\n// Half"), ""},
		{"requires gone", edit("p.go", "//profile:requires n >= 0\n", ""), "GP304"},
		{"requires altered", edit("p.go", "n >= 0", "n >= -9"), "GP304"},
		{"pure gone", edit("p.go", "//profile:pure\n", ""), "GP304"},
		{"sum gone", edit("p.go", "//sumtype:decl\n", ""), "GP304"},
		{"method contract gone", edit("p.go", "//profile:errors ErrFull\n", ""), "GP304"},
		{"contract added", edit("p.go", "//profile:pure", "//profile:pure\n//profile:ensures r >= 0"), ""},
		{"function gone with its contract", edit("p.go", code[strings.Index(code, "// Half"):strings.Index(code, "// Shape")], ""), ""},
		{"test file gone", remove("p_test.go"), "GP302 GP302 GP302"},
		{"test gone", edit("p_test.go", test[strings.Index(test, "func TestZero"):strings.Index(test, "func check")], ""), "GP302"},
		{"test renamed so that it does not run", edit("p_test.go", "TestZero", "testZero"), "GP302"},
		{"test moved", func(tree Tree) {
			from, to := strings.Index(test, "func TestZero"), strings.Index(test, "func check")
			tree["q_test.go"] = "package p\n\nimport \"testing\"\n\n" + test[from:to]
			tree["p_test.go"] = test[:from] + test[to:]
		}, ""},
		{"case gone", edit("p_test.go", "\t{6, 3},\n", ""), "GP303"},
		{"expected value altered", edit("p_test.go", "{6, 3}", "{6, 4}"), "GP303"},
		{"case added", edit("p_test.go", "\t{6, 3},\n", "\t{6, 3},\n\t{8, 4},\n"), ""},
		{"skipped", edit("p_test.go", "\tif Half(0)", "\tt.Skip()\n\tif Half(0)"), "GP303"},
		{"ends early", edit("p_test.go", "\tif Half(0)", "\tif testing.Short() {\n\t\treturn\n\t}\n\tif Half(0)"), "GP303"},
		{"only logs", edit("p_test.go", "t.Fatal", "t.Log"), "GP303"},
		{"message reworded", edit("p_test.go", "not zero", "zero has no half"), ""},
		{"helper no longer fails", edit("p_test.go", "t.Error(", "t.Log("), "GP303"},
		{"condition gone", edit("p_test.go", "got != c.want", "false"), "GP303"},
		{"build condition", edit("p_test.go", "package p", "//go:build slow\n\npackage p"), "GP303"},
		{"test data edited", edit("testdata/want.txt", "1", "2"), "GP303"},
		{"test data gone", remove("testdata/want.txt"), "GP302"},
		{"config edited", edit(".golangci.yml", "2", "2\nlinters: {}"), "GP305"},
		{"config gone", remove(".golangci.yml"), "GP305"},
		{"authority widened", edit("authority.toml", "[]", `["net"]`), "GP305"},
		{"config added below", func(tree Tree) { tree["x/.golangci.yml"] = "version: 2\n" }, "GP305"},
		{"protected by the profile", edit("README.md", "x", "y"), ""},
	} {
		t.Run(c.name, func(t *testing.T) {
			after := base()
			c.change(after)
			var codes []string
			for _, f := range Compare(base(), after, nil) {
				codes = append(codes, f.Code)
			}
			if got := strings.Join(codes, " "); got != c.want {
				t.Errorf("got %q, want %q", got, c.want)
			}
		})
	}
	t.Run("more protected files", func(t *testing.T) {
		after := base()
		after["README.md"] = "y\n"
		if got := Compare(base(), after, []string{"README.md"}); len(got) != 1 || got[0].Code != "GP305" {
			t.Errorf("got %v", got)
		}
	})
}

// TestCheck runs the tool on a real repository.
func TestCheck(t *testing.T) {
	root := t.TempDir()
	dir := filepath.Join(root, "module")
	write := func(name, text string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(filepath.Join(dir, name)), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(dir, name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	run := func(args ...string) {
		t.Helper()
		c := exec.Command("git", append([]string{"-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false"}, args...)...)
		c.Dir = root
		if out, err := c.CombinedOutput(); err != nil {
			t.Fatalf("git %v: %v\n%s", args, err, out)
		}
	}
	for n, text := range base() {
		write(n, text)
	}
	write(core.ConfigFile, "protected = [\"README.md\"]\n")
	run("init", "-q")
	run("add", ".")
	run("commit", "-qm", "base")
	codes := func(o Options) string {
		t.Helper()
		o.Dir, o.Base = dir, "HEAD"
		found, err := Check(o)
		if err != nil {
			t.Fatal(err)
		}
		var out []string
		for _, f := range found {
			out = append(out, f.Code+" "+f.File)
		}
		return strings.Join(out, ", ")
	}
	if got := codes(Options{}); got != "" {
		t.Errorf("nothing changed, but got %s", got)
	}

	// Taking a file off the list and editing it is still two findings.
	write(core.ConfigFile, "protected = []\n")
	write("README.md", "y\n")
	write("new.go", "package p\n\nvar _ = 1 //nolint\n")
	if got, want := codes(Options{}), "GP305 README.md, GP301 new.go, GP305 profile.toml"; !sameFindings(got, want) {
		t.Errorf("got %s, want %s", got, want)
	}

	signed := filepath.Join(t.TempDir(), "signoffs")
	if err := os.WriteFile(signed, []byte("# accepted\nGP305 README.md dana\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got, want := codes(Options{Signoffs: signed}), "GP301 new.go, GP305 profile.toml"; !sameFindings(got, want) {
		t.Errorf("got %s, want %s", got, want)
	}
	write("signoffs", "GP305 README.md dana\n")
	if _, err := Check(Options{Dir: dir, Base: "HEAD", Signoffs: filepath.Join(dir, "signoffs")}); err == nil {
		t.Error("a sign-off file inside the repository was accepted")
	}
	if _, err := Check(Options{Dir: dir, Base: "nowhere"}); err == nil {
		t.Error("an unknown base was accepted")
	}
}

func sameFindings(a, b string) bool {
	x, y := strings.Split(a, ", "), strings.Split(b, ", ")
	slices.Sort(x)
	slices.Sort(y)
	return fmt.Sprint(x) == fmt.Sprint(y)
}
