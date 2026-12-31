// Package reminder writes letters to the accounts that are late.
package reminder

import (
	"fmt"

	"tariff/internal/account"
	"tariff/internal/aging"
	"tariff/internal/calendar"
	"tariff/internal/money"
	"tariff/internal/table"
)

const (
	warningDays = 14 // from a warning to the day to pay by
	suspendDays = 7  // from the last letter to the suspension
)

// Letter is a letter to one account. Late has a row for each late invoice.
type Letter struct {
	To        account.Account
	Date      calendar.Date
	Paragraph string
	Late      table.Table
}

// Write returns the letter that an account's standing calls for, if any.
//
//profile:pure
func Write(to account.Account, standing aging.Standing) (Letter, bool) {
	if standing.Stage == aging.OK {
		return Letter{}, false
	}
	late := table.Table{Columns: []table.Column{
		table.Left("invoice"), table.Left("payable"), table.Right("days late"), table.Right("open"),
	}}
	var total money.Cents
	mostLate := 0
	for _, open := range standing.Late() {
		late.Rows = append(late.Rows, []table.Cell{
			table.Text(open.Invoice.Number()), table.Text(open.Invoice.Payable().String()),
			table.Count(open.DaysLate), table.Amount(open.Amount),
		})
		total += open.Amount
		mostLate = max(mostLate, open.DaysLate)
	}
	late.Total = []table.Cell{table.Text("total"), table.Empty{}, table.Empty{}, table.Amount(total)}
	return Letter{
		To:        to,
		Date:      standing.Day,
		Paragraph: paragraph(to.Name, standing, total, mostLate),
		Late:      late,
	}, true
}

func paragraph(name string, standing aging.Standing, late money.Cents, days int) string {
	switch standing.Stage {
	case aging.Reminder:
		return fmt.Sprintf("Dear %s, %s of your account is past the day it was payable. "+
			"If you have paid in the last few days, please ignore this letter.", name, late)
	case aging.Warning:
		return fmt.Sprintf("Dear %s, %s of your account is up to %d days late. "+
			"Please pay it by %s to keep your plan running.",
			name, late, days, standing.Day+warningDays)
	case aging.OK, aging.Suspend:
	}
	return fmt.Sprintf("Dear %s, %s of your account is up to %d days late. "+
		"Your plan will be suspended on %s unless the full amount reaches us before that day.",
		name, late, days, standing.Day+suspendDays)
}
