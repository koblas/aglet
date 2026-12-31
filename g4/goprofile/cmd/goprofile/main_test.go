package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"

	"goprofile/internal/core"
	"goprofile/internal/flow"
)

var wantComment = regexp.MustCompile(`// want((?: GP\d+)+)`)

// expected reads what a test module says that a tool finds: the codes in the
// want comments of its lines, and the lines of want.txt, each with a place, a
// code and part of the message.
func expected(t *testing.T, dir string) (byLine []string, byText []string) {
	t.Helper()
	err := filepath.WalkDir(dir, func(name string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(name, ".go") {
			return err
		}
		text, err := os.ReadFile(name)
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(dir, name)
		if err != nil {
			return err
		}
		line := 0
		for l := range strings.Lines(string(text)) {
			line++
			if m := wantComment.FindStringSubmatch(l); m != nil {
				for code := range strings.FieldsSeq(m[1]) {
					byLine = append(byLine, fmt.Sprintf("%s:%d %s", rel, line, code))
				}
			}
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	text, err := os.ReadFile(filepath.Join(dir, "want.txt"))
	if err != nil && !os.IsNotExist(err) {
		t.Fatal(err)
	}
	for l := range strings.Lines(string(text)) {
		byText = append(byText, strings.TrimSpace(l))
	}
	return byLine, byText
}

// TestTools runs each tool on the module in testdata that has its name. Each
// module holds code that the tool must report and code that it must not.
func TestTools(t *testing.T) {
	for _, tool := range tools {
		t.Run(tool.name, func(t *testing.T) {
			dir := filepath.Join("testdata", tool.name)
			p, err := core.Load(dir)
			if err != nil {
				t.Fatal(err)
			}
			if err := tool.run(p, flow.Analyze(p)); err != nil {
				t.Fatal(err)
			}
			byLine, byText := expected(t, dir)
			for _, f := range p.Findings() {
				if i := slices.Index(byLine, fmt.Sprintf("%s:%d %s", f.File, f.Line, f.Code)); i >= 0 {
					byLine = slices.Delete(byLine, i, i+1)
					continue
				}
				i := slices.IndexFunc(byText, func(w string) bool {
					words := strings.SplitN(w, " ", 3)
					place := f.File
					if f.Line > 0 {
						place = fmt.Sprintf("%s:%d", f.File, f.Line)
					}
					return words[0] == place && words[1] == f.Code && strings.Contains(f.Message, words[2])
				})
				if i < 0 {
					t.Errorf("not expected: %s", f)
					continue
				}
				byText = slices.Delete(byText, i, i+1)
			}
			for _, w := range append(byLine, byText...) {
				t.Errorf("not reported: %s", w)
			}
		})
	}
}

// TestGenerated runs the tests that are generated from contracts, for a
// package that keeps them and one that does not.
func TestGenerated(t *testing.T) {
	dir := filepath.Join("testdata", "generated")
	var out strings.Builder
	if err := run([]string{"test", "-C", dir, "-v", "./good"}, &out); err != nil {
		t.Errorf("%v\n%s", err, out.String())
	}
	for _, want := range []string{
		"no generated test for example/good.First: it is generic",
		"no generated test for example/good.Write: no value can be made for parameter h",
		"--- PASS: TestHalf", "--- PASS: TestProfile_Half", "--- PASS: TestProfile_Largest", "--- PASS: TestProfile_Number",
		"--- PASS: TestProfile_Check", "--- PASS: TestProfile_Area", "--- PASS: TestProfile_Counter_Add",
		"--- PASS: TestProfile_Grow", "--- PASS: TestProfile_Call", "--- PASS: FuzzProfile_Half",
	} {
		if !strings.Contains(out.String(), want) {
			t.Errorf("no %q in\n%s", want, out.String())
		}
	}

	out.Reset()
	if err := run([]string{"test", "-C", dir, "./bad"}, &out); !errors.Is(err, errFindings) {
		t.Errorf("got %v, want %v", err, errFindings)
	}
	for _, want := range []string{
		"--- FAIL: TestProfile_Abs", "bad/bad.go:17: Abs broke its contract: ensures r >= 0", "input: -2147483648",
		"--- FAIL: TestProfile_Double", "bad/bad.go:29: half was called against its contract: requires n%2 == 0",
		"--- FAIL: TestProfile_Undeclared", "Undeclared broke its contract: errors errKnown, but it returned x: other",
	} {
		if !strings.Contains(out.String(), want) {
			t.Errorf("no %q in\n%s", want, out.String())
		}
	}
	if strings.Contains(out.String(), "--- FAIL: TestProfile_half") {
		t.Error("half does nothing wrong")
	}
}

// TestCommands runs the other commands.
func TestCommands(t *testing.T) {
	var out strings.Builder
	dir := filepath.Join("testdata", "tasks")
	if err := run([]string{"check", "-json", "-only", "tasks", dir}, &out); !errors.Is(err, errFindings) {
		t.Errorf("got %v, want %v", err, errFindings)
	}
	first, _, _ := strings.Cut(out.String(), "\n")
	var f core.Finding
	if err := json.Unmarshal([]byte(first), &f); err != nil || f.Code != "GP401" || f.File != "lib/lib.go" || f.Line == 0 {
		t.Errorf("got %q: %v", first, err)
	}
	out.Reset()
	if err := run([]string{"check", "-only", "sums", filepath.Join("testdata", "boundary")}, &out); err != nil || out.Len() > 0 {
		t.Errorf("got %v, %q", err, out.String())
	}
	for _, args := range [][]string{{}, {"nothing"}, {"check", "-only", "x"}, {"integrity"}, {"generate"}, {"explain", "GP999"}, {"check", "testdata/none"}} {
		if err := run(args, &out); err == nil || errors.Is(err, errFindings) {
			t.Errorf("%q gave %v", args, err)
		}
	}
}

// TestAllow runs everything on a module with allow comments that are wrong.
func TestAllow(t *testing.T) {
	var out strings.Builder
	if err := run([]string{"check", filepath.Join("testdata", "tasks")}, &out); !errors.Is(err, errFindings) {
		t.Errorf("got %v, want %v", err, errFindings)
	}
	for _, want := range []string{"this allow comment has no GP401 to allow", "an allow comment needs a code and a reason", "unknown comment //profile:pur"} {
		if strings.Count(out.String(), want) != 1 {
			t.Errorf("not once %q in\n%s", want, out.String())
		}
	}
}

// TestExplain checks that every code in the source has an explanation.
func TestExplain(t *testing.T) {
	codes := make(map[string]bool)
	err := filepath.WalkDir(filepath.Join("..", "..", "internal"), func(name string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() || !strings.HasSuffix(name, ".go") {
			return err
		}
		text, err := os.ReadFile(name)
		for _, c := range regexp.MustCompile(`"GP\d+"`).FindAllString(string(text), -1) {
			codes[strings.Trim(c, `"`)] = true
		}
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(codes) < 20 {
		t.Errorf("only %d codes", len(codes))
	}
	for c := range codes {
		var out strings.Builder
		if err := run([]string{"explain", c}, &out); err != nil || !strings.Contains(out.String(), c) {
			t.Errorf("%s: %v", c, err)
		}
	}
}
