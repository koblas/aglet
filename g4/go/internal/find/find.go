// Package find picks the invoices that a filter is true for.
package find

import (
	"cmp"
	"slices"
	"strings"

	"tariff/internal/filter"
	"tariff/internal/invoice"
	"tariff/internal/money"
	"tariff/internal/never"
	"tariff/internal/table"
)

// Rows returns a table of the invoices that match, in the order given.
//
//profile:pure
func Rows(invoices []*invoice.Invoice, expr filter.Expr) table.Table {
	t := table.Table{Columns: []table.Column{
		table.Left("number"), table.Left("account"), table.Left("region"), table.Right("lines"),
		table.Right("subtotal"), table.Right("total"), table.Right("due"),
	}}
	var lines int
	var subtotal, total, due money.Cents
	for _, inv := range invoices {
		if !Match(expr, inv) {
			continue
		}
		t.Rows = append(t.Rows, []table.Cell{
			table.Text(inv.Number()), table.Text(inv.Account.ID), table.Text(inv.Account.Region),
			table.Count(len(inv.Lines)), table.Amount(inv.Subtotal), table.Amount(inv.Total), table.Amount(inv.Due),
		})
		lines += len(inv.Lines)
		subtotal += inv.Subtotal
		total += inv.Total
		due += inv.Due
	}
	t.Total = []table.Cell{
		table.Text("total"), table.Empty{}, table.Empty{},
		table.Count(lines), table.Amount(subtotal), table.Amount(total), table.Amount(due),
	}
	return t
}

// Match reports whether a filter is true for an invoice.
//
//profile:pure
func Match(expr filter.Expr, inv *invoice.Invoice) bool {
	switch e := expr.(type) {
	case filter.And:
		return Match(e.Left, inv) && Match(e.Right, inv)
	case filter.Or:
		return Match(e.Left, inv) || Match(e.Right, inv)
	case filter.Not:
		return !Match(e.Operand, inv)
	case filter.TextTest:
		return matchText(textOf(e.Field, inv), e.Operator, e.Value)
	case filter.PlanTest:
		return matchPlan(inv, e.Operator, e.Value)
	case filter.FlagTest:
		return (inv.Account.Exempt == e.Value) == (e.Operator == filter.Equal)
	case filter.CountTest:
		return matchNumber(int64(len(inv.Lines)), e.Operator, e.Value)
	case filter.AmountTest:
		return matchNumber(amountOf(e.Field, inv), e.Operator, e.Value)
	}
	return never.Value[bool](expr)
}

func matchText(text string, op filter.Operator, value string) bool {
	switch op {
	case filter.Contains:
		return strings.Contains(text, value)
	case filter.NotEqual:
		return text != value
	case filter.Equal, filter.Less, filter.LessOrEqual, filter.Greater, filter.GreaterOrEqual:
	}
	return text == value
}

// matchPlan is true when one of the plans matches. That a plan is not equal
// means that none is.
func matchPlan(inv *invoice.Invoice, op filter.Operator, value string) bool {
	if op == filter.NotEqual {
		return !matchPlan(inv, filter.Equal, value)
	}
	return slices.ContainsFunc(inv.Lines, func(line invoice.Line) bool {
		plan, ok := invoice.PlanOf(line)
		return ok && matchText(string(plan), op, value)
	})
}

func matchNumber[T cmp.Ordered](number T, op filter.Operator, value T) bool {
	switch op {
	case filter.NotEqual:
		return number != value
	case filter.Less:
		return number < value
	case filter.LessOrEqual:
		return number <= value
	case filter.Greater:
		return number > value
	case filter.GreaterOrEqual:
		return number >= value
	case filter.Equal, filter.Contains:
	}
	return number == value
}

func textOf(field filter.Field, inv *invoice.Invoice) string {
	switch field {
	case filter.Account:
		return string(inv.Account.ID)
	case filter.Name:
		return inv.Account.Name
	case filter.Region:
		return string(inv.Account.Region)
	case filter.Plan, filter.Exempt, filter.Lines, filter.Subtotal, filter.Discount, filter.Tax, filter.Total, filter.Credit, filter.Due:
	}
	return never.Value[string](field)
}

func amountOf(field filter.Field, inv *invoice.Invoice) money.Cents {
	switch field {
	case filter.Subtotal:
		return inv.Subtotal
	case filter.Discount:
		return inv.DiscountTotal()
	case filter.Tax:
		return inv.TaxAmount()
	case filter.Total:
		return inv.Total
	case filter.Credit:
		return inv.Credit
	case filter.Due:
		return inv.Due
	case filter.Account, filter.Name, filter.Region, filter.Plan, filter.Exempt, filter.Lines:
	}
	return never.Value[money.Cents](field)
}
