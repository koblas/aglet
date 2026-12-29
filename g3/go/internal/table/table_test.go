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
