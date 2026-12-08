# Expression evaluator

An arithmetic expression is a tree: an integer literal, a variable, a negation, or one of four
binary operations (plus, minus, times, divide). Write three functions over it.

`eval(expr, env)` computes the value of `expr`, looking variables up in `env`.

- Divide truncates toward zero: `-7 / 2` is `-3`.
- Dividing by a right-hand side whose value is 0 fails with `DivisionByZero`.
- A variable missing from `env` fails with `UnknownVariable(name)`.
- Operands are evaluated left before right, and the first failure is the one returned: in
  `x / 0` with no `x` in `env`, the error is `UnknownVariable("x")`.
- Values stay small: nothing overflows.

`variables(expr)` lists the names of the variables in `expr`, each once, in ascending order
(byte order, as `"B" < "a"`).

`render(expr)` writes `expr` as text:

- a literal as its decimal digits, with a leading `-` when negative: `-3`;
- a variable as its name;
- a negation as `(-` operand `)`: `(-x)`;
- a binary operation as `(` left ` op ` right `)` with `op` one of `+ - * /` and one space each
  side: `(1 + (x * 2))`.

Examples:

- `eval(Plus(Num(1), Times(Var("x"), Num(2))), {x: 5})` gives `11`.
- `render(Negate(Minus(Var("a"), Num(-3))))` gives `"(-(a - -3))"`.
- `variables(Plus(Var("y"), Times(Var("x"), Var("y"))))` gives `["x", "y"]`.

## AGL

```agl
type Expr =
  | Num(value: Int)
  | Var(name: String)
  | Negate(operand: Expr)
  | Plus(left: Expr, right: Expr)
  | Minus(left: Expr, right: Expr)
  | Times(left: Expr, right: Expr)
  | Divide(left: Expr, right: Expr)

type EvalError =
  | DivisionByZero
  | UnknownVariable(name: String)

fn eval(expr: Expr, env: Map<String, Int>) -> Result<Int, EvalError>

fn variables(expr: Expr) -> List<String>

fn render(expr: Expr) -> String
```

## Go

```go
// Expr is one of Num, Var, Negate, Plus, Minus, Times or Divide, as values.
type Expr interface{ isExpr() }

type Num struct{ Value int }

type Var struct{ Name string }

type Negate struct{ Operand Expr }

type Plus struct{ Left, Right Expr }

type Minus struct{ Left, Right Expr }

type Times struct{ Left, Right Expr }

type Divide struct{ Left, Right Expr }

func (Num) isExpr()
func (Var) isExpr()
func (Negate) isExpr()
func (Plus) isExpr()
func (Minus) isExpr()
func (Times) isExpr()
func (Divide) isExpr()

// EvalError is DivisionByZero or UnknownVariable, always as a value, never a pointer.
type EvalError interface {
	error
	isEvalError()
}

type DivisionByZero struct{}

type UnknownVariable struct{ Name string }

func (DivisionByZero) isEvalError()
func (UnknownVariable) isEvalError()
func (e DivisionByZero) Error() string
func (e UnknownVariable) Error() string

func Eval(expr Expr, env map[string]int) (int, error)

func Variables(expr Expr) []string

func Render(expr Expr) string
```
