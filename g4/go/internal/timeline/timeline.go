// Package timeline turns an account's events into the spans of days on which
// it had one plan and one number of seats.
package timeline

import (
	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
)

// Subscription is what an account is subscribed to at some moment. The zero
// value is no subscription.
type Subscription struct {
	Plan  catalog.Plan
	Seats int
	// TrialEnd is the first day after the trial. It is the day of the
	// subscribe when there is no trial.
	TrialEnd calendar.Date
}

// Active reports whether there is a subscription.
//
//profile:pure
func (s Subscription) Active() bool { return s.Seats > 0 }

// After returns the subscription as an event leaves it, and whether the event
// is one that can change subscriptions.
//
//profile:pure
func (s Subscription) After(event account.Event, plans *catalog.Catalog) (Subscription, bool) {
	switch a := event.Action.(type) {
	case account.Subscribe:
		plan := plans.Plan(a.Plan)
		return Subscription{
			Plan:     plan,
			Seats:    a.Seats,
			TrialEnd: event.On + calendar.Date(plan.TrialDays),
		}, true
	case account.Change:
		if a.Plan != "" {
			s.Plan = plans.Plan(a.Plan)
		}
		if a.Seats != 0 {
			s.Seats = a.Seats
		}
		return s, true
	case account.Cancel:
		return Subscription{}, true
	case account.Redeem, account.Credit, account.Extra, account.Payment:
	}
	return s, false
}

// Segment is the days from From up to but not including Until on which a
// subscription stayed as it is. Until is calendar.Never for one that runs on.
type Segment struct {
	Subscription
	From, Until calendar.Date
}

// Segments returns the segments of an account's events, in date order. None is
// empty.
//
//profile:pure
func Segments(events []account.Event, plans *catalog.Catalog) []Segment {
	var segments []Segment
	var current Segment
	end := func(on calendar.Date) {
		current.Until = on
		if current.Active() && current.From < current.Until {
			segments = append(segments, current)
		}
	}
	for _, event := range events {
		next, changed := current.After(event, plans)
		if !changed {
			continue
		}
		end(event.On)
		current = Segment{Subscription: next, From: event.On}
	}
	end(calendar.Never)
	return segments
}

// At returns the segment that holds a day.
//
//profile:ensures !ok || at.From <= day && day < at.Until
//profile:pure
func At(segments []Segment, day calendar.Date) (at Segment, ok bool) {
	for _, s := range segments {
		if s.From <= day && day < s.Until {
			return s, true
		}
	}
	return Segment{}, false
}

// Part is the days of a segment that lie in one month.
type Part struct {
	Segment
	Period calendar.Period
	// Days counts all days of the part, trial days included.
	Days int
	// ChargedFrom is the first day that is not a trial day.
	ChargedFrom calendar.Date
	// ChargedDays counts the days that are not trial days.
	ChargedDays int
}

// Parts returns the parts that segments have in a month. From and Until of a
// part lie within the month.
//
//profile:pure
func Parts(segments []Segment, period calendar.Period) []Part {
	var parts []Part
	for _, s := range segments {
		s.From = max(s.From, period.First())
		s.Until = min(s.Until, (period + 1).First())
		if s.From >= s.Until {
			continue
		}
		chargedFrom := min(max(s.From, s.TrialEnd), s.Until)
		parts = append(parts, Part{
			Segment:     s,
			Period:      period,
			Days:        int(s.Until - s.From),
			ChargedFrom: chargedFrom,
			ChargedDays: int(s.Until - chargedFrom),
		})
	}
	return parts
}
