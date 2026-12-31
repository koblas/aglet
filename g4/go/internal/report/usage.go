package report

import (
	"tariff/internal/calendar"
	"tariff/internal/catalog"
	"tariff/internal/dataset"
	"tariff/internal/invoice"
	"tariff/internal/ledger"
	"tariff/internal/money"
	"tariff/internal/table"
)

// meterUsage is the use of one meter by all accounts.
type meterUsage struct {
	records, unrated   int
	quantity, billable int64
	amount             money.Cents
}

func usageRows(data *dataset.Dataset, books *ledger.Ledger, period calendar.Period) table.Table {
	meters := make(map[catalog.MeterID]*meterUsage)
	for _, r := range data.Usage.Between(period.First(), (period + 1).First()) {
		entry(meters, r.Meter).records++
	}
	for _, r := range books.Unrated(period) {
		entry(meters, r.Meter).unrated++
	}
	for _, inv := range books.Invoices(period) {
		for _, line := range inv.Lines {
			if l, ok := line.(invoice.UsageLine); ok {
				meter := entry(meters, l.Meter.ID)
				meter.quantity += l.Usage.Quantity
				meter.billable += l.Usage.Billable
				meter.amount += l.Cost()
			}
		}
	}

	t := table.Table{Columns: []table.Column{
		table.Left("meter"), table.Right("records"), table.Right("quantity"),
		table.Right("billable"), table.Right("amount"), table.Right("unrated"),
	}}
	var total meterUsage
	for _, id := range sortedKeys(meters) {
		m := entry(meters, id)
		t.Rows = append(t.Rows, []table.Cell{
			table.Text(id), table.Count(m.records), table.Count(m.quantity),
			table.Count(m.billable), table.Amount(m.amount), table.Count(m.unrated),
		})
		total.records += m.records
		total.amount += m.amount
		total.unrated += m.unrated
	}
	t.Total = []table.Cell{
		table.Text("total"), table.Count(total.records), table.Empty{},
		table.Empty{}, table.Amount(total.amount), table.Count(total.unrated),
	}
	return t
}
