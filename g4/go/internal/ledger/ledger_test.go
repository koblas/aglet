package ledger_test

import (
	"fmt"
	"slices"
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/ledger"
)

func TestReplay(t *testing.T) {
	data := datatest.Load(t, "meter id=m name=M unit=u\n", `account id=b name=B region=ON
account id=a name=A region=ON
account id=a-1 name=A1 region=ON
extra account=b on=2026-01-05 amount=10.00 text=X
extra account=b on=2026-03-05 amount=10.00 text=X
extra account=a on=2026-03-05 amount=1.00 text=X
credit account=b on=2025-12-01 amount=12.00
credit account=b on=2026-03-31 amount=3.00
credit account=b on=2026-04-01 amount=100.00
`, "use id=1 account=a-1 meter=m on=2026-03-31 qty=1\nuse id=2 account=a-1 meter=m on=2026-04-01 qty=1\n")
	march, _ := calendar.ParsePeriod("2026-03")
	books := ledger.Replay(data, march)

	var got []string
	for _, inv := range slices.Concat(books.History("a"), books.History("a-1"), books.History("b")) {
		got = append(got, fmt.Sprintf("%s %s credit %s due %s", inv.Number(), inv.Account.ID, inv.Credit, inv.Due))
	}
	want := []string{
		"2026-03/0001 a credit 0.00 due 1.00",
		"2026-01/0001 b credit 10.00 due 0.00",
		"2026-03/0002 b credit 5.00 due 5.00",
	}
	if !slices.Equal(got, want) {
		t.Errorf("got %q, want %q", got, want)
	}
	if n := len(books.Invoices(march)); n != 2 {
		t.Errorf("March has %d invoices, want 2", n)
	}
	if _, ok := books.Invoice("b", march-1); ok {
		t.Error("b has an invoice for February")
	}
	if inv, ok := books.Invoice("b", march); !ok || inv.Place != 2 {
		t.Errorf("got %v, %t", inv, ok)
	}
	if unrated := books.Unrated(march); len(unrated) != 1 || unrated[0].ID != "1" {
		t.Errorf("unrated: %v", unrated)
	}
}
