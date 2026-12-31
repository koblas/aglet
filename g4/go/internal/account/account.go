// Package account has the accounts, what happens to them and the alerts they
// set, and reads these from the records of accounts.txt.
package account

import (
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/money"
	"tariff/internal/record"
)

// ID names an account.
type ID string

// AlertID names an alert.
type AlertID string

// KindAccount is the kind of record that defines an account.
const KindAccount = "account"

const kindAlert = "alert"

// Account is a customer. TermDays is how long after its issue an invoice is
// payable.
type Account struct {
	ID       ID
	Name     string
	Region   catalog.Region
	Exempt   bool
	TermDays int
}

// Alert watches an account's use of a meter within a month.
type Alert struct {
	ID      AlertID
	Account ID
	Meter   catalog.MeterID
	Above   int64
}

// Event is something that happens to an account on a day.
type Event struct {
	Account ID
	On      calendar.Date
	Action  Action
}

// Action is what an event does: Subscribe, Change, Cancel, Redeem, Credit,
// Extra or Payment.
//
//sumtype:decl
type Action interface {
	// references returns what the action needs to exist, beside the account.
	references() []record.Key
}

type (
	// Subscribe starts a subscription.
	Subscribe struct {
		Plan  catalog.PlanID
		Seats int
	}
	// Change gives the subscription a new plan, new seats or both. An empty
	// plan or 0 seats leaves that as it was.
	Change struct {
		Plan  catalog.PlanID
		Seats int
	}
	// Cancel ends the subscription. The day is the first not charged.
	Cancel struct{}
	// Redeem makes a coupon count from the month of the day.
	Redeem struct{ Coupon catalog.CouponID }
	// Credit is an amount that later invoices use up. Note may be empty.
	Credit struct {
		Amount money.Cents
		Note   string
	}
	// Extra is a charge made once.
	Extra struct {
		Amount money.Cents
		Text   string
	}
	// Payment is money received.
	Payment struct{ Amount money.Cents }
)

func (a Subscribe) references() []record.Key { return planReference(a.Plan) }
func (a Change) references() []record.Key {
	if a.Plan == "" {
		return nil
	}
	return planReference(a.Plan)
}
func (Cancel) references() []record.Key { return nil }
func (a Redeem) references() []record.Key {
	return []record.Key{{Kind: catalog.KindCoupon, ID: string(a.Coupon)}}
}
func (Credit) references() []record.Key  { return nil }
func (Extra) references() []record.Key   { return nil }
func (Payment) references() []record.Key { return nil }

func planReference(id catalog.PlanID) []record.Key {
	return []record.Key{{Kind: catalog.KindPlan, ID: string(id)}}
}

// Reference returns the key that refers to the account id.
//
//profile:pure
func Reference(id ID) record.Key {
	return record.Key{Kind: KindAccount, ID: string(id)}
}

// Entry is a record of accounts.txt: an Account, Alert or Event.
//
//sumtype:decl
type Entry interface {
	// References returns what the entry needs to exist.
	References() []record.Key
	isEntry()
}

func (Account) isEntry() {}
func (Alert) isEntry()   {}
func (Event) isEntry()   {}

// Key returns what the account is known by.
//
//profile:pure
func (a Account) Key() record.Key { return Reference(a.ID) }

// Key returns what the alert is known by.
//
//profile:pure
func (a Alert) Key() record.Key { return record.Key{Kind: kindAlert, ID: string(a.ID)} }

// References implements Entry.
//
//profile:pure
func (Account) References() []record.Key { return nil }

// References implements Entry.
//
//profile:pure
func (a Alert) References() []record.Key {
	return []record.Key{Reference(a.Account), {Kind: catalog.KindMeter, ID: string(a.Meter)}}
}

// References implements Entry.
//
//profile:pure
func (e Event) References() []record.Key {
	return append([]record.Key{Reference(e.Account)}, e.Action.references()...)
}
