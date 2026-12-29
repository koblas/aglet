// Package filter reads the text of an invoice filter into a typed expression.
package filter

import (
	"fmt"

	"tariff/internal/money"
)

// Expr is a filter: And, Or, Not or one of the comparisons TextTest, PlanTest,
// FlagTest, CountTest and AmountTest.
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

var fieldNames = [...]string{
	Account:  "account",
	Name:     "name",
	Region:   "region",
	Plan:     "plan",
	Exempt:   "exempt",
	Lines:    "lines",
	Subtotal: "subtotal",
	Discount: "discount",
	Tax:      "tax",
	Total:    "total",
	Credit:   "credit",
	Due:      "due",
}

func (f Field) String() string { return fieldNames[f] }

func fieldNamed(name string) (Field, bool) {
	for f, n := range fieldNames {
		if n == name {
			return Field(f), true
		}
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
	default:
		return op != Contains
	}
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

var operatorTexts = [...]string{
	Equal:          "=",
	NotEqual:       "!=",
	Less:           "<",
	LessOrEqual:    "<=",
	Greater:        ">",
	GreaterOrEqual: ">=",
	Contains:       "~",
}

func (o Operator) String() string { return operatorTexts[o] }

// SyntaxError is a mistake in the text of a filter. At counts characters
// from 1.
type SyntaxError struct {
	At   int
	What string
}

func (e *SyntaxError) Error() string {
	return fmt.Sprintf("bad filter at %d: %s", e.At, e.What)
}
