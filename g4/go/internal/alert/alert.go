// Package alert finds the day on which an account's use of a meter passes the
// limit of an alert.
package alert

import (
	"tariff/internal/account"
	"tariff/internal/calendar"
	"tariff/internal/usage"
)

// Reached is an alert that was reached in a month.
type Reached struct {
	Alert    account.Alert
	On       calendar.Date
	Quantity int64 // the sum at the end of the month
}

// Check adds up the month's usage that an alert watches, and reports whether
// it was reached.
//
//profile:pure
func Check(a account.Alert, log *usage.Log, period calendar.Period) (Reached, bool) {
	reached := Reached{Alert: a}
	passed := false
	for _, r := range log.Of(a.Account, a.Meter, period.First(), (period + 1).First()) {
		reached.Quantity += r.Quantity
		if !passed && reached.Quantity > a.Above {
			reached.On = r.On
			passed = true
		}
	}
	return reached, passed
}
