// Package table lays out rows of cells as aligned text.
package table

import (
	"slices"
	"strconv"
	"strings"

	"tariff/internal/money"
)

// Cell is one cell of a table: Text, Count, Amount, Deduction, Change or
// Empty. Its String is what the table shows.
//
//sumtype:decl
type Cell interface {
	String() string
	isCell()
}

type (
	// Text is words, or anything else that is not a number.
	Text string
	// Count is a count or a quantity.
	Count int64
	// Amount is an amount of money.
	Amount money.Cents
	// Deduction is an amount taken off. It always shows a minus.
	Deduction money.Cents
	// Change is a difference. It shows a plus when it is above 0.
	Change money.Cents
	// Empty is a cell without a value.
	Empty struct{}
)

func (Text) isCell()      {}
func (Count) isCell()     {}
func (Amount) isCell()    {}
func (Deduction) isCell() {}
func (Change) isCell()    {}
func (Empty) isCell()     {}

//profile:pure
func (c Text) String() string { return string(c) }

//profile:pure
func (c Count) String() string { return strconv.FormatInt(int64(c), 10) }

//profile:pure
func (c Amount) String() string { return money.Cents(c).String() }

//profile:pure
func (c Deduction) String() string { return "-" + money.Cents(c).String() }

//profile:pure
func (Empty) String() string { return "-" }

//profile:pure
func (c Change) String() string {
	if c > 0 {
		return "+" + money.Cents(c).String()
	}
	return money.Cents(c).String()
}

// Column is the name and the alignment of a column.
type Column struct {
	Name  string
	right bool
}

// Left returns a column aligned to the left, for text.
//
//profile:pure
func Left(name string) Column { return Column{Name: name} }

// Right returns a column aligned to the right, for numbers.
//
//profile:pure
func Right(name string) Column { return Column{Name: name, right: true} }

// Table is a header and rows, each with a cell for every column. Total is the
// row after the others, or nil.
type Table struct {
	Columns []Column
	Rows    [][]Cell
	Total   []Cell
}

const gap = "  " // between two columns

// String lays the table out as lines of text, the header first.
//
//profile:pure
func (t Table) String() string {
	header := make([]string, len(t.Columns))
	for i, c := range t.Columns {
		header[i] = c.Name
	}
	return layOut(t.Columns, append([][]string{header}, t.texts()...))
}

// Body lays the table out without its header.
//
//profile:pure
func (t Table) Body() string {
	return layOut(t.Columns, t.texts())
}

func (t Table) texts() [][]string {
	rows := t.Rows
	if t.Total != nil {
		rows = append(slices.Clip(rows), t.Total)
	}
	texts := make([][]string, len(rows))
	for i, row := range rows {
		for _, cell := range row {
			texts[i] = append(texts[i], cell.String())
		}
	}
	return texts
}

func layOut(columns []Column, rows [][]string) string {
	widths := make([]int, len(columns))
	for _, row := range rows {
		for i, text := range row {
			widths[i] = max(widths[i], len(text))
		}
	}
	var out strings.Builder
	for _, row := range rows {
		padded := make([]string, len(row))
		for i, text := range row {
			padding := strings.Repeat(" ", widths[i]-len(text))
			if columns[i].right {
				padded[i] = padding + text
			} else {
				padded[i] = text + padding
			}
		}
		out.WriteString(strings.TrimRight(strings.Join(padded, gap), " "))
		out.WriteByte('\n')
	}
	return out.String()
}
