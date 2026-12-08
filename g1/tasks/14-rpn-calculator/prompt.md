# RPN calculator

Write `eval_rpn`, which evaluates an integer expression in reverse Polish notation.

The input is a list of tokens separated by one or more spaces; leading and trailing spaces are
ignored. Tokens are numbered from 0 in order. Each token works on a stack of integers that
starts empty:

| Token | Needs | Does |
| --- | --- | --- |
| a number | 0 | Pushes it. A number is an optional `-` followed by one or more ASCII digits: `42`, `-7`, `007`. Numbers have at most 9 digits |
| `+` `-` `*` `/` | 2 | Pops `b`, then `a`, and pushes `a + b`, `a - b`, `a * b` or `a / b` |
| `neg` | 1 | Pops `a` and pushes `-a` |
| `dup` | 1 | Pushes a copy of the top value |
| `swap` | 2 | Exchanges the top two values |
| `drop` | 1 | Pops the top value and discards it |

`/` truncates toward zero: `-7 2 /` is `-3`. Values stay small: nothing overflows.

Evaluation stops at the first token that fails:

- `UnknownToken(index, token)`: the token is none of the above (`+5`, `x`, `--1`, `DUP`).
- `StackUnderflow(index)`: the stack holds fewer values than the token needs.
- `DivisionByZero(index)`: `/` with `b` equal to 0.

When every token succeeds, the result is the single value left on the stack. If the stack is
empty (no tokens, or everything was dropped) the error is `NoResult`; if it holds more than one
value the error is `LeftoverValues(count)`, `count` the number of values on it.

Examples:

- `eval_rpn("3 4 + 2 *")` gives `14`.
- `eval_rpn("1 +")` fails with `StackUnderflow(1)`.
- `eval_rpn("1 2 3 +")` fails with `LeftoverValues(2)`.

## AGL

```agl
type RpnError =
  | UnknownToken(index: Natural, token: String)
  | StackUnderflow(index: Natural)
  | DivisionByZero(index: Natural)
  | NoResult
  | LeftoverValues(count: Natural)

fn eval_rpn(text: String) -> Result<Int, RpnError>
```

## Go

```go
// RpnError is one of the variants below, always as a value, never a pointer.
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

func (UnknownToken) isRpnError()
func (StackUnderflow) isRpnError()
func (DivisionByZero) isRpnError()
func (NoResult) isRpnError()
func (LeftoverValues) isRpnError()
func (e UnknownToken) Error() string
func (e StackUnderflow) Error() string
func (e DivisionByZero) Error() string
func (e NoResult) Error() string
func (e LeftoverValues) Error() string

func EvalRpn(text string) (int, error)
```
