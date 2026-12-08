package g1task

import (
	"reflect"
	"testing"
)

func hiddenValue(t *testing.T, text string, want int) {
	t.Helper()
	got, err := EvalRpn(text)
	if err != nil || got != want {
		t.Errorf("EvalRpn(%q) = %v, %v; want %v", text, got, err, want)
	}
}

func hiddenFails(t *testing.T, text string, want error) {
	t.Helper()
	_, err := EvalRpn(text)
	if !reflect.DeepEqual(err, want) {
		t.Errorf("EvalRpn(%q) error = %#v, want %#v", text, err, want)
	}
}

func TestArithmetic(t *testing.T) {
	hiddenValue(t, "3 4 + 2 *", 14)
	hiddenValue(t, "  5   1 2 + 4 * + 3 -  ", 14)
	hiddenValue(t, "42", 42)
	hiddenValue(t, "-7", -7)
	hiddenValue(t, "5 3 -", 2)
	hiddenValue(t, "5 -3 -", 8)
}

func TestDivisionTruncatesTowardZero(t *testing.T) {
	hiddenValue(t, "7 2 /", 3)
	hiddenValue(t, "-7 2 /", -3)
	hiddenValue(t, "7 -2 /", -3)
}

func TestStackWords(t *testing.T) {
	hiddenValue(t, "1 2 swap -", 1)
	hiddenValue(t, "3 dup *", 9)
	hiddenValue(t, "4 neg", -4)
	hiddenValue(t, "1 2 drop", 1)
	hiddenValue(t, "007 1 +", 8)
}

func TestUnknownToken(t *testing.T) {
	hiddenFails(t, "1 +5 +", UnknownToken{1, "+5"})
	hiddenFails(t, "x", UnknownToken{0, "x"})
	hiddenFails(t, "1 --1", UnknownToken{1, "--1"})
	hiddenFails(t, "2 DUP", UnknownToken{1, "DUP"})
	hiddenFails(t, "1 2 3x", UnknownToken{2, "3x"})
}

func TestStackUnderflow(t *testing.T) {
	hiddenFails(t, "1 +", StackUnderflow{1})
	hiddenFails(t, "-", StackUnderflow{0})
	hiddenFails(t, "neg", StackUnderflow{0})
	hiddenFails(t, "1 swap", StackUnderflow{1})
	hiddenFails(t, "drop", StackUnderflow{0})
	hiddenFails(t, "dup", StackUnderflow{0})
	hiddenFails(t, "  1  2 + +", StackUnderflow{3})
}

func TestDivisionByZero(t *testing.T) {
	hiddenFails(t, "1 0 /", DivisionByZero{2})
	hiddenFails(t, "4 2 2 - /", DivisionByZero{4})
}

func TestFirstFailureWins(t *testing.T) {
	hiddenFails(t, "1 0 / x", DivisionByZero{2})
	hiddenFails(t, "x 1 +", UnknownToken{0, "x"})
	hiddenFails(t, "+ x", StackUnderflow{0})
}

func TestNoResult(t *testing.T) {
	hiddenFails(t, "", NoResult{})
	hiddenFails(t, "   ", NoResult{})
	hiddenFails(t, "1 drop", NoResult{})
}

func TestLeftoverValues(t *testing.T) {
	hiddenFails(t, "1 2 3 +", LeftoverValues{2})
	hiddenFails(t, "1 2 3", LeftoverValues{3})
}
