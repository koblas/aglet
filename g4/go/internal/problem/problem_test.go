package problem

import (
	"math/rand/v2"
	"slices"
	"testing"
)

func TestMessages(t *testing.T) {
	tests := []struct {
		problem Problem
		want    string
	}{
		{NoKind{}, "expected a record kind"},
		{MalformedField{Column: 16}, "malformed field at column 16"},
		{RepeatedField{Name: "id"}, "field id given twice"},
		{UnknownKind{Kind: "metre"}, "unknown record kind: metre"},
		{UnknownField{Name: "colour"}, "unknown field: colour"},
		{MissingField{Name: "id"}, "missing field: id"},
		{BadValue{Name: "name", Value: `a "b" \`}, `bad name: "a "b" \"`},
		{DuplicateKey{Kind: "charge", Key: "pro/api"}, "duplicate charge: pro/api"},
		{ReusedUsage{ID: "u-1"}, "usage u-1 reused with other values"},
		{NoSuch{Kind: "plan", ID: "team"}, "no such plan: team"},
		{AlreadySubscribed{}, "already subscribed"},
		{NotSubscribed{}, "not subscribed"},
		{CouponRedeemed{ID: "half"}, "coupon already redeemed: half"},
	}
	for _, tt := range tests {
		if got := tt.problem.Error(); got != tt.want {
			t.Errorf("%T: got %q, want %q", tt.problem, got, tt.want)
		}
	}
}

func TestSortGoesByFileThenLine(t *testing.T) {
	at := func(file int, name string, line int) Located {
		return Located{File: file, Name: name, Line: line, Problem: NoKind{}}
	}
	first, second, third := at(0, "z.txt", 10), at(1, "a.txt", 2), at(1, "a.txt", 11)
	got := []Located{third, second, first}
	Sort(got)
	if want := []Located{first, second, third}; !slices.Equal(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	if got, want := first.String(), "z.txt:10: expected a record kind"; got != want {
		t.Errorf("got %q, want %q", got, want)
	}
}

func TestListErrorCounts(t *testing.T) {
	for n, want := range map[int]string{1: "1 problem in the input", 2: "2 problems in the input"} {
		if got := (&ListError{Problems: make([]Located, n)}).Error(); got != want {
			t.Errorf("got %q, want %q", got, want)
		}
	}
}

// Whatever order the problems come in, they go by file, then by line as a
// number.
func TestSortHasOneOrder(t *testing.T) {
	at := func(file int, name string, line int) Located {
		return Located{File: file, Name: name, Line: line, Problem: NoKind{}}
	}
	want := []Located{
		at(0, "catalog.txt", 7), at(1, "accounts.txt", 3),
		at(2, "usage/a.txt", 9), at(2, "usage/a.txt", 10), at(3, "usage/b.txt", 1),
	}
	random := rand.New(rand.NewPCG(1, 2))
	for range 100 {
		got := slices.Clone(want)
		random.Shuffle(len(got), func(i, j int) { got[i], got[j] = got[j], got[i] })
		mixed := slices.Clone(got)
		Sort(got)
		if !slices.Equal(got, want) {
			t.Fatalf("%v sorts to %v", mixed, got)
		}
	}
	if got := (Located{Position: want[2].Position, Problem: BadValue{Name: "fee", Value: `4"9`}}).String(); got != `usage/a.txt:9: bad fee: "4"9"` {
		t.Errorf("got %s", got)
	}
}
