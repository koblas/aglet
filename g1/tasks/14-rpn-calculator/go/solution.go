package g1task

import (
	"fmt"
	"strconv"
	"strings"
)

type RpnError interface {
	error
	isRpnError()
}

type UnknownToken struct {
	Index int
	Token string
}

type StackUnderflow struct{ Index int }

type DivisionByZero struct{ Index int }

type NoResult struct{}

type LeftoverValues struct{ Count int }

func (UnknownToken) isRpnError()   {}
func (StackUnderflow) isRpnError() {}
func (DivisionByZero) isRpnError() {}
func (NoResult) isRpnError()       {}
func (LeftoverValues) isRpnError() {}

func (e UnknownToken) Error() string   { return fmt.Sprintf("unknown token %q at %d", e.Token, e.Index) }
func (e StackUnderflow) Error() string { return fmt.Sprintf("stack underflow at %d", e.Index) }
func (e DivisionByZero) Error() string { return fmt.Sprintf("division by zero at %d", e.Index) }
func (e NoResult) Error() string       { return "no result" }
func (e LeftoverValues) Error() string { return fmt.Sprintf("%d values left", e.Count) }

func number(token string) (int, bool) {
	digits := strings.TrimPrefix(token, "-")
	if digits == "" {
		return 0, false
	}
	for _, c := range digits {
		if c < '0' || c > '9' {
			return 0, false
		}
	}
	n, err := strconv.Atoi(token)
	return n, err == nil
}

var needs = map[string]int{"+": 2, "-": 2, "*": 2, "/": 2, "neg": 1, "dup": 1, "swap": 2, "drop": 1}

func EvalRpn(text string) (int, error) {
	var stack []int
	for i, token := range strings.Fields(text) {
		if n, ok := number(token); ok {
			stack = append(stack, n)
			continue
		}
		need, ok := needs[token]
		if !ok {
			return 0, UnknownToken{i, token}
		}
		if len(stack) < need {
			return 0, StackUnderflow{i}
		}
		top := len(stack) - 1
		switch token {
		case "neg":
			stack[top] = -stack[top]
		case "dup":
			stack = append(stack, stack[top])
		case "drop":
			stack = stack[:top]
		case "swap":
			stack[top], stack[top-1] = stack[top-1], stack[top]
		default:
			a, b := stack[top-1], stack[top]
			stack = stack[:top-1]
			var r int
			switch token {
			case "+":
				r = a + b
			case "-":
				r = a - b
			case "*":
				r = a * b
			case "/":
				if b == 0 {
					return 0, DivisionByZero{i}
				}
				r = a / b
			}
			stack = append(stack, r)
		}
	}
	switch len(stack) {
	case 0:
		return 0, NoResult{}
	case 1:
		return stack[0], nil
	}
	return 0, LeftoverValues{len(stack)}
}
