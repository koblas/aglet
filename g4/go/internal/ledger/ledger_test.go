package ledger_test

import (
	"fmt"
	"slices"
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/datatest"
	"tariff/internal/ledger"
	"tariff/internal/money"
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

const proPrices = `meter id=api name=API unit=call
meter id=mail name=Mail unit=mail
plan id=pro name=Pro fee=31.00
charge plan=pro meter=api model=flat rate=0.01 included=100
tax region=ON name=HST rate=10
`

func TestNumbersFollowTheAccountIDsOfEachMonth(t *testing.T) {
	data := datatest.Load(t, proPrices, `account id=beta name=Beta region=ZZ
account id=acme name=Acme region=ON
account id=idle name=Idle region=ON
subscribe account=beta on=2026-01-01 plan=pro
subscribe account=acme on=2026-02-01 plan=pro
cancel account=beta on=2026-03-01
`, "")
	march, _ := calendar.ParsePeriod("2026-03")
	books := ledger.Replay(data, march)
	for id, want := range map[account.ID][]string{
		"beta": {"2026-01/0001", "2026-02/0002"},
		"acme": {"2026-02/0001", "2026-03/0001"},
		"idle": nil,
	} {
		var got []string
		for _, inv := range books.History(id) {
			got = append(got, inv.Number())
		}
		if !slices.Equal(got, want) {
			t.Errorf("%s: got %v, want %v", id, got, want)
		}
	}
	if latest := books.Invoices(march); len(latest) != 1 || latest[0].Account.ID != "acme" {
		t.Errorf("March has %v", latest)
	}
}

func TestCreditCarriesOverFromTheMonthItIsGiven(t *testing.T) {
	// Each month comes to 34.10 with tax.
	data := datatest.Load(t, proPrices, `account id=acme name=Acme region=ON
subscribe account=acme on=2026-02-01 plan=pro
credit account=acme on=2026-03-31 amount=50.00
`, "")
	may, _ := calendar.ParsePeriod("2026-05")
	books := ledger.Replay(data, may)
	var used, due []money.Cents
	for _, inv := range books.History("acme") {
		used, due = append(used, inv.Credit), append(due, inv.Due)
	}
	if !slices.Equal(used, []money.Cents{0, 3410, 1590, 0}) || !slices.Equal(due, []money.Cents{3410, 0, 1820, 3410}) {
		t.Errorf("used %v, due %v", used, due)
	}
}

func TestNoInvoicesBeforeTheFirstEvent(t *testing.T) {
	december, _ := calendar.ParsePeriod("2025-12")
	for _, accounts := range []string{"", "account id=acme name=Acme region=ON\nsubscribe account=acme on=2026-02-01 plan=pro\n"} {
		if got := ledger.Replay(datatest.Load(t, proPrices, accounts, ""), december).Invoices(december); len(got) != 0 {
			t.Errorf("got %d invoices", len(got))
		}
	}
}

func TestUnratedUsageHasNoCharge(t *testing.T) {
	data := datatest.Load(t, proPrices, "account id=acme name=Acme region=ON\nsubscribe account=acme on=2026-01-10 plan=pro\n", `use id=1 account=acme meter=api on=2026-01-20 qty=300
use id=2 account=acme meter=api on=2026-01-05 qty=400
use id=3 account=acme meter=mail on=2026-01-05 qty=7
use id=4 account=acme meter=mail on=2026-01-20 qty=7
`)
	january, _ := calendar.ParsePeriod("2026-01")
	var got []string
	for _, r := range ledger.Replay(data, january).Unrated(january) {
		got = append(got, string(r.ID))
	}
	slices.Sort(got)
	if !slices.Equal(got, []string{"2", "3", "4"}) {
		t.Errorf("got %v", got)
	}
}
