// Package fields has the types that field values can have, and reads them from
// a record.
package fields

import (
	"slices"
	"strconv"
	"strings"

	"tariff/internal/money"
	"tariff/internal/problem"
	"tariff/internal/record"
)

// Parser reads the text of a value, and reports whether it is of the type.
type Parser[T any] func(string) (T, bool)

// Reader takes the fields of one record by name. It keeps the first problem of
// each sort, so read the fields in the order in which their problems count,
// and call Err once at the end.
type Reader struct {
	rec     record.Record
	known   []string
	missing problem.Problem
	bad     problem.Problem
}

// NewReader returns a reader of rec's fields.
//
//profile:pure
func NewReader(rec record.Record) *Reader {
	return &Reader{rec: rec}
}

// Required reads a field that must be there.
func Required[T any](r *Reader, name string, parse Parser[T]) T {
	var zero T
	value, ok := r.lookup(name)
	if !ok {
		r.Missing(name)
		return zero
	}
	return parseValue(r, name, value, parse, zero)
}

// RequiredOr reads a field that must be there, for a type whose zero value
// means nothing. It returns none when the record has a problem there.
func RequiredOr[T any](r *Reader, name string, parse Parser[T], none T) T {
	value, ok := r.lookup(name)
	if !ok {
		r.Missing(name)
		return none
	}
	return parseValue(r, name, value, parse, none)
}

// Optional reads a field, or returns def when it is not there.
func Optional[T any](r *Reader, name string, parse Parser[T], def T) T {
	value, ok := r.lookup(name)
	if !ok {
		return def
	}
	return parseValue(r, name, value, parse, def)
}

func parseValue[T any](r *Reader, name, value string, parse Parser[T], none T) T {
	v, ok := parse(value)
	if ok {
		return v
	}
	if r.bad == nil {
		r.bad = problem.BadValue{Name: name, Value: value}
	}
	return none
}

func (r *Reader) lookup(name string) (string, bool) {
	r.known = append(r.known, name)
	i := r.index(name)
	if i < 0 {
		return "", false
	}
	return r.rec.Fields[i].Value, true
}

func (r *Reader) index(name string) int {
	return slices.IndexFunc(r.rec.Fields, func(f record.Field) bool { return f.Name == name })
}

// Has reports whether the record has a field, whatever its value.
//
//profile:pure
func (r *Reader) Has(name string) bool {
	return r.index(name) >= 0
}

// Missing notes that a field the record needs is not there.
func (r *Reader) Missing(name string) {
	if r.missing == nil {
		r.missing = problem.MissingField{Name: name}
	}
}

// ErrSoFar returns the problem of the fields read up to now, if any.
//
//profile:pure
func (r *Reader) ErrSoFar() problem.Problem {
	if r.missing != nil {
		return r.missing
	}
	return r.bad
}

// Err returns the problem of the record, if any. A field that was never asked
// for is unknown, and comes before the others.
//
//profile:pure
func (r *Reader) Err() problem.Problem {
	for _, f := range r.rec.Fields {
		if !slices.Contains(r.known, f.Name) {
			return problem.UnknownField{Name: f.Name}
		}
	}
	return r.ErrSoFar()
}

const (
	maxIDLength    = 24
	maxTextLength  = 60
	maxCountDigits = 9
)

// ID reads 1 to 24 lower-case letters, digits and hyphens, no hyphen first.
//
//profile:pure
func ID[T ~string](s string) (T, bool) {
	valid := s != "" && len(s) <= maxIDLength && s[0] != '-' &&
		strings.Trim(s, "abcdefghijklmnopqrstuvwxyz0123456789-") == ""
	return T(s), valid
}

// Text reads 1 to 60 characters.
//
//profile:pure
func Text(s string) (string, bool) {
	return s, s != "" && len(s) <= maxTextLength
}

// Count reads a whole number of 1 to 9 digits.
//
//profile:pure
func Count(s string) (int64, bool) {
	if !money.IsDigits(s) || len(s) > maxCountDigits {
		return 0, false
	}
	n, err := strconv.ParseInt(s, 10, 64)
	return n, err == nil
}

// CountIn returns a parser of counts from low to high.
//
//profile:pure
func CountIn(low, high int) Parser[int] {
	return func(s string) (int, bool) {
		n, ok := Count(s)
		return int(n), ok && int64(low) <= n && n <= int64(high)
	}
}

// PositiveCount reads a count of 1 or more.
//
//profile:pure
func PositiveCount(s string) (int64, bool) {
	n, ok := Count(s)
	return n, ok && n >= 1
}

// Flag reads yes or no.
//
//profile:pure
func Flag(s string) (bool, bool) {
	return s == "yes", s == "yes" || s == "no"
}

// Tier is a rate for the units up to and including a bound.
type Tier struct {
	Bound int64 // Unbounded for the last tier
	Rate  money.Rate
}

// Unbounded is the bound of the last tier. No quantity reaches it.
const Unbounded int64 = 1<<63 - 1

// Tiers reads parts such as 100:0.05,*:0.03, with rising bounds and * as the
// last bound only.
//
//profile:pure
func Tiers(s string) ([]Tier, bool) {
	parts := strings.Split(s, ",")
	tiers := make([]Tier, 0, len(parts))
	below := int64(0)
	for i, part := range parts {
		boundText, rateText, _ := strings.Cut(part, ":")
		rate, ok := money.ParseRate(rateText)
		if !ok {
			return nil, false
		}
		bound := Unbounded
		if isLast := i == len(parts)-1; !isLast {
			bound, ok = Count(boundText)
			if !ok || bound <= below {
				return nil, false
			}
		} else if boundText != "*" {
			return nil, false
		}
		tiers = append(tiers, Tier{Bound: bound, Rate: rate})
		below = bound
	}
	return tiers, true
}
