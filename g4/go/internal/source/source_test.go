package source

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/world"
)

func write(t *testing.T, dir, name, text string) {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestUsageFiles(t *testing.T) {
	dir := t.TempDir()
	if names, err := UsageFiles(os.DirFS(dir)); err != nil || len(names) != 0 {
		t.Errorf("without a directory: %v, %v", names, err)
	}
	for _, name := range []string{"b.txt", "C.txt", "10.txt", "9.txt", "notes.md", "x.txt.bak", "dir.txt/in.txt", "sub/c.txt"} {
		write(t, dir, "usage/"+name, "")
	}
	names, err := UsageFiles(os.DirFS(dir))
	want := []string{"usage/10.txt", "usage/9.txt", "usage/C.txt", "usage/b.txt", "usage/dir.txt"}
	if err != nil || !slices.Equal(names, want) {
		t.Errorf("got %v, %v, want %v", names, err, want)
	}
}

func TestUsageIsNotADirectory(t *testing.T) {
	dir := t.TempDir()
	write(t, dir, "usage", "")
	if _, err := UsageFiles(os.DirFS(dir)); err == nil || err.Error() != "cannot read usage" {
		t.Errorf("got %v", err)
	}
}

func TestReadEach(t *testing.T) {
	dir := t.TempDir()
	var names []string
	for _, name := range []string{"a", "b", "c", "d", "e"} {
		write(t, dir, name, "text of "+name)
		names = append(names, name)
	}
	for _, jobs := range []int{1, 3, 64} {
		var running, most atomic.Int64
		got, err := ReadEach(t.Context(), os.DirFS(dir), names, jobs, func(_ int, text string) string {
			now := running.Add(1)
			defer running.Add(-1)
			for seen := most.Load(); now > seen && !most.CompareAndSwap(seen, now); seen = most.Load() {
			}
			return strings.TrimPrefix(text, "text of ")
		})
		if err != nil || !slices.Equal(got, names) {
			t.Errorf("jobs %d: got %v, %v", jobs, got, err)
		}
		if int(most.Load()) > jobs {
			t.Errorf("jobs %d: %d ran at once", jobs, most.Load())
		}
	}
}

func TestReadEachNamesTheFirstFailure(t *testing.T) {
	dir := t.TempDir()
	write(t, dir, "good", "")
	var parsed atomic.Int64
	_, err := ReadEach(t.Context(), os.DirFS(dir), []string{"gone-1", "good", "gone-2"}, 2, func(int, string) int {
		parsed.Add(1)
		return 0
	})
	if err == nil || err.Error() != "cannot read gone-1" || !errors.Is(err, os.ErrNotExist) {
		t.Errorf("got %v", err)
	}
	if parsed.Load() != 1 {
		t.Error("a failure stopped the work on another file")
	}
}

func TestWriteOutput(t *testing.T) {
	period, _ := calendar.ParsePeriod("2026-03")
	files := []File{{Name: "invoices.txt", Text: "new\n"}, {Name: "journal.txt"}}

	dir := t.TempDir()
	write(t, dir, "out/2026-03/invoices.txt", "old and longer\n")
	if err := WriteOutput(world.Disk{}.Open(dir), period, files); err != nil {
		t.Fatal(err)
	}
	for _, f := range files {
		if got, err := os.ReadFile(filepath.Join(dir, "out/2026-03", f.Name)); err != nil || string(got) != f.Text {
			t.Errorf("%s holds %q, %v", f.Name, got, err)
		}
	}

	noDir := t.TempDir()
	write(t, noDir, "out", "a file")
	if err := WriteOutput(world.Disk{}.Open(noDir), period, files); err == nil || err.Error() != "cannot write out/2026-03/invoices.txt" {
		t.Errorf("got %v", err)
	}

	noFile := t.TempDir()
	write(t, noFile, "out/2026-03/journal.txt/x", "")
	if err := WriteOutput(world.Disk{}.Open(noFile), period, files); err == nil || err.Error() != "cannot write out/2026-03/journal.txt" {
		t.Errorf("got %v", err)
	}
}

func TestRead(t *testing.T) {
	dir := t.TempDir()
	write(t, dir, "catalog.txt", "# empty")
	write(t, dir, "usage/old.txt/c.txt", "")
	if got, err := Read(os.DirFS(dir), "catalog.txt"); err != nil || got != "# empty" {
		t.Errorf("got %q, %v", got, err)
	}
	for _, name := range []string{"accounts.txt", "usage/old.txt"} {
		if _, err := Read(os.DirFS(dir), name); err == nil || err.Error() != "cannot read "+name {
			t.Errorf("%s: got %v", name, err)
		}
	}
}
