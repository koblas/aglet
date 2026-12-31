// Package usage has the records of metered use, reads them, and drops the
// repeats among them.
package usage

import (
	"cmp"
	"slices"

	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/fields"
	"tariff/internal/problem"
	"tariff/internal/record"
)

// ID names one measurement across all files.
type ID string

const kindUse = "use"

// Record is one measurement.
type Record struct {
	ID       ID
	Account  account.ID
	Meter    catalog.MeterID
	On       calendar.Date
	Quantity int64
}

// Read reads one record of a usage file.
//
//profile:pure
func Read(rec record.Record) (Record, problem.Problem) {
	if rec.Kind != kindUse {
		return Record{}, problem.UnknownKind{Kind: rec.Kind}
	}
	r := fields.NewReader(rec)
	use := Record{
		ID:       fields.Required(r, "id", fields.ID[ID]),
		Account:  fields.Required(r, "account", fields.ID[account.ID]),
		Meter:    fields.Required(r, "meter", fields.ID[catalog.MeterID]),
		On:       fields.Required(r, "on", calendar.ParseDate),
		Quantity: fields.Required(r, "qty", fields.Count),
	}
	return use, r.Err()
}

// References returns what the record needs to exist.
//
//profile:pure
func (r Record) References() []record.Key {
	return []record.Key{
		account.Reference(r.Account),
		{Kind: catalog.KindMeter, ID: string(r.Meter)},
	}
}

// Sighting is what a record is among those seen before it.
type Sighting int

// The sightings.
const (
	New      Sighting = iota // the first with its id
	Repeat                   // the same as the first with its id
	Conflict                 // other values than the first with its id
)

// Set is usage records without repeats, in the order they were added.
type Set struct {
	records []Record
	byID    map[ID]Record
}

// NewSet returns an empty set.
//
//profile:pure
func NewSet() *Set {
	return &Set{byID: make(map[ID]Record)}
}

// Add puts r into the set when its id is new there.
func (s *Set) Add(r Record) Sighting {
	first, seen := s.byID[r.ID]
	switch {
	case !seen:
		s.byID[r.ID] = r
		s.records = append(s.records, r)
		return New
	case first == r:
		return Repeat
	default:
		return Conflict
	}
}

// Log is usage records without repeats, by date and then read order.
type Log struct {
	records   []Record
	byAccount map[account.ID][]Record
}

// Log returns the records of the set. It relies on them having been added in
// read order.
//
//profile:pure
func (s *Set) Log() *Log {
	records := slices.Clone(s.records)
	slices.SortStableFunc(records, func(a, b Record) int { return cmp.Compare(a.On, b.On) })
	log := &Log{records: records, byAccount: make(map[account.ID][]Record)}
	for _, r := range records {
		log.byAccount[r.Account] = append(log.byAccount[r.Account], r)
	}
	return log
}

// Between returns the records of all accounts from one day to another, the
// second not included.
//
//profile:pure
func (l *Log) Between(from, until calendar.Date) []Record {
	return slices.Clone(between(l.records, from, until))
}

// Of returns the records of one account and meter from one day to another, the
// second not included.
//
//profile:pure
func (l *Log) Of(id account.ID, meter catalog.MeterID, from, until calendar.Date) []Record {
	records, ok := l.byAccount[id]
	if !ok {
		return nil
	}
	var found []Record
	for _, r := range between(records, from, until) {
		if r.Meter == meter {
			found = append(found, r)
		}
	}
	return found
}

// between cuts the days asked for out of records sorted by date.
func between(records []Record, from, until calendar.Date) []Record {
	byDate := func(r Record, d calendar.Date) int { return cmp.Compare(r.On, d) }
	start, _ := slices.BinarySearchFunc(records, from, byDate)
	end, _ := slices.BinarySearchFunc(records, until, byDate)
	if end < start {
		return nil
	}
	return records[start:end]
}
