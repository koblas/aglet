// Package catalog has what can be sold and how it is priced, and reads it from
// the records of catalog.txt.
package catalog

import (
	"slices"

	"tariff/internal/money"
	"tariff/internal/record"
)

type (
	// MeterID names a meter.
	MeterID string
	// PlanID names a plan.
	PlanID string
	// CouponID names a coupon.
	CouponID string
	// Region is the two capital letters of a tax region.
	Region string
)

// The kinds of record that other records refer to.
const (
	KindMeter  = "meter"
	KindPlan   = "plan"
	KindCoupon = "coupon"
)

const (
	kindCharge = "charge"
	kindTax    = "tax"
)

// Aggregation is how a meter turns usage records into one quantity.
type Aggregation int

// The aggregations.
const (
	Sum Aggregation = iota
	Max
	Last
)

//profile:pure
func (a Aggregation) String() string {
	switch a {
	case Max:
		return "max"
	case Last:
		return "last"
	case Sum:
	}
	return "sum"
}

// Meter is something that is measured.
type Meter struct {
	ID          MeterID
	Name        string
	Unit        string
	Aggregation Aggregation
}

// Plan is something an account subscribes to. Fee is for one seat and a full
// month; Minimum is the least that a full month's usage costs.
type Plan struct {
	ID        PlanID
	Name      string
	Fee       money.Cents
	TrialDays int
	Minimum   money.Cents
}

// Charge prices the usage of a meter under a plan.
type Charge struct {
	Plan     PlanID
	Meter    MeterID
	Included int64
	Model    Model
}

// CouponScope is the lines of an invoice that a coupon works on.
type CouponScope int

// The coupon scopes.
const (
	ScopeAll CouponScope = iota
	ScopeFees
	ScopeUsage
)

// Coupon is a discount that an account can redeem. Months is how long it
// counts, or 0 when it has no end.
type Coupon struct {
	ID     CouponID
	Value  CouponValue
	Scope  CouponScope
	Months int
}

// CouponValue is what a coupon takes off: a PercentOff or an AmountOff.
//
//sumtype:decl
type CouponValue interface{ isCouponValue() }

// PercentOff takes a share of the lines in scope.
type PercentOff money.Percent

// AmountOff takes a fixed amount.
type AmountOff money.Cents

func (PercentOff) isCouponValue() {}
func (AmountOff) isCouponValue()  {}

// Tax is the tax of a region.
type Tax struct {
	Region Region
	Name   string
	Rate   money.Percent
}

// Entry is a record of the catalog: a Meter, Plan, Charge, Coupon or Tax.
//
//sumtype:decl
type Entry interface {
	// Key returns what the entry is known by. No two entries share one.
	Key() record.Key
	// References returns what the entry needs to exist.
	References() []record.Key
	addTo(*Catalog)
}

// Key implements Entry.
//
//profile:pure
func (m Meter) Key() record.Key { return record.Key{Kind: KindMeter, ID: string(m.ID)} }

// Key implements Entry.
//
//profile:pure
func (p Plan) Key() record.Key { return record.Key{Kind: KindPlan, ID: string(p.ID)} }

// Key implements Entry.
//
//profile:pure
func (c Charge) Key() record.Key {
	return record.Key{Kind: kindCharge, ID: string(c.Plan) + "/" + string(c.Meter)}
}

// Key implements Entry.
//
//profile:pure
func (c Coupon) Key() record.Key { return record.Key{Kind: KindCoupon, ID: string(c.ID)} }

// Key implements Entry.
//
//profile:pure
func (t Tax) Key() record.Key { return record.Key{Kind: kindTax, ID: string(t.Region)} }

// References implements Entry.
//
//profile:pure
func (Meter) References() []record.Key { return nil }

// References implements Entry.
//
//profile:pure
func (Plan) References() []record.Key { return nil }

// References implements Entry.
//
//profile:pure
func (c Charge) References() []record.Key {
	return []record.Key{
		{Kind: KindPlan, ID: string(c.Plan)},
		{Kind: KindMeter, ID: string(c.Meter)},
	}
}

// References implements Entry.
//
//profile:pure
func (Coupon) References() []record.Key { return nil }

// References implements Entry.
//
//profile:pure
func (Tax) References() []record.Key { return nil }

func (m Meter) addTo(to *Catalog)  { to.meters[m.ID] = m }
func (p Plan) addTo(to *Catalog)   { to.plans[p.ID] = p }
func (c Charge) addTo(to *Catalog) { to.charges[c.Plan] = append(to.charges[c.Plan], c) }
func (c Coupon) addTo(to *Catalog) { to.coupons[c.ID] = c }
func (t Tax) addTo(to *Catalog)    { to.taxes[t.Region] = t }

// Catalog is all entries, found by their ids. Its references are known to
// lead somewhere, so looking up an id that the input holds cannot fail.
type Catalog struct {
	meters  map[MeterID]Meter
	plans   map[PlanID]Plan
	charges map[PlanID][]Charge
	coupons map[CouponID]Coupon
	taxes   map[Region]Tax
}

// New makes a catalog of entries that have been checked: their keys differ
// and what they refer to is among them.
//
//profile:pure
func New(entries []Entry) *Catalog {
	c := &Catalog{
		meters:  make(map[MeterID]Meter),
		plans:   make(map[PlanID]Plan),
		charges: make(map[PlanID][]Charge),
		coupons: make(map[CouponID]Coupon),
		taxes:   make(map[Region]Tax),
	}
	for _, e := range entries {
		e.addTo(c)
	}
	return c
}

// Meter returns a meter.
//
//profile:pure
func (c *Catalog) Meter(id MeterID) Meter { return c.meters[id] }

// Plan returns a plan.
//
//profile:pure
func (c *Catalog) Plan(id PlanID) Plan { return c.plans[id] }

// Charges returns the charges of a plan, in the order of the file.
//
//profile:pure
func (c *Catalog) Charges(id PlanID) []Charge { return slices.Clone(c.charges[id]) }

// Coupon returns a coupon.
//
//profile:pure
func (c *Catalog) Coupon(id CouponID) Coupon { return c.coupons[id] }

// Tax returns the tax of a region, if it has one.
//
//profile:pure
func (c *Catalog) Tax(region Region) (Tax, bool) {
	t, ok := c.taxes[region]
	return t, ok
}

// Size is how many entries of each kind a catalog holds.
type Size struct {
	Meters, Plans, Charges, Coupons, Taxes int
}

// Size counts the entries.
//
//profile:pure
func (c *Catalog) Size() Size {
	size := Size{
		Meters:  len(c.meters),
		Plans:   len(c.plans),
		Coupons: len(c.coupons),
		Taxes:   len(c.taxes),
	}
	for _, charges := range c.charges {
		size.Charges += len(charges)
	}
	return size
}
