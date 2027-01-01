package timeline

import (
	"fmt"
	"slices"
	"testing"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
)

var plans = catalog.New([]catalog.Entry{
	catalog.Plan{ID: "trial", TrialDays: 10},
	catalog.Plan{ID: "basic"},
})

func day(s string) calendar.Date {
	d, ok := calendar.ParseDate(s)
	if !ok {
		panic("bad date " + s)
	}
	return d
}

func on(date string, action account.Action) account.Event {
	return account.Event{On: day(date), Action: action}
}

func describe(segments []Segment) []string {
	var texts []string
	for _, s := range segments {
		until := "never"
		if s.Until != calendar.Never {
			until = s.Until.String()
		}
		texts = append(texts, fmt.Sprintf("%s x%d %s to %s, trial to %s", s.Plan.ID, s.Seats, s.From, until, s.TrialEnd))
	}
	return texts
}

func TestSegments(t *testing.T) {
	tests := []struct {
		name   string
		events []account.Event
		want   []string
	}{
		{"none", []account.Event{on("2026-01-01", account.Payment{Amount: 1})}, nil},
		{
			"a change keeps the trial of the subscribe",
			[]account.Event{
				on("2026-01-01", account.Subscribe{Plan: "trial", Seats: 2}),
				on("2026-01-03", account.Redeem{Coupon: "x"}),
				on("2026-01-05", account.Change{Plan: "basic"}),
				on("2026-01-07", account.Change{Seats: 3}),
			},
			[]string{
				"trial x2 2026-01-01 to 2026-01-05, trial to 2026-01-11",
				"basic x2 2026-01-05 to 2026-01-07, trial to 2026-01-11",
				"basic x3 2026-01-07 to never, trial to 2026-01-11",
			},
		},
		{
			"a change to a plan with a trial gives none",
			[]account.Event{
				on("2026-01-01", account.Subscribe{Plan: "basic", Seats: 1}),
				on("2026-01-02", account.Change{Plan: "trial"}),
			},
			[]string{
				"basic x1 2026-01-01 to 2026-01-02, trial to 2026-01-01",
				"trial x1 2026-01-02 to never, trial to 2026-01-01",
			},
		},
		{
			"segments of no days are dropped, and a new subscribe has a new trial",
			[]account.Event{
				on("2026-01-01", account.Subscribe{Plan: "trial", Seats: 1}),
				on("2026-01-01", account.Change{Seats: 5}),
				on("2026-01-02", account.Cancel{}),
				on("2026-01-02", account.Subscribe{Plan: "trial", Seats: 1}),
				on("2026-01-02", account.Cancel{}),
				on("2026-02-01", account.Subscribe{Plan: "trial", Seats: 1}),
			},
			[]string{
				"trial x5 2026-01-01 to 2026-01-02, trial to 2026-01-11",
				"trial x1 2026-02-01 to never, trial to 2026-02-11",
			},
		},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			if got := describe(Segments(tt.events, plans)); !slices.Equal(got, tt.want) {
				t.Errorf("got %q, want %q", got, tt.want)
			}
		})
	}
}

func TestParts(t *testing.T) {
	segments := Segments([]account.Event{
		on("2026-01-25", account.Subscribe{Plan: "trial", Seats: 1}),
		on("2026-03-10", account.Cancel{}),
	}, plans)
	tests := []struct {
		period        string
		days, charged int
	}{{"2026-01", 7, 0}, {"2026-02", 28, 25}, {"2026-03", 9, 9}}
	for _, tt := range tests {
		period, _ := calendar.ParsePeriod(tt.period)
		parts := Parts(segments, period)
		if len(parts) != 1 || parts[0].Days != tt.days || parts[0].ChargedDays != tt.charged {
			t.Errorf("%s: got %+v, want %d days, %d charged", tt.period, parts, tt.days, tt.charged)
		}
	}
	april, _ := calendar.ParsePeriod("2026-04")
	if parts := Parts(segments, april); len(parts) != 0 {
		t.Errorf("after the end: %+v", parts)
	}
}

func TestAt(t *testing.T) {
	segments := Segments([]account.Event{
		on("2026-01-02", account.Subscribe{Plan: "basic", Seats: 1}),
		on("2026-01-05", account.Cancel{}),
	}, plans)
	for date, want := range map[string]bool{"2026-01-01": false, "2026-01-02": true, "2026-01-04": true, "2026-01-05": false} {
		if _, got := At(segments, day(date)); got != want {
			t.Errorf("At(%s) = %t, want %t", date, got, want)
		}
	}
}

func TestATrialGoesOnIntoTheNextPlan(t *testing.T) {
	segments := Segments([]account.Event{
		on("2026-01-25", account.Subscribe{Plan: "trial", Seats: 1}),
		on("2026-01-30", account.Change{Plan: "basic"}),
		on("2026-02-10", account.Payment{Amount: 1}),
	}, plans)
	parts := Parts(segments, day("2026-02-01").Period())
	if len(parts) != 1 || parts[0].Days != 28 || parts[0].ChargedFrom != day("2026-02-04") || parts[0].Plan.ID != "basic" {
		t.Errorf("got %+v", parts)
	}
	if _, ok := At(segments, day("2030-01-01")); !ok {
		t.Error("a subscription without a cancel has an end")
	}
	if _, ok := At(segments, day("2026-01-24")); ok {
		t.Error("a subscription has a day before it starts")
	}
}

func TestASubscriptionOfNoDays(t *testing.T) {
	got := Segments([]account.Event{
		on("2026-01-10", account.Subscribe{Plan: "basic", Seats: 1}),
		on("2026-01-10", account.Cancel{}),
	}, plans)
	if len(got) != 0 {
		t.Errorf("got %q", describe(got))
	}
}
