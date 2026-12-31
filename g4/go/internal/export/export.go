// Package export writes tables as CSV and JSON, without their total rows.
//
// The standard encoders are not used: encoding/csv quotes more cells than the
// format here does, and encoding/json neither keeps the order of the columns
// nor the decimals of an amount.
package export

import (
	"strings"

	"tariff/internal/table"
)

// CSV returns a line for the header and one for each row.
//
//profile:pure
func CSV(t table.Table) string {
	var out strings.Builder
	header := make([]string, len(t.Columns))
	for i, c := range t.Columns {
		header[i] = csvText(c.Name)
	}
	writeRow := func(cells []string) {
		out.WriteString(strings.Join(cells, ","))
		out.WriteByte('\n')
	}
	writeRow(header)
	for _, row := range t.Rows {
		cells := make([]string, len(row))
		for i, cell := range row {
			cells[i] = csvCell(cell)
		}
		writeRow(cells)
	}
	return out.String()
}

func csvCell(cell table.Cell) string {
	switch c := cell.(type) {
	case table.Empty:
		return ""
	case table.Text:
		return csvText(string(c))
	case table.Count, table.Amount, table.Deduction, table.Change:
	}
	return number(cell)
}

func csvText(s string) string {
	if !strings.ContainsAny(s, `,"`) {
		return s
	}
	return `"` + strings.ReplaceAll(s, `"`, `""`) + `"`
}

// JSON returns an array with one object for each row.
//
//profile:pure
func JSON(t table.Table) string {
	if len(t.Rows) == 0 {
		return "[]\n"
	}
	objects := make([]string, len(t.Rows))
	for i, row := range t.Rows {
		members := make([]string, len(row))
		for j, cell := range row {
			members[j] = jsonText(t.Columns[j].Name) + ": " + jsonCell(cell)
		}
		objects[i] = "  {" + strings.Join(members, ", ") + "}"
	}
	return "[\n" + strings.Join(objects, ",\n") + "\n]\n"
}

func jsonCell(cell table.Cell) string {
	switch c := cell.(type) {
	case table.Empty:
		return "null"
	case table.Text:
		return jsonText(string(c))
	case table.Count, table.Amount, table.Deduction, table.Change:
	}
	return number(cell)
}

func jsonText(s string) string {
	return `"` + strings.NewReplacer(`"`, `\"`, `\`, `\\`).Replace(s) + `"`
}

// number returns a cell that is a number as the table shows it, but for the
// plus of a change.
func number(cell table.Cell) string {
	if c, ok := cell.(table.Change); ok {
		return table.Amount(c).String()
	}
	return cell.String()
}
