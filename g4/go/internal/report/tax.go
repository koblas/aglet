package report

import (
	"tariff/internal/catalog"
	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/table"
)

// regionTax is the invoices of one region added up. Exempt is the taxable
// amounts of the accounts that are exempt, taxable those of the others.
type regionTax struct {
	taxable, exempt, tax money.Cents
}

func taxRows(taxes *catalog.Catalog, invoices []*invoice.Invoice) table.Table {
	regions := make(map[catalog.Region]*regionTax)
	for _, inv := range invoices {
		region := entry(regions, inv.Account.Region)
		if inv.Account.Exempt {
			region.exempt += inv.Taxable
		} else {
			region.taxable += inv.Taxable
		}
		region.tax += inv.TaxAmount()
	}

	t := table.Table{Columns: []table.Column{
		table.Left("region"), table.Left("name"), table.Right("rate"),
		table.Right("taxable"), table.Right("exempt"), table.Right("tax"),
	}}
	var total regionTax
	for _, id := range sortedKeys(regions) {
		var name, rate table.Cell = table.Empty{}, table.Empty{}
		if tax, ok := taxes.Tax(id); ok {
			name, rate = table.Text(tax.Name), table.Text(tax.Rate.String())
		}
		sums := *entry(regions, id)
		t.Rows = append(t.Rows, taxRow(table.Text(id), name, rate, sums))
		total.taxable += sums.taxable
		total.exempt += sums.exempt
		total.tax += sums.tax
	}
	t.Total = taxRow(table.Text("total"), table.Empty{}, table.Empty{}, total)
	return t
}

func taxRow(region, name, rate table.Cell, sums regionTax) []table.Cell {
	return []table.Cell{
		region, name, rate,
		table.Amount(sums.taxable), table.Amount(sums.exempt), table.Amount(sums.tax),
	}
}
