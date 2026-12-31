package report

import (
	"tariff/internal/catalog"
	"tariff/internal/discount"
	"tariff/internal/invoice"
	"tariff/internal/table"
)

// planRevenue is what the lines of one plan bring in.
type planRevenue struct {
	accounts int
	lines    []invoice.Line
}

func revenueRows(invoices []*invoice.Invoice) table.Table {
	// Extra lines have no plan and are kept under the empty id, which sorts
	// before all others.
	plans := make(map[catalog.PlanID]*planRevenue)
	var total discount.Subtotals
	for _, inv := range invoices {
		seen := make(map[catalog.PlanID]bool)
		for _, line := range inv.Lines {
			id, _ := invoice.PlanOf(line)
			plan := entry(plans, id)
			plan.lines = append(plan.lines, line)
			if !seen[id] {
				seen[id] = true
				plan.accounts++
			}
		}
		total = total.Plus(inv.Subtotals())
	}

	t := table.Table{Columns: []table.Column{
		table.Left("plan"), table.Right("accounts"), table.Right("fees"),
		table.Right("usage"), table.Right("extra"), table.Right("total"),
	}}
	for _, id := range sortedKeys(plans) {
		plan := entry(plans, id)
		var name table.Cell = table.Text(id)
		if id == "" {
			name = table.Empty{}
		}
		t.Rows = append(t.Rows, revenueRow(name, plan.accounts, invoice.Subtotals(plan.lines)))
	}
	t.Total = revenueRow(table.Text("total"), len(invoices), total)
	return t
}

func revenueRow(name table.Cell, accounts int, sums discount.Subtotals) []table.Cell {
	return []table.Cell{
		name, table.Count(accounts), table.Amount(sums.Fees),
		table.Amount(sums.Usage), table.Amount(sums.Extra), table.Amount(sums.All()),
	}
}
