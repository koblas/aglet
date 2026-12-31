package report

import (
	"cmp"
	"slices"

	"tariff/internal/account"
	"tariff/internal/alert"
	"tariff/internal/calendar"
	"tariff/internal/dataset"
	"tariff/internal/table"
)

func alertRows(data *dataset.Dataset, period calendar.Period) table.Table {
	t := table.Table{Columns: []table.Column{
		table.Left("alert"), table.Left("account"), table.Left("meter"),
		table.Right("above"), table.Left("reached"), table.Right("quantity"),
	}}
	alerts := slices.SortedFunc(slices.Values(data.Alerts), func(a, b account.Alert) int {
		return cmp.Compare(a.ID, b.ID)
	})
	for _, a := range alerts {
		reached, ok := alert.Check(a, data.Usage, period)
		if !ok {
			continue
		}
		t.Rows = append(t.Rows, []table.Cell{
			table.Text(a.ID), table.Text(a.Account), table.Text(a.Meter),
			table.Count(a.Above), table.Text(reached.On.String()), table.Count(reached.Quantity),
		})
	}
	return t
}
