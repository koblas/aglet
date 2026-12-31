package table

import "testing"

func TestString(t *testing.T) {
	table := Table{
		Columns: []Column{Left("name"), Right("n"), Left("note")},
		Rows: [][]Cell{
			{Text("a"), Count(100), Text("x ")},
			{Text("longer"), Empty{}, Empty{}},
		},
		Total: []Cell{Text("total"), Count(5), Empty{}},
	}
	const want = "name      n  note\na       100  x\nlonger    -  -\ntotal     5  -\n"
	if got := table.String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
	if len(table.Rows) != 2 {
		t.Error("laying out changed the rows")
	}
}

func TestBodyIgnoresTheHeader(t *testing.T) {
	table := Table{Columns: []Column{Left("wide header"), Right("")}, Rows: [][]Cell{{Text("a"), Amount(100)}, {Text("bc"), Deduction(5)}}}
	const want = "a    1.00\nbc  -0.05\n"
	if got := table.Body(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
}

func TestCells(t *testing.T) {
	for want, cell := range map[string]Cell{
		"-0.00": Deduction(0), "0.00": Change(0), "+0.01": Change(1), "-0.01": Change(-1), "-1.00": Amount(-100), "7": Count(7), "-": Empty{},
	} {
		if got := cell.String(); got != want {
			t.Errorf("%T: got %q, want %q", cell, got, want)
		}
	}
}

func TestWidths(t *testing.T) {
	columns := []Column{Left("name"), Right("amount"), Left("note")}
	table := Table{
		Columns: columns,
		Rows: [][]Cell{
			{Text("a longer name"), Amount(5), Text("x")},
			{Text("b"), Change(120_000), Empty{}},
			{Text("c"), Deduction(0), Text("")},
		},
		Total: []Cell{Text("total"), Count(7), Empty{}},
	}
	const want = "name             amount  note\na longer name      0.05  x\nb              +1200.00  -\nc                 -0.00\ntotal                 7  -\n"
	if got := table.String(); got != want {
		t.Errorf("got\n%s\nwant\n%s", got, want)
	}
	if got := (Table{Columns: columns}).String(); got != "name  amount  note\n" {
		t.Errorf("without rows: got %q", got)
	}
}
