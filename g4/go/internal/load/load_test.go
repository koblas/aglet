package load_test

import (
	"errors"
	"slices"
	"strings"
	"sync"
	"testing"
	"testing/fstest"

	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/datatest"
	"tariff/internal/load"
	"tariff/internal/problem"
)

const (
	goodCatalog = `meter id=api name=API unit=call
plan id=pro name=Pro fee=10.00
charge plan=pro meter=api model=flat rate=1
coupon id=half kind=percent value=50
`
	goodAccounts = "account id=b name=B region=ON\naccount id=a name=A region=ON\n"
)

func ignore(string) {}

// problemsOf returns the problems that loading an input gives, as printed.
func problemsOf(t *testing.T, catalog, accounts, usage string) []string {
	t.Helper()
	_, _, err := load.Load(t.Context(), datatest.Files(catalog, accounts, usage), 1, ignore)
	var list *problem.ListError
	if err != nil && !errors.As(err, &list) {
		t.Fatal(err)
	}
	var texts []string
	if list != nil {
		for _, p := range list.Problems {
			texts = append(texts, p.String())
		}
	}
	return texts
}

func TestStages(t *testing.T) {
	tests := []struct {
		name                     string
		catalog, accounts, usage string
		want                     []string
	}{
		{
			name:    "a stage hides the ones after it",
			catalog: goodCatalog + "plan\n", accounts: "cancel account=x on=2026-01-01\n",
			want: []string{"catalog.txt:5: missing field: id"},
		},
		{
			name:    "skipped lines count",
			catalog: "\n  \n# note\nmetre\n",
			want:    []string{"catalog.txt:4: unknown record kind: metre"},
		},
		{
			name:     "a file lists its problems, and a duplicate waits for the next stage",
			catalog:  "plan id=pro\nplan id=pro name=Pro fee=1.00\nplan id=pro name=Pro fee=1.00\n",
			accounts: "cancel account=nobody on=2026-01-01\nmeter id=1\n",
			usage:    "use\n\nmeter id=1\n",
			want: []string{
				"catalog.txt:1: missing field: name", "accounts.txt:2: unknown record kind: meter",
				"usage/a.txt:1: missing field: id", "usage/a.txt:3: unknown record kind: meter",
			},
		},
		{
			name:     "keys and references of every file",
			catalog:  goodCatalog + "plan id=pro name=Pro fee=1.00\ncharge plan=x meter=y model=flat rate=1\n",
			accounts: goodAccounts + "redeem account=a on=2026-01-01 coupon=none\n",
			usage:    "use id=2 account=a meter=none on=2026-01-01 qty=5\n",
			want: []string{
				"catalog.txt:5: duplicate plan: pro", "catalog.txt:6: no such plan: x",
				"accounts.txt:3: no such coupon: none", "usage/a.txt:1: no such meter: none",
			},
		},
		{
			name:    "a change needs a subscription, and a failed event changes nothing",
			catalog: goodCatalog,
			accounts: goodAccounts + `change account=a on=2026-01-01 seats=2
subscribe account=a on=2026-01-02 plan=pro
subscribe account=a on=2026-01-03 plan=pro
cancel account=a on=2026-01-04
cancel account=a on=2026-01-05
`,
			want: []string{
				"accounts.txt:3: not subscribed", "accounts.txt:5: already subscribed", "accounts.txt:7: not subscribed",
			},
		},
		{
			name:    "a duplicate comes before a reference",
			catalog: "charge plan=p meter=m model=flat rate=1\ncharge plan=p meter=m model=flat rate=2\n",
			want:    []string{"catalog.txt:1: no such plan: p", "catalog.txt:2: duplicate charge: p/m"},
		},
		{
			name:    "one id for a meter and a plan, defined after use",
			catalog: "charge plan=x meter=x model=flat rate=1\nplan id=x name=X fee=1.00\nmeter id=x name=X unit=u\n",
		},
		{
			name:    "a repeat has the reference problem of the first",
			catalog: goodCatalog, accounts: goodAccounts,
			usage: "use id=1 account=c meter=api on=2026-01-01 qty=1\n" +
				"use id=1 account=c meter=api on=2026-01-01 qty=1\n" +
				"use id=1 account=c meter=api on=2026-01-01 qty=2\n",
			want: []string{
				"usage/a.txt:1: no such account: c", "usage/a.txt:2: no such account: c",
				"usage/a.txt:3: usage 1 reused with other values",
			},
		},
		{
			name:    "events are checked by date and printed by line",
			catalog: goodCatalog,
			accounts: goodAccounts + `cancel account=a on=2026-03-01
cancel account=a on=2026-02-01
subscribe account=a on=2026-01-01 plan=pro
subscribe account=a on=2026-01-01 plan=pro
redeem account=a on=2026-01-01 coupon=half
redeem account=b on=2026-01-01 coupon=half
redeem account=a on=2025-01-01 coupon=half
`,
			want: []string{
				"accounts.txt:3: not subscribed", "accounts.txt:6: already subscribed",
				"accounts.txt:7: coupon already redeemed: half",
			},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := problemsOf(t, tt.catalog, tt.accounts, tt.usage); !slices.Equal(got, tt.want) {
				t.Errorf("got\n%s\nwant\n%s", strings.Join(got, "\n"), strings.Join(tt.want, "\n"))
			}
		})
	}
}

func TestCountsAndProgress(t *testing.T) {
	files := datatest.Files(goodCatalog, goodAccounts+"extra account=a on=2026-01-01 amount=1.00 text=T\n",
		"use id=1 account=a meter=api on=2026-01-02 qty=1")
	files["usage/b.txt"] = files["usage/a.txt"]
	var mu sync.Mutex
	var seen []string
	data, counts, err := load.Load(t.Context(), files, 8, func(file string) {
		mu.Lock()
		defer mu.Unlock()
		seen = append(seen, file)
	})
	if err != nil {
		t.Fatal(err)
	}
	want := load.Counts{
		Catalog:  catalog.Size{Meters: 1, Plans: 1, Charges: 1, Coupons: 1},
		Accounts: 2, Events: 1, Files: 2, Records: 2, Repeats: 1,
	}
	if counts != want {
		t.Errorf("got %+v, want %+v", counts, want)
	}
	slices.Sort(seen)
	if !slices.Equal(seen, []string{"usage/a.txt", "usage/b.txt"}) {
		t.Errorf("progress names %v", seen)
	}
	if data.Accounts[0].ID != "a" {
		t.Error("the accounts are not by id")
	}
}

func TestUnreadableFileComesBeforeProblems(t *testing.T) {
	files := datatest.Files("nonsense=", "", "")
	delete(files, "accounts.txt")
	_, _, err := load.Load(t.Context(), files, 1, ignore)
	if err == nil || err.Error() != "cannot read accounts.txt" {
		t.Errorf("got %v", err)
	}
}

func TestUsageIsReusedAcrossFiles(t *testing.T) {
	files := datatest.Files(goodCatalog, goodAccounts, "use id=1 account=a meter=api on=2026-01-01 qty=5")
	files["usage/b.txt"] = &fstest.MapFile{Data: []byte("use id=1 account=apex meter=none on=2026-01-01 qty=5")}
	_, _, err := load.Load(t.Context(), files, 2, ignore)
	var list *problem.ListError
	if !errors.As(err, &list) || len(list.Problems) != 1 || list.Problems[0].String() != "usage/b.txt:1: usage 1 reused with other values" {
		t.Errorf("got %v", err)
	}
}

func TestCountsIncludeRepeatsOfOneFile(t *testing.T) {
	const line = "use id=1 account=a meter=api on=2026-01-01 qty=5"
	files := datatest.Files(goodCatalog+"tax region=ON name=HST rate=13\n", goodAccounts, line+"\n\n"+line+"\n")
	files["usage/b.txt"] = &fstest.MapFile{Data: []byte(line)}
	_, got, err := load.Load(t.Context(), files, 4, ignore)
	want := load.Counts{
		Catalog:  catalog.Size{Meters: 1, Plans: 1, Charges: 1, Coupons: 1, Taxes: 1},
		Accounts: 2, Files: 2, Records: 3, Repeats: 2,
	}
	if err != nil || got != want {
		t.Errorf("got %+v, %v, want %+v", got, err, want)
	}
}

func TestEventsGoByDateThenFile(t *testing.T) {
	data := datatest.Load(t, goodCatalog, `cancel account=b on=2026-03-01
payment account=b on=2026-01-01 amount=1.00
subscribe account=b on=2025-12-01 plan=pro
account id=b name=B region=ON
payment account=b on=2026-01-01 amount=2.00
account id=a name=A region=ON
`, "")
	var got []account.Action
	for _, event := range data.Events["b"] {
		got = append(got, event.Action)
	}
	want := []account.Action{account.Subscribe{Plan: "pro", Seats: 1}, account.Payment{Amount: 100}, account.Payment{Amount: 200}, account.Cancel{}}
	if !slices.Equal(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	if len(data.Events["a"]) != 0 {
		t.Errorf("a has the events %v", data.Events["a"])
	}
}
