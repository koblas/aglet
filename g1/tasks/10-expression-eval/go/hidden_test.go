package g1task

import (
	"reflect"
	"testing"
)

func hiddenEnv() map[string]int {
	return map[string]int{"x": 5, "y": -2, "zero": 0}
}

func hiddenValue(t *testing.T, expr Expr, env map[string]int, want int) {
	t.Helper()
	got, err := Eval(expr, env)
	if err != nil || got != want {
		t.Errorf("Eval(%#v) = %v, %v; want %v", expr, got, err, want)
	}
}

func hiddenFails(t *testing.T, expr Expr, env map[string]int, want error) {
	t.Helper()
	_, err := Eval(expr, env)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("Eval(%#v) error = %#v, want %#v", expr, err, want)
	}
}

func hiddenVars(t *testing.T, expr Expr, want []string) {
	t.Helper()
	got := Variables(expr)
	if len(got) == 0 && len(want) == 0 {
		return
	}
	if !reflect.DeepEqual(got, want) {
		t.Errorf("Variables(%#v) = %v, want %v", expr, got, want)
	}
}

func hiddenRender(t *testing.T, expr Expr, want string) {
	t.Helper()
	if got := Render(expr); got != want {
		t.Errorf("Render(%#v) = %q, want %q", expr, got, want)
	}
}

func TestLiteralsAndVariables(t *testing.T) {
	hiddenValue(t, Num{42}, hiddenEnv(), 42)
	hiddenValue(t, Var{"y"}, hiddenEnv(), -2)
	hiddenValue(t, Negate{Var{"x"}}, hiddenEnv(), -5)
}

func TestArithmetic(t *testing.T) {
	hiddenValue(t, Plus{Num{1}, Times{Var{"x"}, Num{2}}}, hiddenEnv(), 11)
	hiddenValue(t, Minus{Var{"y"}, Var{"x"}}, hiddenEnv(), -7)
}

func TestDivisionTruncatesTowardZero(t *testing.T) {
	hiddenValue(t, Divide{Num{7}, Num{2}}, hiddenEnv(), 3)
	hiddenValue(t, Divide{Num{-7}, Num{2}}, hiddenEnv(), -3)
	hiddenValue(t, Divide{Num{-7}, Var{"y"}}, hiddenEnv(), 3)
}

func TestDivisionByZero(t *testing.T) {
	hiddenFails(t, Divide{Num{1}, Var{"zero"}}, hiddenEnv(), DivisionByZero{})
	inner := Divide{Num{1}, Minus{Var{"x"}, Num{5}}}
	hiddenFails(t, Plus{Num{1}, inner}, hiddenEnv(), DivisionByZero{})
}

func TestUnknownVariable(t *testing.T) {
	hiddenFails(t, Times{Num{2}, Var{"w"}}, hiddenEnv(), UnknownVariable{"w"})
	hiddenFails(t, Var{"x"}, map[string]int{}, UnknownVariable{"x"})
}

func TestLeftFailureWins(t *testing.T) {
	hiddenFails(t, Divide{Var{"q"}, Num{0}}, hiddenEnv(), UnknownVariable{"q"})
	hiddenFails(t, Plus{Divide{Num{1}, Num{0}}, Var{"q"}}, hiddenEnv(), DivisionByZero{})
}

func TestVariablesSortedAndDistinct(t *testing.T) {
	hiddenVars(t, Plus{Var{"y"}, Times{Var{"x"}, Var{"y"}}}, []string{"x", "y"})
	hiddenVars(t, Negate{Divide{Var{"b"}, Var{"B"}}}, []string{"B", "b"})
	hiddenVars(t, Num{3}, nil)
}

func TestRender(t *testing.T) {
	hiddenRender(t, Plus{Num{1}, Times{Var{"x"}, Num{2}}}, "(1 + (x * 2))")
	hiddenRender(t, Negate{Minus{Var{"a"}, Num{-3}}}, "(-(a - -3))")
	hiddenRender(t, Divide{Num{0}, Var{"n"}}, "(0 / n)")
	hiddenRender(t, Var{"abc"}, "abc")
}
