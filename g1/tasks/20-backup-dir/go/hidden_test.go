package g1task

import (
	"errors"
	"io/fs"
	"path"
	"reflect"
	"sort"
	"testing"
)

type hiddenFakeFS struct {
	files map[string]string
	dirs  map[string]bool
}

func hiddenNewFS() *hiddenFakeFS {
	return &hiddenFakeFS{files: map[string]string{}, dirs: map[string]bool{}}
}

// file puts a file in the file system, creating its directories.
func (f *hiddenFakeFS) file(p string, content string) {
	for d := path.Dir(p); d != "."; d = path.Dir(d) {
		f.dirs[d] = true
	}
	f.files[p] = content
}

func hiddenNotFound(op, p string) error {
	return &fs.PathError{Op: op, Path: p, Err: fs.ErrNotExist}
}

func (f *hiddenFakeFS) List(dir string) ([]Entry, error) {
	if !f.dirs[dir] {
		return nil, hiddenNotFound("list", dir)
	}
	var out []Entry
	for p := range f.files {
		if path.Dir(p) == dir {
			out = append(out, Entry{Name: path.Base(p)})
		}
	}
	for p := range f.dirs {
		if path.Dir(p) == dir {
			out = append(out, Entry{Name: path.Base(p), IsDir: true})
		}
	}
	sort.Slice(out, func(i, j int) bool { return out[i].Name < out[j].Name })
	return out, nil
}

func (f *hiddenFakeFS) ReadString(p string) (string, error) {
	text, ok := f.files[p]
	if !ok {
		return "", hiddenNotFound("read", p)
	}
	return text, nil
}

func (f *hiddenFakeFS) WriteString(p string, content string) error {
	if d := path.Dir(p); d != "." && !f.dirs[d] {
		return hiddenNotFound("write", p)
	}
	f.files[p] = content
	return nil
}

func (f *hiddenFakeFS) MakeDir(p string) error {
	if _, isFile := f.files[p]; isFile || f.dirs[p] {
		return &fs.PathError{Op: "mkdir", Path: p, Err: fs.ErrExist}
	}
	if d := path.Dir(p); d != "." && !f.dirs[d] {
		return hiddenNotFound("mkdir", p)
	}
	f.dirs[p] = true
	return nil
}

func hiddenNames(t *testing.T, f *hiddenFakeFS, dir string) []string {
	t.Helper()
	entries, err := f.List(dir)
	if err != nil {
		t.Fatalf("listing %s: %v", dir, err)
	}
	var out []string
	for _, e := range entries {
		out = append(out, e.Name)
	}
	return out
}

func hiddenEqual(t *testing.T, what string, got, want any) {
	t.Helper()
	if !reflect.DeepEqual(got, want) {
		t.Errorf("%s = %#v, want %#v", what, got, want)
	}
}

func hiddenWantNotFound(t *testing.T, err error, p string) {
	t.Helper()
	var pe *fs.PathError
	if !errors.Is(err, fs.ErrNotExist) || !errors.As(err, &pe) || pe.Path != p {
		t.Errorf("error = %v, want not found: %s", err, p)
	}
}

func TestCopiesTextFiles(t *testing.T) {
	f := hiddenNewFS()
	f.file("docs/a.txt", "A")
	f.file("docs/b.md", "B")
	f.file("docs/c.txt", "C")
	f.file("docs/Z.TXT", "Z")
	f.file("docs/old.txt/inner.txt", "I")
	got, err := Backup(f, "docs", "docs-backup")
	if err != nil {
		t.Fatalf("Backup failed: %v", err)
	}
	hiddenEqual(t, "copied", got, []string{"a.txt", "c.txt"})
	hiddenEqual(t, "backup listing", hiddenNames(t, f, "docs-backup"), []string{"a.txt", "c.txt"})
	hiddenEqual(t, "a.txt", f.files["docs-backup/a.txt"], "A")
	hiddenEqual(t, "c.txt", f.files["docs-backup/c.txt"], "C")
}

func TestUsesAnExistingBackup(t *testing.T) {
	f := hiddenNewFS()
	f.file("src/a.txt", "new")
	f.file("bak/a.txt", "old")
	f.file("bak/keep.log", "kept")
	got, err := Backup(f, "src", "bak")
	if err != nil {
		t.Fatalf("Backup failed: %v", err)
	}
	hiddenEqual(t, "copied", got, []string{"a.txt"})
	hiddenEqual(t, "a.txt", f.files["bak/a.txt"], "new")
	hiddenEqual(t, "keep.log", f.files["bak/keep.log"], "kept")
}

func TestNestedPaths(t *testing.T) {
	f := hiddenNewFS()
	f.file("data/in/x.txt", "x")
	f.file("data/in/y.txt", "")
	f.file("data/in/y.txt.bak", "old y")
	got, err := Backup(f, "data/in", "data/out")
	if err != nil {
		t.Fatalf("Backup failed: %v", err)
	}
	hiddenEqual(t, "copied", got, []string{"x.txt", "y.txt"})
	hiddenEqual(t, "x.txt", f.files["data/out/x.txt"], "x")
	content, err := f.ReadString("data/out/y.txt")
	hiddenEqual(t, "y.txt", content+hiddenErrText(err), "")
}

func hiddenErrText(err error) string {
	if err == nil {
		return ""
	}
	return " error: " + err.Error()
}

func TestNothingToCopyStillCreatesTheBackup(t *testing.T) {
	f := hiddenNewFS()
	f.file("src/notes.md", "n")
	got, err := Backup(f, "src", "bak")
	if err != nil {
		t.Fatalf("Backup failed: %v", err)
	}
	if len(got) != 0 {
		t.Errorf("copied %v, want nothing", got)
	}
	if !f.dirs["bak"] {
		t.Errorf("bak was not created")
	}
}

func TestMissingSource(t *testing.T) {
	f := hiddenNewFS()
	_, err := Backup(f, "nope", "bak")
	hiddenWantNotFound(t, err, "nope")
	if f.dirs["bak"] {
		t.Errorf("bak was created")
	}
}

func TestBackupParentMissing(t *testing.T) {
	f := hiddenNewFS()
	f.file("src/a.txt", "A")
	_, err := Backup(f, "src", "missing/bak")
	hiddenWantNotFound(t, err, "missing/bak")
}
