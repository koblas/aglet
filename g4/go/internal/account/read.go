package account

import (
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/fields"
	"tariff/internal/money"
	"tariff/internal/problem"
	"tariff/internal/record"
)

const (
	defaultTermDays = 30
	maxTermDays     = 365
	maxSeats        = 9999
)

// Read reads one record of accounts.txt.
func Read(rec record.Record) (Entry, problem.Problem) {
	r := fields.NewReader(rec)
	var entry Entry
	switch rec.Kind {
	case KindAccount:
		entry = readAccount(r)
	case kindAlert:
		entry = readAlert(r)
	default:
		readAction, ok := actionReader(rec.Kind)
		if !ok {
			return nil, problem.UnknownKind{Kind: rec.Kind}
		}
		entry = Event{
			Account: fields.Required(r, "account", fields.ID[ID]),
			On:      fields.Required(r, "on", calendar.ParseDate),
			Action:  readAction(r),
		}
	}
	if err := r.Err(); err != nil {
		return nil, err
	}
	return entry, nil
}

func readAccount(r *fields.Reader) Account {
	return Account{
		ID:       fields.Required(r, "id", fields.ID[ID]),
		Name:     fields.Required(r, "name", fields.Text),
		Region:   fields.Required(r, "region", catalog.ParseRegion),
		Exempt:   fields.Optional(r, "exempt", fields.Flag, false),
		TermDays: fields.Optional(r, "terms", fields.CountIn(0, maxTermDays), defaultTermDays),
	}
}

func readAlert(r *fields.Reader) Alert {
	return Alert{
		ID:      fields.Required(r, "id", fields.ID[AlertID]),
		Account: fields.Required(r, "account", fields.ID[ID]),
		Meter:   fields.Required(r, "meter", fields.ID[catalog.MeterID]),
		Above:   fields.Required(r, "above", fields.Count),
	}
}

// actionReader returns what reads the fields of an event beyond its account
// and date.
func actionReader(kind string) (func(*fields.Reader) Action, bool) {
	switch kind {
	case "subscribe":
		return readSubscribe, true
	case "change":
		return readChange, true
	case "cancel":
		return func(*fields.Reader) Action { return Cancel{} }, true
	case "redeem":
		return readRedeem, true
	case "credit":
		return readCredit, true
	case "extra":
		return readExtra, true
	case "payment":
		return readPayment, true
	default:
		return nil, false
	}
}

func readSubscribe(r *fields.Reader) Action {
	return Subscribe{
		Plan:  fields.Required(r, "plan", fields.ID[catalog.PlanID]),
		Seats: fields.Optional(r, "seats", fields.CountIn(1, maxSeats), 1),
	}
}

func readChange(r *fields.Reader) Action {
	if !r.Has("plan") && !r.Has("seats") {
		r.Missing("plan")
	}
	return Change{
		Plan:  fields.Optional(r, "plan", fields.ID[catalog.PlanID], ""),
		Seats: fields.Optional(r, "seats", fields.CountIn(1, maxSeats), 0),
	}
}

func readRedeem(r *fields.Reader) Action {
	return Redeem{Coupon: fields.Required(r, "coupon", fields.ID[catalog.CouponID])}
}

func readCredit(r *fields.Reader) Action {
	return Credit{
		Amount: fields.Required(r, "amount", money.ParseCents),
		Note:   fields.Optional(r, "note", fields.Text, ""),
	}
}

func readExtra(r *fields.Reader) Action {
	return Extra{
		Amount: fields.Required(r, "amount", money.ParseCents),
		Text:   fields.Required(r, "text", fields.Text),
	}
}

func readPayment(r *fields.Reader) Action {
	return Payment{Amount: fields.Required(r, "amount", money.ParseCents)}
}
