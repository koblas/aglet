package catalog

import (
	"reflect"
	"testing"

	"tariff/internal/fields"
	"tariff/internal/problem"
	"tariff/internal/record"
)

func read(t *testing.T, line string) (Entry, problem.Problem) {
	t.Helper()
	rec, wrong := record.Parse(line)
	if wrong != nil {
		t.Fatal(wrong)
	}
	return Read(rec)
}

func TestRead(t *testing.T) {
	tests := []struct {
		line string
		want Entry
	}{
		{"meter id=api name=API unit=call", Meter{ID: "api", Name: "API", Unit: "call", Aggregation: Sum}},
		{"meter id=api name=API unit=call agg=last", Meter{ID: "api", Name: "API", Unit: "call", Aggregation: Last}},
		{"plan id=pro name=Pro fee=49.00", Plan{ID: "pro", Name: "Pro", Fee: 4900}},
		{"plan minimum=5.00 trial=365 fee=49.00 name=Pro id=pro", Plan{ID: "pro", Name: "Pro", Fee: 4900, TrialDays: 365, Minimum: 500}},
		{"charge plan=pro meter=api model=flat rate=2 included=5", Charge{Plan: "pro", Meter: "api", Included: 5, Model: Flat{Rate: 2_000_000}}},
		{"charge plan=pro meter=api model=graduated tiers=*:1", Charge{Plan: "pro", Meter: "api", Model: Graduated{Tiers: []fields.Tier{{Bound: fields.Unbounded, Rate: 1_000_000}}}}},
		{"charge plan=pro meter=api model=volume tiers=*:1", Charge{Plan: "pro", Meter: "api", Model: Volume{Tiers: []fields.Tier{{Bound: fields.Unbounded, Rate: 1_000_000}}}}},
		{"charge plan=pro meter=api model=package size=10 price=1.50", Charge{Plan: "pro", Meter: "api", Model: Package{Size: 10, Price: 150}}},
		{"coupon id=c kind=percent value=12.5", Coupon{ID: "c", Value: PercentOff(1250)}},
		{"coupon id=c kind=amount value=12.50 scope=usage months=120", Coupon{ID: "c", Value: AmountOff(1250), Scope: ScopeUsage, Months: 120}},
		{"tax region=ON name=HST rate=13", Tax{Region: "ON", Name: "HST", Rate: 1300}},
	}
	for _, tt := range tests {
		got, wrong := read(t, tt.line)
		if wrong != nil || !reflect.DeepEqual(got, tt.want) {
			t.Errorf("%q reads as %+v, %v, want %+v", tt.line, got, wrong, tt.want)
		}
	}
}

func TestReadProblems(t *testing.T) {
	tests := []struct {
		line string
		want problem.Problem
	}{
		{"account id=a", problem.UnknownKind{Kind: "account"}},
		// The model of a charge comes before everything else.
		{"charge colour=red", problem.MissingField{Name: "model"}},
		{"charge colour=red model=x", problem.BadValue{Name: "model", Value: "x"}},
		{"charge colour=red model=flat", problem.UnknownField{Name: "colour"}},
		{"charge model=flat meter=api", problem.MissingField{Name: "plan"}},
		{"charge plan=p meter=m model=package size=0 price=1", problem.BadValue{Name: "size", Value: "0"}},
		// A missing value counts before a bad kind, and a bad kind before a
		// value that cannot be judged.
		{"coupon id=c kind=half", problem.MissingField{Name: "value"}},
		{"coupon id=c kind=half value=x", problem.BadValue{Name: "kind", Value: "half"}},
		{"coupon id=c kind=amount value=5", problem.BadValue{Name: "value", Value: "5"}},
		{"coupon id=c kind=amount value=5.00 months=0", problem.BadValue{Name: "months", Value: "0"}},
		{"coupon id=c kind=amount value=5.00 scope=extra", problem.BadValue{Name: "scope", Value: "extra"}},
		{"tax region=ONT name=HST rate=13", problem.BadValue{Name: "region", Value: "ONT"}},
	}
	for _, tt := range tests {
		if _, got := read(t, tt.line); got != tt.want {
			t.Errorf("%q gives %v, want %v", tt.line, got, tt.want)
		}
	}
}

func TestCatalogKeepsChargesInFileOrder(t *testing.T) {
	z := Charge{Plan: "pro", Meter: "z", Model: Flat{}}
	a := Charge{Plan: "pro", Meter: "a", Model: Flat{}}
	c := New([]Entry{z, a, Tax{Region: "ON"}})
	if got, want := c.Charges("pro"), []Charge{z, a}; !reflect.DeepEqual(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	if got, want := c.Size(), (Size{Charges: 2, Taxes: 1}); got != want {
		t.Errorf("got %+v, want %+v", got, want)
	}
	if _, ok := c.Tax("QC"); ok {
		t.Error("QC has a tax")
	}
}
