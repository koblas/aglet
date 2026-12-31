package catalog

import (
	"strings"

	"tariff/internal/fields"
	"tariff/internal/money"
	"tariff/internal/problem"
	"tariff/internal/record"
)

const (
	maxTrialDays    = 365
	maxCouponMonths = 120
)

// Read reads one record of catalog.txt.
func Read(rec record.Record) (Entry, problem.Problem) {
	r := fields.NewReader(rec)
	var entry Entry
	switch rec.Kind {
	case KindMeter:
		entry = readMeter(r)
	case KindPlan:
		entry = readPlan(r)
	case kindCharge:
		// The model decides which fields there are, so its problems come
		// before those of the other fields.
		model := fields.Required(r, "model", parseModelKind)
		if err := r.ErrSoFar(); err != nil {
			return nil, err
		}
		entry = readCharge(r, model)
	case KindCoupon:
		entry = readCoupon(r)
	case kindTax:
		entry = readTax(r)
	default:
		return nil, problem.UnknownKind{Kind: rec.Kind}
	}
	if err := r.Err(); err != nil {
		return nil, err
	}
	return entry, nil
}

func readMeter(r *fields.Reader) Meter {
	return Meter{
		ID:          fields.Required(r, "id", fields.ID[MeterID]),
		Name:        fields.Required(r, "name", fields.Text),
		Unit:        fields.Required(r, "unit", fields.ID[string]),
		Aggregation: fields.Optional(r, "agg", parseAggregation, Sum),
	}
}

func readPlan(r *fields.Reader) Plan {
	return Plan{
		ID:        fields.Required(r, "id", fields.ID[PlanID]),
		Name:      fields.Required(r, "name", fields.Text),
		Fee:       fields.Required(r, "fee", money.ParseCents),
		TrialDays: fields.Optional(r, "trial", fields.CountIn(0, maxTrialDays), 0),
		Minimum:   fields.Optional(r, "minimum", money.ParseCents, 0),
	}
}

// modelReader reads the fields that one price model has.
type modelReader func(*fields.Reader) Model

func readCharge(r *fields.Reader, readModel modelReader) Charge {
	return Charge{
		Plan:     fields.Required(r, "plan", fields.ID[PlanID]),
		Meter:    fields.Required(r, "meter", fields.ID[MeterID]),
		Model:    readModel(r),
		Included: fields.Optional(r, "included", fields.Count, 0),
	}
}

func parseModelKind(s string) (modelReader, bool) {
	switch s {
	case "flat":
		return func(r *fields.Reader) Model {
			return Flat{Rate: fields.Required(r, "rate", money.ParseRate)}
		}, true
	case "graduated":
		return func(r *fields.Reader) Model {
			return Graduated{Tiers: fields.Required(r, "tiers", fields.Tiers)}
		}, true
	case "volume":
		return func(r *fields.Reader) Model {
			return Volume{Tiers: fields.Required(r, "tiers", fields.Tiers)}
		}, true
	case "package":
		return func(r *fields.Reader) Model {
			return Package{
				Size:  fields.Required(r, "size", fields.PositiveCount),
				Price: fields.Required(r, "price", money.ParseCents),
			}
		}, true
	default:
		return nil, false
	}
}

func readCoupon(r *fields.Reader) Coupon {
	return Coupon{
		ID:     fields.Required(r, "id", fields.ID[CouponID]),
		Value:  readCouponValue(r),
		Scope:  fields.Optional(r, "scope", parseScope, ScopeAll),
		Months: fields.Optional(r, "months", fields.CountIn(1, maxCouponMonths), 0),
	}
}

func readCouponValue(r *fields.Reader) CouponValue {
	var none CouponValue = AmountOff(0) // while the record has a problem
	parseValue := fields.Required(r, "kind", parseCouponKind)
	if parseValue == nil {
		// The kind is what is wrong, whatever the value holds.
		parseValue = func(string) (CouponValue, bool) { return none, true }
	}
	return fields.RequiredOr(r, "value", parseValue, none)
}

func parseCouponKind(s string) (fields.Parser[CouponValue], bool) {
	switch s {
	case "percent":
		return func(s string) (CouponValue, bool) {
			p, ok := money.ParsePercent(s)
			return PercentOff(p), ok
		}, true
	case "amount":
		return func(s string) (CouponValue, bool) {
			c, ok := money.ParseCents(s)
			return AmountOff(c), ok
		}, true
	default:
		return nil, false
	}
}

func readTax(r *fields.Reader) Tax {
	return Tax{
		Region: fields.Required(r, "region", ParseRegion),
		Name:   fields.Required(r, "name", fields.Text),
		Rate:   fields.Required(r, "rate", money.ParsePercent),
	}
}

// ParseRegion reads two capital letters.
//
//profile:pure
func ParseRegion(s string) (Region, bool) {
	return Region(s), len(s) == 2 && strings.Trim(s, "ABCDEFGHIJKLMNOPQRSTUVWXYZ") == ""
}

func parseAggregation(s string) (Aggregation, bool) {
	for _, a := range []Aggregation{Sum, Max, Last} {
		if s == a.String() {
			return a, true
		}
	}
	return Sum, false
}

func parseScope(s string) (CouponScope, bool) {
	switch s {
	case "all":
		return ScopeAll, true
	case "fees":
		return ScopeFees, true
	case "usage":
		return ScopeUsage, true
	default:
		return ScopeAll, false
	}
}
