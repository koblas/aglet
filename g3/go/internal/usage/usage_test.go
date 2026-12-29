package usage

import (
	"testing"

	"tariff/internal/calendar"
	"tariff/internal/problem"
	"tariff/internal/record"
)

func use(t *testing.T, id, meter, on, qty string) Record {
	t.Helper()
	r, wrong := Read(record.Record{Kind: "use", Fields: []record.Field{
		{Name: "id", Value: id}, {Name: "account", Value: "a"}, {Name: "meter", Value: meter},
		{Name: "on", Value: on}, {Name: "qty", Value: qty},
	}})
	if wrong != nil {
		t.Fatal(wrong)
	}
	return r
}

func TestReadProblems(t *testing.T) {
	if _, got := Read(record.Record{Kind: "plan"}); got != (problem.UnknownKind{Kind: "plan"}) {
		t.Errorf("got %v", got)
	}
	if _, got := Read(record.Record{Kind: "use"}); got != (problem.MissingField{Name: "id"}) {
		t.Errorf("got %v", got)
	}
}

func TestSetComparesWithTheFirst(t *testing.T) {
	set := NewSet()
	first := use(t, "1", "api", "2026-01-01", "5")
	changed := use(t, "1", "api", "2026-01-01", "6")
	for i, step := range []struct {
		add  Record
		want Sighting
	}{{first, New}, {first, Repeat}, {changed, Conflict}, {changed, Conflict}, {first, Repeat}} {
		if got := set.Add(step.add); got != step.want {
			t.Errorf("step %d: got %d, want %d", i, got, step.want)
		}
	}
}

func TestLogIsByDateThenReadOrder(t *testing.T) {
	set := NewSet()
	for _, r := range []Record{
		use(t, "z", "api", "2026-01-31", "1"),
		use(t, "y", "api", "2026-01-02", "2"),
		use(t, "x", "api", "2026-01-02", "3"),
		use(t, "w", "disk", "2026-01-02", "4"),
		use(t, "v", "api", "2026-02-01", "5"),
	} {
		set.Add(r)
	}
	log := set.Log()
	january, _ := calendar.ParsePeriod("2026-01")
	got := ""
	for _, r := range log.Of("a", "api", january.First(), (january + 1).First()) {
		got += string(r.ID)
	}
	if got != "yxz" {
		t.Errorf("got %s, want yxz", got)
	}
	if n := len(log.Between(january.First(), (january + 1).First())); n != 4 {
		t.Errorf("January has %d records, want 4", n)
	}
	if n := len(log.Of("a", "api", january.Last(), january.First())); n != 0 {
		t.Errorf("a span that ends before it starts has %d records", n)
	}
	if n := len(log.Of("b", "api", january.First(), january.Last())); n != 0 {
		t.Errorf("an account without usage has %d records", n)
	}
}
