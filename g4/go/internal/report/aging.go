package report

import (
	"tariff/internal/aging"
	"tariff/internal/calendar"
	"tariff/internal/dataset"
	"tariff/internal/ledger"
	"tariff/internal/table"
)

func agingRows(data *dataset.Dataset, books *ledger.Ledger, period calendar.Period) table.Table {
	t := table.Table{Columns: []table.Column{table.Left("account")}}
	for bucket := range aging.Bucket(aging.BucketCount) {
		t.Columns = append(t.Columns, table.Right(bucket.String()))
	}
	t.Columns = append(t.Columns, table.Right("prepaid"), table.Left("stage"))

	var total aging.Standing
	for _, a := range data.Accounts {
		invoices := books.History(a.ID)
		if len(invoices) == 0 {
			continue
		}
		standing := aging.StandingAt(period, invoices, data.Events[a.ID])
		t.Rows = append(t.Rows, agingRow(table.Text(a.ID), standing, table.Text(standing.Stage.String())))
		for bucket, amount := range standing.Buckets {
			total.Buckets[bucket] += amount
		}
		total.Prepaid += standing.Prepaid
	}
	t.Total = agingRow(table.Text("total"), total, table.Empty{})
	return t
}

func agingRow(name table.Cell, standing aging.Standing, stage table.Cell) []table.Cell {
	row := []table.Cell{name}
	for _, amount := range standing.Buckets {
		row = append(row, table.Amount(amount))
	}
	return append(row, table.Amount(standing.Prepaid), stage)
}
