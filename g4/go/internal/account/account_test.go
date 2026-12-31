package account

import (
	"reflect"
	"testing"

	"tariff/internal/calendar"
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
	day, _ := calendar.ParseDate("2026-01-10")
	event := func(action Action) Event { return Event{Account: "a", On: day, Action: action} }
	tests := []struct {
		line string
		want Entry
	}{
		{"account id=a name=A region=ON", Account{ID: "a", Name: "A", Region: "ON", TermDays: 30}},
		{"account id=a name=A region=ON exempt=yes terms=0", Account{ID: "a", Name: "A", Region: "ON", Exempt: true}},
		{"alert id=x account=a meter=api above=0", Alert{ID: "x", Account: "a", Meter: "api"}},
		{"subscribe account=a on=2026-01-10 plan=pro", event(Subscribe{Plan: "pro", Seats: 1})},
		{"change account=a on=2026-01-10 seats=9999", event(Change{Seats: 9999})},
		{"change account=a on=2026-01-10 seats=2", event(Change{Seats: 2})},
		{"change account=a on=2026-01-10 plan=pro", event(Change{Plan: "pro"})},
		{"cancel account=a on=2026-01-10", event(Cancel{})},
		{"redeem account=a on=2026-01-10 coupon=c", event(Redeem{Coupon: "c"})},
		{"credit account=a on=2026-01-10 amount=1.00", event(Credit{Amount: 100})},
		{"extra account=a on=2026-01-10 amount=1.00 text=T", event(Extra{Amount: 100, Text: "T"})},
		{"payment account=a on=2026-01-10 amount=1.00", event(Payment{Amount: 100})},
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
		{"meter id=a", problem.UnknownKind{Kind: "meter"}},
		{"change account=a on=2026-01-10", problem.MissingField{Name: "plan"}},
		{"change account=a", problem.MissingField{Name: "on"}},
		{"change on=2026-01-10", problem.MissingField{Name: "account"}},
		{"change account=A on=2026-01-10", problem.MissingField{Name: "plan"}},
		{"subscribe account=a on=2026-01-10 plan=pro seats=10000", problem.BadValue{Name: "seats", Value: "10000"}},
		{"change account=a on=never", problem.MissingField{Name: "plan"}},
		{"change account=a on=2026-01-10 seats=0", problem.BadValue{Name: "seats", Value: "0"}},
		{"change account=a on=2026-01-10 plan=P", problem.BadValue{Name: "plan", Value: "P"}},
		{"cancel account=a on=2026-01-10 plan=pro", problem.UnknownField{Name: "plan"}},
		{`credit account=a on=2026-01-10 amount=1.00 note=""`, problem.BadValue{Name: "note", Value: ""}},
		{"account id=a name=A region=ON terms=366", problem.BadValue{Name: "terms", Value: "366"}},
	}
	for _, tt := range tests {
		if _, got := read(t, tt.line); got != tt.want {
			t.Errorf("%q gives %v, want %v", tt.line, got, tt.want)
		}
	}
}

func TestReferencesAreInFieldOrder(t *testing.T) {
	alert := Alert{ID: "x", Account: "a", Meter: "api"}
	if got, want := alert.References(), []record.Key{{Kind: "account", ID: "a"}, {Kind: "meter", ID: "api"}}; !reflect.DeepEqual(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	change := Event{Account: "a", Action: Change{Seats: 2}}
	if got, want := change.References(), []record.Key{{Kind: "account", ID: "a"}}; !reflect.DeepEqual(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
}

func TestAChangeOfPlanRefersToThePlan(t *testing.T) {
	event, wrong := read(t, "change account=a on=2026-01-01 plan=pro")
	if wrong != nil {
		t.Fatal(wrong)
	}
	if got, want := event.References(), []record.Key{{Kind: "account", ID: "a"}, {Kind: "plan", ID: "pro"}}; !reflect.DeepEqual(got, want) {
		t.Errorf("got %v, want %v", got, want)
	}
	if _, ok := event.(interface{ Key() record.Key }); ok {
		t.Error("an event has a key, so two of them could not be alike")
	}
}
