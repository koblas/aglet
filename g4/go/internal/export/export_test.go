package export

import (
	"testing"

	"tariff/internal/table"
)

var sample = table.Table{
	Columns: []table.Column{table.Left("name"), table.Right("amount"), table.Right("days late")},
	Rows: [][]table.Cell{
		{table.Text(`a, "b" \`), table.Change(150), table.Count(3)},
		{table.Empty{}, table.Deduction(0), table.Empty{}},
	},
	Total: []table.Cell{table.Text("total"), table.Amount(0), table.Empty{}},
}

func TestCSV(t *testing.T) {
	const want = "name,amount,days late\n\"a, \"\"b\"\" \\\",1.50,3\n,-0.00,\n"
	if got := CSV(sample); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}

func TestJSON(t *testing.T) {
	const want = `[
  {"name": "a, \"b\" \\", "amount": 1.50, "days late": 3},
  {"name": null, "amount": -0.00, "days late": null}
]
`
	if got := JSON(sample); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
	if got := JSON(table.Table{Columns: sample.Columns, Total: sample.Total}); got != "[]\n" {
		t.Errorf("without rows: got %q", got)
	}
}

func TestCSVQuotesOnlyWhereItMust(t *testing.T) {
	plain := table.Table{Columns: sample.Columns, Rows: [][]table.Cell{{table.Text("c"), table.Deduction(0), table.Count(7)}}}
	if got, want := CSV(plain), "name,amount,days late\nc,-0.00,7\n"; got != want {
		t.Errorf("got %q, want %q", got, want)
	}
	if got, want := CSV(table.Table{Columns: sample.Columns, Total: sample.Total}), "name,amount,days late\n"; got != want {
		t.Errorf("without rows: got %q, want %q", got, want)
	}
}
