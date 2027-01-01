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

// command runs a command on an input with usage and a tax, once change has had
// its way with it. It returns the input's directory and what is printed.
func command(t *testing.T, change func(dir string), name string, args ...string) (dir, stdout, stderr string) {
	t.Helper()
	dir = t.TempDir()
	put(t, dir, "catalog.txt", `meter id=api name="API calls" unit=call
plan id=pro name=Pro fee=31.00
charge plan=pro meter=api model=flat rate=0.01
tax region=ON name=HST rate=10
`)
	put(t, dir, "accounts.txt", `account id=acme name=Acme region=ON
account id=beta name=Beta region=ON
subscribe account=acme on=2026-01-01 plan=pro
`)
	put(t, dir, "usage/01.txt", "use id=1 account=acme meter=api on=2026-01-05 qty=400")
	change(dir)
	var out, errs strings.Builder
	status := Run(t.Context(), world.Disk{}, append([]string{name, dir}, args...), &out, &errs)
	if (status == 0) != (errs.String() == "") {
		t.Errorf("%s: status %d with %q", name, status, errs.String())
	}
	return dir, out.String(), errs.String()
}

func put(t *testing.T, dir, name, text string) {
	t.Helper()
	path := filepath.Join(dir, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

func read(t *testing.T, dir, name string) string {
	t.Helper()
	text, err := os.ReadFile(filepath.Join(dir, name))
	if err != nil {
		t.Fatal(err)
	}
	return string(text)
}

func unchanged(string) {}

func TestBillPrintsTheSums(t *testing.T) {
	dir, stdout, _ := command(t, unchanged, "bill", "2026-01")
	const sums = `period 2026-01
invoices 1
subtotal 35.00
discounts 0.00
tax 3.50
total 38.50
credit 0.00
due 38.50
unrated 0
`
	if stdout != sums {
		t.Errorf("got\n%s\nwant\n%s", stdout, sums)
	}
	if got := read(t, dir, "out/2026-01/invoices.txt"); !strings.HasPrefix(got, "INVOICE 2026-01/0001\n") {
		t.Errorf("the invoices are %q", got)
	}
	const journal = `2026-01/0001 acme
  debit receivable 38.50
  credit revenue-fees 31.00
  credit revenue-usage 4.00
  credit tax-ON 3.50
`
	if got := read(t, dir, "out/2026-01/journal.txt"); got != journal {
		t.Errorf("the journal is %q", got)
	}
}

func TestAMonthWithoutInvoicesHasEmptyFiles(t *testing.T) {
	dir, _, _ := command(t, unchanged, "bill", "2025-12")
	for _, name := range []string{"invoices.txt", "journal.txt"} {
		if got := read(t, dir, "out/2025-12/"+name); got != "" {
			t.Errorf("%s holds %q", name, got)
		}
	}
}

func TestTables(t *testing.T) {
	_, tax, _ := command(t, unchanged, "report", "2026-01", "tax", "--format", "csv")
	if tax != "region,name,rate,taxable,exempt,tax\nON,HST,10.00%,35.00,0.00,3.50\n" {
		t.Errorf("got %q", tax)
	}
	_, history, _ := command(t, unchanged, "history", "2026-01", "beta")
	if history != "account  beta (Beta)\n\ndate  event  detail  amount  balance\n" {
		t.Errorf("got %q", history)
	}
	if _, rows, stderr := command(t, unchanged, "compare", "2026-01", "acme"); !strings.HasPrefix(rows, "line") {
		t.Errorf("got %q, %q", rows, stderr)
	}
}

func TestFailures(t *testing.T) {
	tests := []struct {
		name, id string
		want     string
	}{
		{"invoice", "nobody", "error: no such account: nobody\n"},
		{"explain", "beta", "error: no invoice for beta in 2026-01\n"},
		{"compare", "beta", "error: no invoice for beta in 2026-01\n"},
	}
	for _, tt := range tests {
		if _, stdout, got := command(t, unchanged, tt.name, "2026-01", tt.id); got != tt.want || stdout != "" {
			t.Errorf("%s: got %q, %q", tt.name, stdout, got)
		}
	}
	_, stdout, got := command(t, func(dir string) { put(t, dir, "usage/02.txt", "\nuse id=2") }, "check")
	if stdout != "usage/02.txt:2: missing field: account\n" || got != "error: 1 problem in the input\n" {
		t.Errorf("got %q, %q", stdout, got)
	}
	_, _, got = command(t, func(dir string) { put(t, dir, "out", "") }, "bill", "2026-01")
	if got != "error: cannot write out/2026-01/invoices.txt\n" {
		t.Errorf("got %q", got)
	}
}

func TestLettersGoToTheLateAccounts(t *testing.T) {
	_, got, _ := command(t, func(dir string) {
		put(t, dir, "accounts.txt", `account id=beta name="Beta  Ltd" region=ZZ terms=27
account id=core name=Core region=ZZ
extra account=beta on=2026-01-01 amount=5.00 text=Setup
extra account=beta on=2026-02-01 amount=7.00 text=Setup
extra account=core on=2026-02-01 amount=5.00 text=Setup
`)
		put(t, dir, "usage/01.txt", "")
	}, "remind", "2026-02")
	const want = `To: beta (Beta  Ltd)
Date: 2026-03-01

Dear Beta Ltd, 5.00 of your account is past the day it was
payable. If you have paid in the last few days, please
ignore this letter.

invoice       payable     days late  open
2026-01/0001  2026-02-28          1  5.00
total         -                   -  5.00
`
	if got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}
