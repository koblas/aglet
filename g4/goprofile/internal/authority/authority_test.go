package authority

import (
	"bytes"
	"os"
	"os/exec"
	"testing"
)

// TestListIsCurrent makes the list of the standard library again. It belongs
// to one version of Go, so a new version needs a new list.
func TestListIsCurrent(t *testing.T) {
	if testing.Short() {
		t.Skip("this analyzes the whole standard library")
	}
	want, err := os.ReadFile("std.txt")
	if err != nil {
		t.Fatal(err)
	}
	got, err := exec.Command("go", "run", "./gen").Output()
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Error("std.txt is out of date: go run ./internal/authority/gen > std.txt.new, and move that to internal/authority/std.txt")
	}
}
