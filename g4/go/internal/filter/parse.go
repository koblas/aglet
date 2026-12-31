package filter

import (
	"tariff/internal/fields"
	"tariff/internal/money"
)

// Parse reads a filter. A mistake in it gives a *SyntaxError.
//
//profile:errors *SyntaxError
//profile:pure
func Parse(text string) (Expr, error) {
	tokens, err := tokenize(text)
	if err != nil {
		return nil, err
	}
	p := &parser{tokens: tokens}
	expr, err := p.filter()
	if err != nil {
		return nil, err
	}
	if tok := p.peek(); tok.kind != tokenEnd {
		return nil, &SyntaxError{At: tok.at, What: "expected and, or or the end"}
	}
	return expr, nil
}

// parser has a method for each rule of the grammar.
type parser struct {
	tokens []token // ends with a tokenEnd, which is never taken
}

func (p *parser) peek() token { return p.tokens[0] }

// take moves on when the next token is of a kind.
func (p *parser) take(kind tokenKind) bool {
	if p.peek().kind != kind {
		return false
	}
	p.tokens = p.tokens[1:]
	return true
}

func (p *parser) filter() (Expr, error) {
	left, err := p.both()
	if err != nil {
		return nil, err
	}
	for p.take(tokenOr) {
		right, err := p.both()
		if err != nil {
			return nil, err
		}
		left = Or{Left: left, Right: right}
	}
	return left, nil
}

func (p *parser) both() (Expr, error) {
	left, err := p.single()
	if err != nil {
		return nil, err
	}
	for p.take(tokenAnd) {
		right, err := p.single()
		if err != nil {
			return nil, err
		}
		left = And{Left: left, Right: right}
	}
	return left, nil
}

func (p *parser) single() (Expr, error) {
	switch {
	case p.take(tokenNot):
		operand, err := p.single()
		if err != nil {
			return nil, err
		}
		return Not{Operand: operand}, nil
	case p.take(tokenOpen):
		inner, err := p.filter()
		if err != nil {
			return nil, err
		}
		if closing := p.peek(); !p.take(tokenClose) {
			return nil, &SyntaxError{At: closing.at, What: "expected )"}
		}
		return inner, nil
	default:
		return p.comparison()
	}
}

func (p *parser) comparison() (Expr, error) {
	name := p.peek()
	if !p.take(tokenWord) {
		return nil, &SyntaxError{At: name.at, What: "expected a field"}
	}
	field, ok := parseField(name.text)
	if !ok {
		return nil, &SyntaxError{At: name.at, What: "unknown field " + name.text}
	}
	operator := p.peek()
	if !p.take(tokenOperator) {
		return nil, &SyntaxError{At: operator.at, What: "expected an operator"}
	}
	if !field.takes(operator.operator) {
		what := operator.operator.String() + " does not go with " + field.String()
		return nil, &SyntaxError{At: operator.at, What: what}
	}
	value := p.peek()
	if !p.take(tokenWord) && !p.take(tokenQuoted) {
		return nil, &SyntaxError{At: value.at, What: "expected a value"}
	}
	test, ok := newTest(field, operator.operator, value.text)
	if !ok {
		return nil, &SyntaxError{At: value.at, What: `bad value "` + value.text + `"`}
	}
	return test, nil
}

// newTest reports false when the value is not of the field's type.
func newTest(field Field, op Operator, value string) (Expr, bool) {
	switch field {
	case Account, Name, Region:
		return TextTest{Field: field, Operator: op, Value: value}, true
	case Plan:
		return PlanTest{Operator: op, Value: value}, true
	case Exempt:
		flag, ok := fields.Flag(value)
		return FlagTest{Operator: op, Value: flag}, ok
	case Lines:
		count, ok := fields.Count(value)
		return CountTest{Operator: op, Value: count}, ok
	case Subtotal, Discount, Tax, Total, Credit, Due:
	}
	amount, ok := parseAmount(value)
	return AmountTest{Field: field, Operator: op, Value: amount}, ok
}

// parseAmount reads an amount, or a count of whole currency units.
func parseAmount(s string) (money.Cents, bool) {
	if units, ok := fields.Count(s); ok {
		return money.Cents(units * 100), true
	}
	return money.ParseCents(s)
}
