// Package report has the rows of the five reports over a month.
package report

import (
	"cmp"
	"maps"
	"slices"

	"tariff/internal/calendar"
	"tariff/internal/dataset"
	"tariff/internal/ledger"
	"tariff/internal/never"
	"tariff/internal/table"
)

// Kind is one of the reports.
type Kind int

// The reports.
const (
	Revenue Kind = iota
	Usage
	Tax
	Aging
	Alerts
)

// ParseKind reads the name of a report.
//
//profile:pure
func ParseKind(s string) (Kind, bool) {
	switch s {
	case "revenue":
		return Revenue, true
	case "usage":
		return Usage, true
	case "tax":
		return Tax, true
	case "aging":
		return Aging, true
	case "alerts":
		return Alerts, true
	default:
		return 0, false
	}
}

// Rows returns the table of a report. The ledger is one replayed up to the
// period.
//
//profile:pure
func Rows(kind Kind, data *dataset.Dataset, books *ledger.Ledger, period calendar.Period) table.Table {
	switch kind {
	case Revenue:
		return revenueRows(books.Invoices(period))
	case Usage:
		return usageRows(data, books, period)
	case Tax:
		return taxRows(data.Catalog, books.Invoices(period))
	case Aging:
		return agingRows(data, books, period)
	case Alerts:
		return alertRows(data, period)
	}
	return never.Value[table.Table](kind)
}

// entry returns the value of a key in a map of pointers, and puts a zero value
// there first when the key is new.
func entry[K comparable, V any](m map[K]*V, key K) *V {
	value, ok := m[key]
	if !ok {
		value = new(V)
		m[key] = value
	}
	return value
}

func sortedKeys[K cmp.Ordered, V any](m map[K]V) []K {
	return slices.Sorted(maps.Keys(m))
}
