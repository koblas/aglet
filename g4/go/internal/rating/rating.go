// Package rating turns the usage of a meter in part of a month into a
// quantity and the share of it that is billed.
package rating

import (
	"tariff/internal/account"
	"tariff/internal/catalog"
	"tariff/internal/timeline"
	"tariff/internal/usage"
)

// Rated is the usage that one invoice line is for.
type Rated struct {
	Records   []usage.Record // what was counted, by date and then read order
	Quantity  int64
	Allowance int64
	Billable  int64
}

// Rate counts an account's usage of a charge's meter on the charged days of a
// part. It reports false when there is none.
//
//profile:pure
func Rate(log *usage.Log, id account.ID, meter catalog.Meter, charge catalog.Charge, part timeline.Part) (Rated, bool) {
	records := log.Of(id, meter.ID, part.ChargedFrom, part.Until)
	if len(records) == 0 {
		return Rated{}, false
	}
	quantity := aggregate(meter.Aggregation, records)
	allowance := charge.Included * int64(part.Days) / int64(part.Period.Days())
	return Rated{
		Records:   records,
		Quantity:  quantity,
		Allowance: allowance,
		Billable:  max(quantity-allowance, 0),
	}, true
}

// aggregate needs at least one record, and the records sorted by date.
//
//profile:requires len(records) > 0
func aggregate(by catalog.Aggregation, records []usage.Record) int64 {
	if by == catalog.Last {
		return records[len(records)-1].Quantity
	}
	var quantity int64
	for _, r := range records {
		if by == catalog.Max {
			quantity = max(quantity, r.Quantity)
		} else {
			quantity += r.Quantity
		}
	}
	return quantity
}

// IsUnrated reports whether no charge covers a record: its account has no
// segment on the day, or the plan of that segment does not charge the meter.
//
//profile:pure
func IsUnrated(r usage.Record, segments []timeline.Segment, plans *catalog.Catalog) bool {
	segment, ok := timeline.At(segments, r.On)
	if !ok {
		return true
	}
	for _, charge := range plans.Charges(segment.Plan.ID) {
		if charge.Meter == r.Meter {
			return false
		}
	}
	return true
}
