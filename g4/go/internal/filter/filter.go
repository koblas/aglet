// Package filter reads the text of an invoice filter into a typed expression.
package filter

import (
	"fmt"

	"tariff/internal/money"
	"tariff/internal/never"
)

// Expr is a filter: And, Or, Not or one of the comparisons TextTest, PlanTest,
// FlagTest, CountTest and AmountTest.
//
//sumtype:decl
type Expr interface{ isExpr() }

type (
	// And is true when both sides are.
	And struct{ Left, Right Expr }
	// Or is true when either side is.
	Or struct{ Left, Right Expr }
	// Not is true when its operand is not.
	Not struct{ Operand Expr }

	// TextTest compares a text of the account.
	TextTest struct {
		Field    Field
		Operator Operator
		Value    string
	}
	// PlanTest compares the ids of the invoice's plans.
	PlanTest struct {
		Operator Operator
		Value    string
	}
	// FlagTest compares whether the account is exempt.
	FlagTest struct {
		Operator Operator
		Value    bool
	}
	// CountTest compares the number of lines.
	CountTest struct {
		Operator Operator
		Value    int64
	}
	// AmountTest compares an amount of the invoice.
	AmountTest struct {
		Field    Field
		Operator Operator
		Value    money.Cents
	}
)

func (And) isExpr()        {}
func (Or) isExpr()         {}
func (Not) isExpr()        {}
func (TextTest) isExpr()   {}
func (PlanTest) isExpr()   {}
func (FlagTest) isExpr()   {}
func (CountTest) isExpr()  {}
func (AmountTest) isExpr() {}

// Field is something of an invoice that a filter can test.
type Field int

// The fields.
const (
	Account Field = iota
	Name
	Region
	Plan
	Exempt
	Lines
	Subtotal
	Discount
	Tax
	Total
	Credit
	Due
)

//profile:pure
func (f Field) String() string {
	switch f {
	case Account:
		return "account"
	case Name:
		return "name"
	case Region:
		return "region"
	case Plan:
		return "plan"
	case Exempt:
		return "exempt"
	case Lines:
		return "lines"
	case Subtotal:
		return "subtotal"
	case Discount:
		return "discount"
	case Tax:
		return "tax"
	case Total:
		return "total"
	case Credit:
		return "credit"
	case Due:
		return "due"
	}
	return never.Value[string](int(f))
}

func parseField(name string) (Field, bool) {
	switch name {
	case "account":
		return Account, true
	case "name":
		return Name, true
	case "region":
		return Region, true
	case "plan":
		return Plan, true
	case "exempt":
		return Exempt, true
	case "lines":
		return Lines, true
	case "subtotal":
		return Subtotal, true
	case "discount":
		return Discount, true
	case "tax":
		return Tax, true
	case "total":
		return Total, true
	case "credit":
		return Credit, true
	case "due":
		return Due, true
	}
	return 0, false
}

// takes reports whether an operator goes with the field.
func (f Field) takes(op Operator) bool {
	switch f {
	case Account, Name, Region, Plan:
		return op == Equal || op == NotEqual || op == Contains
	case Exempt:
		return op == Equal || op == NotEqual
	case Lines, Subtotal, Discount, Tax, Total, Credit, Due:
	}
	return op != Contains
}

// Operator compares a field with a value.
type Operator int

// The operators.
const (
	Equal Operator = iota
	NotEqual
	Less
	LessOrEqual
	Greater
	GreaterOrEqual
	Contains
)

//profile:pure
func (o Operator) String() string {
	switch o {
	case Equal:
		return "="
	case NotEqual:
		return "!="
	case Less:
		return "<"
	case LessOrEqual:
		return "<="
	case Greater:
		return ">"
	case GreaterOrEqual:
		return ">="
	case Contains:
		return "~"
	}
	return never.Value[string](int(o))
}

// SyntaxError is a mistake in the text of a filter. At counts characters
// from 1.
type SyntaxError struct {
	At   int
	What string
}

//profile:pure
func (e *SyntaxError) Error() string {
	return fmt.Sprintf("bad filter at %d: %s", e.At, e.What)
}
