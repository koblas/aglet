package app

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"tariff/internal/world"
)

func input(t *testing.T, accounts string) string {
	t.Helper()
	dir := t.TempDir()
	for name, text := range map[string]string{
		"catalog.txt":  "plan id=p name=P fee=10.00\n",
		"accounts.txt": accounts,
		"usage/a.txt":  "",
	} {
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	return dir
}

const oneAccount = "account id=a name=A region=ON\nsubscribe account=a on=2026-01-01 plan=p\n"

func TestRun(t *testing.T) {
	good := input(t, oneAccount)
	bad := input(t, "account\nalert\n")
	tests := []struct {
		name           string
		args           []string
		status         int
		stdout, stderr string
	}{
		{"arguments", nil, 1, "", "error: no command\n"},
		{"missing input", []string{"check", filepath.Join(good, "nowhere")}, 1, "", "error: cannot read catalog.txt\n"},
		{"problems before the account", []string{"invoice", bad, "2026-01", "x"}, 1,
			"accounts.txt:1: missing field: id\naccounts.txt:2: missing field: id\n", "error: 2 problems in the input\n"},
		{"no account", []string{"history", good, "2026-01", "A b"}, 1, "", "error: no such account: A b\n"},
		{"no invoice", []string{"invoice", good, "2025-12", "a"}, 1, "", "error: no invoice for a in 2025-12\n"},
		{"history", []string{"history", good, "2025-12", "a", "--format", "csv"}, 0,
			"date,event,detail,amount,balance\n2026-01-01,subscribe,\"p, 1 seat\",,0.00\n", ""},
		{"verbose", []string{"remind", good, "2026-01", "--verbose"}, 0, "no reminders\n", "reading usage/a.txt\n"},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			var stdout, stderr strings.Builder
			status := Run(t.Context(), world.Disk{}, tt.args, &stdout, &stderr)
			if status != tt.status || stdout.String() != tt.stdout || stderr.String() != tt.stderr {
				t.Errorf("got status %d, output %q, errors %q", status, stdout.String(), stderr.String())
			}
		})
	}
}

func TestBillWritesBothFiles(t *testing.T) {
	dir := input(t, oneAccount)
	var stdout, stderr strings.Builder
	if status := Run(t.Context(), world.Disk{}, []string{"bill", dir, "2026-01"}, &stdout, &stderr); status != 0 {
		t.Fatal(stderr.String())
	}
	got, err := os.ReadFile(filepath.Join(dir, "out", "2026-01", "journal.txt"))
	if want := "2026-01/0001 a\n  debit receivable 10.00\n  credit revenue-fees 10.00\n"; err != nil || string(got) != want {
		t.Errorf("the journal is %q, %v", got, err)
	}
	if _, err := os.Stat(filepath.Join(dir, "out", "2026-01", "invoices.txt")); err != nil {
		t.Error(err)
	}
}

type brokenWriter struct{}

func (brokenWriter) Write([]byte) (int, error) { return 0, errors.New("broken pipe") }

func TestOutputThatCannotBeWrittenFails(t *testing.T) {
	var stderr strings.Builder
	if status := Run(t.Context(), world.Disk{}, []string{"check", input(t, oneAccount)}, brokenWriter{}, &stderr); status != 1 {
		t.Errorf("got status %d", status)
	}
}
