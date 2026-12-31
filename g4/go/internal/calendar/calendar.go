// Package calendar has days and months of the Gregorian calendar without
// clock times or time zones.
package calendar

import (
	"fmt"
	"math"
	"time"
)

const (
	firstYear = 2000 // the years that input may name
	lastYear  = 2099

	secondsPerDay = 24 * 60 * 60
)

// Date is a day, counted from 1970-01-01. Dates compare with < and ==, and
// adding a number to one moves it by that many days.
type Date int

// Never is after every other day.
const Never Date = math.MaxInt

// NewDate returns the given day of a month.
//
//profile:pure
func NewDate(year int, month time.Month, day int) Date {
	return Date(time.Date(year, month, day, 0, 0, 0, 0, time.UTC).Unix() / secondsPerDay)
}

// ParseDate reads YYYY-MM-DD, a real day of the years 2000 to 2099.
//
//profile:ensures !ok || d.String() == s
//profile:pure
func ParseDate(s string) (d Date, ok bool) {
	t, ok := parse(time.DateOnly, s)
	if !ok {
		return 0, false
	}
	return NewDate(t.Date()), true
}

func (d Date) time() time.Time {
	return time.Unix(int64(d)*secondsPerDay, 0).UTC()
}

// String prints d as YYYY-MM-DD.
//
//profile:pure
func (d Date) String() string {
	return d.time().Format(time.DateOnly)
}

// Period returns the month that d is in.
//
//profile:pure
func (d Date) Period() Period {
	year, month, _ := d.time().Date()
	return NewPeriod(year, month)
}

// Period is a month, counted from January of the year 0. Periods compare
// with < and ==, and adding a number to one moves it by that many months.
type Period int

const periodLayout = "2006-01"

// NewPeriod returns the given month of a year.
//
//profile:pure
func NewPeriod(year int, month time.Month) Period {
	return Period(year*12 + int(month) - 1)
}

// ParsePeriod reads YYYY-MM, a real month of the years 2000 to 2099.
//
//profile:ensures !ok || p.String() == s
//profile:pure
func ParsePeriod(s string) (p Period, ok bool) {
	t, ok := parse(periodLayout, s)
	if !ok {
		return 0, false
	}
	return NewPeriod(t.Year(), t.Month()), true
}

// First returns the first day of p.
//
//profile:requires p >= 0 && p <= 12*10_000
//profile:ensures  d.Period() == p
//profile:pure
func (p Period) First() (d Date) {
	return NewDate(int(p/12), time.Month(p%12+1), 1)
}

// Last returns the last day of p.
//
//profile:pure
func (p Period) Last() Date {
	return (p + 1).First() - 1
}

// Days returns the number of days in p.
//
//profile:requires p >= 0 && p < 12*10_000
//profile:ensures  28 <= n && n <= 31
//profile:pure
func (p Period) Days() (n int) {
	return int((p + 1).First() - p.First())
}

// Contains reports whether d is a day of p.
//
//profile:pure
func (p Period) Contains(d Date) bool {
	return p.First() <= d && d <= p.Last()
}

// String prints p as YYYY-MM.
//
//profile:pure
func (p Period) String() string {
	return fmt.Sprintf("%04d-%02d", int(p/12), int(p%12+1))
}

func parse(layout, s string) (time.Time, bool) {
	t, err := time.Parse(layout, s)
	ok := err == nil && len(s) == len(layout) && firstYear <= t.Year() && t.Year() <= lastYear
	return t, ok
}
