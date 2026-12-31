package find

import (
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/discount"
	"tariff/internal/filter"
	"tariff/internal/invoice"
	"tariff/internal/tax"
	"tariff/internal/timeline"
)

func onPlan(id catalog.PlanID) invoice.Line {
	return invoice.FeeLine{Part: timeline.Part{Segment: timeline.Segment{
		Subscription: timeline.Subscription{Plan: catalog.Plan{ID: id}},
	}}}
}

func sample() *invoice.Invoice {
	return &invoice.Invoice{
		Account:   account.Account{ID: "acme", Name: "Acme & Co", Region: "ON"},
		Place:     1,
		Lines:     []invoice.Line{onPlan("pro"), onPlan("team"), invoice.ExtraLine{Description: "x"}},
		Subtotal:  1000,
		Discounts: []discount.Discount{{Amount: 100}, {Amount: 50}},
		Tax:       &tax.Assessment{Amount: 85},
		Total:     935,
		Credit:    35,
		Due:       900,
	}
}

func TestMatch(t *testing.T) {
	for text, want := range map[string]bool{
		"account=acme":             true,
		"account=ACME":             false,
		"account!=beta":            true,
		`name~"& C"`:               true,
		"region!=ON":               false,
		"plan=pro":                 true,
		"plan=team":                true,
		"plan=free":                false,
		"plan!=pro":                false,
		"plan!=free":               true,
		"plan~ea":                  true,
		`plan=""`:                  false,
		"exempt=no":                true,
		"exempt!=no":               false,
		"exempt=yes":               false,
		"lines=3":                  true,
		"lines<3":                  false,
		"subtotal=10":              true,
		"discount=1.50":            true,
		"tax>=0.85":                true,
		"tax>0.85":                 false,
		"total<=9.35":              true,
		"credit!=0.35":             false,
		"due<9.01":                 true,
		"not due=9":                false,
		"due=1 or due=9":           true,
		"due=1 and due=9 or due=9": true,
	} {
		expr, err := filter.Parse(text)
		if err != nil {
			t.Fatal(err)
		}
		if got := Match(expr, sample()); got != want {
			t.Errorf("%s: got %t", text, got)
		}
	}
}

func TestRowsTotalsWhatMatches(t *testing.T) {
	other := sample()
	other.Account.ID = "other"
	expr, err := filter.Parse("account=acme")
	if err != nil {
		t.Fatal(err)
	}
	got := Rows([]*invoice.Invoice{sample(), other}, expr)
	if len(got.Rows) != 1 || got.Total[3].String() != "3" || got.Total[6].String() != "9.00" {
		t.Errorf("got\n%s", got)
	}
}

func TestMatchWithoutPlansOrTax(t *testing.T) {
	inv := &invoice.Invoice{Account: account.Account{ID: "core", Exempt: true}, Lines: []invoice.Line{invoice.ExtraLine{}}, Subtotal: 100, Total: 100, Due: 100}
	for text, want := range map[string]bool{
		"plan!=pro": true, `plan~""`: false, "tax=0": true, "total<1.11": true, "credit>0": false,
		"discount!=0.00": false, "subtotal>1": false, "not exempt=no": true,
	} {
		expr, err := filter.Parse(text)
		if err != nil {
			t.Fatal(err)
		}
		if got := Match(expr, inv); got != want {
			t.Errorf("%s: got %t", text, got)
		}
	}
	expr, err := filter.Parse(`plan~""`)
	if err != nil {
		t.Fatal(err)
	}
	if !Match(expr, sample()) {
		t.Error("the empty text is in every plan")
	}
}

func TestRowsAddUp(t *testing.T) {
	other := &invoice.Invoice{
		Account: account.Account{ID: "core", Region: "ON"}, Place: 3,
		Lines: []invoice.Line{invoice.ExtraLine{}}, Subtotal: 100, Total: 110, Due: 110,
	}
	one := sample()
	january, _ := calendar.ParsePeriod("2026-01")
	one.Period, other.Period = january, january
	expr, err := filter.Parse("region=ON")
	if err != nil {
		t.Fatal(err)
	}
	const want = `number        account  region  lines  subtotal  total    due
2026-01/0001  acme     ON          3     10.00   9.35   9.00
2026-01/0003  core     ON          1      1.00   1.10   1.10
total         -        -           4     11.00  10.45  10.10
`
	if got := Rows([]*invoice.Invoice{one, other}, expr).String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}
