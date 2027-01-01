package fields

import (
	"slices"
	"strings"
	"testing"

	"tariff/internal/problem"
	"tariff/internal/record"
)

func reader(t *testing.T, line string) *Reader {
	t.Helper()
	rec, wrong := record.Parse(line)
	if wrong != nil {
		t.Fatal(wrong)
	}
	return NewReader(rec)
}

func TestReaderTakesValuesAndDefaults(t *testing.T) {
	r := reader(t, "x id=a")
	id := Required(r, "id", ID[string])
	seats := Optional(r, "seats", CountIn(1, 9), 7)
	if err := r.Err(); err != nil || id != "a" || seats != 7 {
		t.Errorf("got %q, %d, %v", id, seats, err)
	}
}

// The first problem is that of an unknown field, then a missing one, then a
// bad one, each by the order of its kind.
func TestReaderOrderOfProblems(t *testing.T) {
	tests := []struct {
		line string
		want problem.Problem
	}{
		{"x zz=1 yy=1 id=BAD", problem.UnknownField{Name: "zz"}},
		{"x id=BAD", problem.MissingField{Name: "name"}},
		{"x", problem.MissingField{Name: "id"}},
		{`x n=q name="" id=BAD`, problem.BadValue{Name: "id", Value: "BAD"}},
		{`x n=q name="" id=a`, problem.BadValue{Name: "name", Value: ""}},
		{`x n=q name=a id=a`, problem.BadValue{Name: "n", Value: "q"}},
		{"x name=a id=a", nil},
	}
	for _, tt := range tests {
		r := reader(t, tt.line)
		Required(r, "id", ID[string])
		Required(r, "name", Text)
		Optional(r, "n", Count, 0)
		if got := r.Err(); got != tt.want {
			t.Errorf("%q gives %v, want %v", tt.line, got, tt.want)
		}
	}
}

func check[T any](t *testing.T, parse Parser[T], accepted, refused []string) {
	t.Helper()
	for _, s := range accepted {
		if _, ok := parse(s); !ok {
			t.Errorf("%q is refused", s)
		}
	}
	for _, s := range refused {
		if _, ok := parse(s); ok {
			t.Errorf("%q is accepted", s)
		}
	}
}

func TestTypes(t *testing.T) {
	check(t, ID[string], []string{"a", "7", "0-", "a-b", "a-1", strings.Repeat("a", 24)}, []string{"", "-a", "A", "a_b", strings.Repeat("a", 25)})
	check(t, Text, []string{" ", strings.Repeat("x", 60)}, []string{"", strings.Repeat("x", 61)})
	check(t, Count, []string{"0", "007", "999999999"}, []string{"", "-1", "+1", "1.0", "0000000001", "1 ", "1_0", "0x1"})
	check(t, CountIn(1, 64), []string{"1", "64", "000000064"}, []string{"0", "65"})
	check(t, PositiveCount, []string{"1"}, []string{"0", ""})
	check(t, Flag, []string{"yes", "no"}, []string{"", "Yes", "true"})
	check(t, Tiers,
		[]string{"*:1", "1:0,*:1", "10:1,11:2,*:0.5"},
		[]string{"", "*", "10:1", "0:1,*:1", "10:1,10:1,*:1", "*:1,10:1", "*:1,*:1", "10:1,*:1,", "10:1,,*:1", "10:1,10:2,*:3", "10:x,*:1", "10,*:1", "10:1:2,*:1"})
}

func TestTiersValue(t *testing.T) {
	got, _ := Tiers("100:0.05,*:2")
	want := []Tier{{Bound: 100, Rate: 50_000}, {Bound: Unbounded, Rate: 2_000_000}}
	if !slices.Equal(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
}

func TestValues(t *testing.T) {
	for text, want := range map[string]int64{"007": 7, "000000012": 12} {
		if got, ok := Count(text); !ok || got != want {
			t.Errorf("Count(%q) = %d, %t, want %d", text, got, ok, want)
		}
	}
	for text, want := range map[string]bool{"yes": true, "no": false} {
		if got, ok := Flag(text); !ok || got != want {
			t.Errorf("Flag(%q) = %t, %t, want %t", text, got, ok, want)
		}
	}
	r := reader(t, "x trial=14")
	if got := Optional(r, "trial", Count, 0); got != 14 || r.Err() != nil {
		t.Errorf("got %d, %v", got, r.Err())
	}
}
