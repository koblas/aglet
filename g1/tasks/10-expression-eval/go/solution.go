package g1task

import (
	"fmt"
	"sort"
)

type Expr interface{ isExpr() }

type Num struct{ Value int }

type Var struct{ Name string }

type Negate struct{ Operand Expr }

type Plus struct{ Left, Right Expr }

type Minus struct{ Left, Right Expr }

type Times struct{ Left, Right Expr }

type Divide struct{ Left, Right Expr }

func (Num) isExpr()    {}
func (Var) isExpr()    {}
func (Negate) isExpr() {}
func (Plus) isExpr()   {}
func (Minus) isExpr()  {}
func (Times) isExpr()  {}
func (Divide) isExpr() {}

type EvalError interface {
	error
	isEvalError()
}

type DivisionByZero struct{}

type UnknownVariable struct{ Name string }

func (DivisionByZero) isEvalError()     {}
func (UnknownVariable) isEvalError()    {}
func (e DivisionByZero) Error() string  { return "division by zero" }
func (e UnknownVariable) Error() string { return "unknown variable " + e.Name }

func both(l, r Expr, env map[string]int) (int, int, error) {
	a, err := Eval(l, env)
	if err != nil {
		return 0, 0, err
	}
	b, err := Eval(r, env)
	return a, b, err
}

func Eval(expr Expr, env map[string]int) (int, error) {
	switch e := expr.(type) {
	case Num:
		return e.Value, nil
	case Var:
		v, ok := env[e.Name]
		if !ok {
			return 0, UnknownVariable{e.Name}
		}
		return v, nil
	case Negate:
		v, err := Eval(e.Operand, env)
		return -v, err
	case Plus:
		a, b, err := both(e.Left, e.Right, env)
		return a + b, err
	case Minus:
		a, b, err := both(e.Left, e.Right, env)
		return a - b, err
	case Times:
		a, b, err := both(e.Left, e.Right, env)
		return a * b, err
	case Divide:
		a, b, err := both(e.Left, e.Right, env)
		if err != nil {
			return 0, err
		}
		if b == 0 {
			return 0, DivisionByZero{}
		}
		return a / b, nil
	}
	panic("unknown expression")
}

func collect(expr Expr, names map[string]bool) {
	switch e := expr.(type) {
	case Var:
		names[e.Name] = true
	case Negate:
		collect(e.Operand, names)
	case Plus:
		collect(e.Left, names)
		collect(e.Right, names)
	case Minus:
		collect(e.Left, names)
		collect(e.Right, names)
	case Times:
		collect(e.Left, names)
		collect(e.Right, names)
	case Divide:
		collect(e.Left, names)
		collect(e.Right, names)
	}
}

func Variables(expr Expr) []string {
	names := map[string]bool{}
	collect(expr, names)
	out := make([]string, 0, len(names))
	for n := range names {
		out = append(out, n)
	}
	sort.Strings(out)
	return out
}

func Render(expr Expr) string {
	switch e := expr.(type) {
	case Num:
		return fmt.Sprint(e.Value)
	case Var:
		return e.Name
	case Negate:
		return "(-" + Render(e.Operand) + ")"
	case Plus:
		return "(" + Render(e.Left) + " + " + Render(e.Right) + ")"
	case Minus:
		return "(" + Render(e.Left) + " - " + Render(e.Right) + ")"
	case Times:
		return "(" + Render(e.Left) + " * " + Render(e.Right) + ")"
	case Divide:
		return "(" + Render(e.Left) + " / " + Render(e.Right) + ")"
	}
	panic("unknown expression")
}
