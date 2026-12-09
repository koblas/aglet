# Match and patterns

`match` takes a value apart with patterns, and its arms must cover every value
the type can hold. An arm is a pattern, `=>` and an expression. There are no
guards and no or-patterns: an arm matches exactly what its pattern says.

## The problem

A `switch` in C, Go or Java that misses a case still compiles, and the missed
case does nothing at run time. A `default` branch added to quiet a warning
hides every case added later. In Rust and Swift the compiler checks coverage,
but an arm with a guard, `n if n < 10 =>`, covers a set of values that only the
condition knows, so the checker counts such an arm as covering nothing.

AGL keeps the check and drops the forms it cannot see through. Every arm is a
pattern the compiler can compare against the type, so a missing value is named
in the diagnostic. The cost is that a condition moves into the arm's body, and
two values that share a result take two arms.

## The form

```rust title="AGL"
module app

type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

fn area(shape: Shape) -> Int {
  match shape {
    Circle(radius) => 3 * radius * radius,
    Rect(width, height) => width * height,
    Dot => 0,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let shapes = [Circle(2), Rect(width: 3, height: 4), Dot]
  for shape in shapes {
    io.console.print(f"{area(shape)}")?
  }
  return Ok(())
}
```

```text title="agl run"
12
12
0
```

`match` is an expression: the value of the arm that matches is the value of
the `match`. Arms are tried from the top, and each ends in a comma. An arm
that assigns needs braces, as in `_ => { total = 2 },`.

## Patterns

| Pattern | Matches |
| --- | --- |
| `_` | Anything, and binds nothing |
| `other` | Anything, and binds it to the name |
| `42`, `"left"`, `true` | An equal `Int`, `String` or `Bool` literal |
| `1..=9`, `0..<50` | An integer inside the [range](ranges.md) |
| `Circle(radius)`, `Some(n)` | A variant with one field. The sub-pattern takes no label |
| `Rect(width, height)` | A variant or record with several fields. Each sub-pattern is named by its field, in declaration order |
| `Rect(width: w, ..)` | The same, binding `width` to another name. `..` skips the fields not named |
| `(low, high)` | A tuple |
| `e is Missing` | One member of an error union, bound as `e` at that member's type |

Patterns nest: `Some((low, high))` matches an `Option` of a tuple, and
`Err(e is Missing)` matches one member of a `Result`'s error union. A `Float`
literal is not a pattern.

```rust title="AGL"
module app

type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

type Missing = { name: String }

type Locked = { owner: String }

fn width_of(shape: Shape) -> Int {
  match shape {
    Circle(radius) => radius * 2,
    Rect(width: w, ..) => w,
    Dot => 0,
  }
}

fn sign(n: Int) -> String {
  match n {
    0 => "zero",
    1..=9 => "digit",
    _ => "other",
  }
}

fn toggle(; on: Bool) -> String {
  match on {
    true => "off",
    false => "on",
  }
}

fn spread(pair: (Int, Int)) -> Int {
  match pair {
    (low, high) => high - low,
  }
}

fn opposite(side: String) -> String {
  match side {
    "left" => "right",
    "right" => "left",
    other => other,
  }
}

fn open(name: String) -> Result<Int, Missing | Locked> {
  if name.is_empty() {
    return Err(Missing(name))
  }
  if name == "vault" {
    return Err(Locked("bank"))
  }
  return Ok(name.len())
}

fn report(name: String) -> String {
  match open(name) {
    Ok(size) => f"{size} bytes",
    Err(e is Missing) => f"no file named '{e.name}'",
    Err(e is Locked) => f"locked by {e.owner}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let wide = width_of(Rect(width: 3, height: 4))
  io.console.print(f"{wide} {sign(7)} {toggle(on: true)} {spread((2, 9))}")?
  io.console.print(opposite("left"))?
  for name in ["notes", "vault", ""] {
    io.console.print(report(name))?
  }
  return Ok(())
}
```

```text title="agl run"
3 digit off 7
right
5 bytes
locked by bank
no file named ''
```

## Exhaustiveness

The arms of a `match` cover every value of the matched type. What that takes
depends on the type.

| Matched type | Covered when |
| --- | --- |
| A sum type, `Option`, `Result` | Every variant has an arm, or a `_` or bare-name arm takes the rest |
| `Bool` | `true` and `false` both have an arm |
| An integer type | The literal and range arms cover the whole type, or a `_` arm takes the rest |
| A refinement, such as `Int in 0..=100` | The arms cover the refinement's range. No `_` arm is needed |
| `String` | A `_` or bare-name arm is present |
| An error union `A \| B` | Every member has an `is` arm |
| A tuple | Every combination of its elements is covered |

A `_` or bare-name arm over a sum type is legal, and it has a cost: it also
matches every variant added later, so the compiler no longer points at this
`match` when the type grows.

## No guards and no or-patterns

An arm has no `if` condition, and one arm does not list alternatives with `|`.
A condition goes in the arm's body or in a range pattern, and each alternative
takes an arm.

```rust title="AGL"
module app

pub fn size(n: Int) -> String {
  match n {
    0 => "none",
    1..=9 => "few",
    _ => "many",
  }
}

pub fn weekend(day: Int) -> Bool {
  match day {
    6 => true,
    7 => true,
    _ => false,
  }
}

pub fn small_even(n: Int) -> Bool {
  match n {
    0..=9 => n % 2 == 0,
    _ => false,
  }
}
```

`size` is the Rust `n if n < 10 => "few"` written as a range. `weekend` is
`6 | 7 => true` written as two arms. `small_even` tests inside the arm what a
guard would test before it.

## Binding with a pattern

`let` takes a pattern that cannot fail, such as a tuple: `let (low, high) = pair`.
A pattern that can fail belongs in a `match`, or in a `guard let`, which binds
the inside of a `Some` or an `Ok` and leaves the function otherwise.
[Errors and traps](errors.md) covers `guard let`. `while let Some(line) = …`
loops while an `Option` is `Some`, and [Control flow](control-flow.md) covers
it. There is no `if let`.

## What the compiler rejects

### Arms that leave a value out

```rust title="AGL, rejected"
module app

pub type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

pub fn area(shape: Shape) -> Int {
  match shape {
    Circle(radius) => 3 * radius * radius,
    Rect(width, height) => width * height,
  }
}
```

```text title="agl check"
src/main.agl:9:3-12:4: error[match-arms-not-exhaustive] match does not cover `Dot`
  related 6:5-6:8: variant declared here
  fix (safe): add arm Dot => todo
    12:1-12:1 -> "    Dot => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

`agl fix` adds the arm `Dot => todo,`. The program then checks, and `todo`
traps if the arm is reached, so the missing case is marked in the source until
its body is written.

Over an integer the message gives the ranges left out, and the fix adds a `_`
arm:

```rust title="AGL, rejected"
module app

pub fn sign(n: Int) -> String {
  match n {
    0 => "zero",
    1..=9 => "digit",
  }
}
```

```text title="agl check"
src/main.agl:4:3-7:4: error[match-arms-not-exhaustive] match does not cover `-9223372036854775808..=-1` or `10..=9223372036854775807`
  fix (safe): add arm _ => todo
    7:1-7:1 -> "    _ => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

Replace the `todo` with the result for every other integer.

### A guard or an or-pattern

```rust title="AGL, rejected"
module app

pub fn size(n: Int) -> String {
  match n {
    0 => "none",
    n if n < 10 => "few",
    _ => "many",
  }
}
```

```text title="agl check"
src/main.agl:6:7-6:9: error[syntax-token-unexpected] expected `=>`, found `if`
  docs: agl explain syntax-token-unexpected
```

```rust title="AGL, rejected"
module app

pub fn weekend(day: Int) -> Bool {
  match day {
    6 | 7 => true,
    _ => false,
  }
}
```

```text title="agl check"
src/main.agl:5:7-5:8: error[syntax-token-unexpected] expected `=>`, found `|`
  docs: agl explain syntax-token-unexpected
```

Neither form has a diagnostic of its own: both are reported as the token the
parser did not expect. The section above shows what to write for each.

### An arm that is never reached

```rust title="AGL, rejected"
module app

pub fn grade(score: Int) -> String {
  match score {
    _ => "C",
    90..=100 => "A",
  }
}
```

```text title="agl check"
src/main.agl:6:5-6:13: error[match-arm-unreachable] this arm is never reached: the arms above it match every value it matches
  fix (review): remove the arm
    6:1-7:1 -> ""
  docs: agl explain match-arm-unreachable
```

The fix is a `review` fix because removing the arm is rarely what was meant:
move the arm above the one that covers it.

### A `let` pattern that can fail

```rust title="AGL, rejected"
module app

pub fn first_or_zero(xs: List<Int>) -> Int {
  let Some(first) = xs.first()
  return first
}
```

```text title="agl check"
src/main.agl:4:7-4:18: error[match-binding-pattern-refutable] this `let` pattern can fail to match (`Some(first)` does not cover every value); take the value apart with `match`, or with `guard let … else`
  fix (review): rewrite as `guard let … else { todo }`
    4:3-4:3 -> "guard "
    4:31-4:31 -> " else {\n    todo\n  }"
  docs: agl explain match-binding-pattern-refutable
```

Apply the fix and replace the `todo` with what the function does for an empty
list, here `return 0`.

## Coming from another language

| | AGL | Go | Rust | Swift |
| --- | --- | --- | --- | --- |
| Keyword | `match v { p => e, }` | `switch v { case p: }` | `match v { p => e, }` | `switch v { case p: }` |
| Missing case | `match-arms-not-exhaustive` | Compiles | Error | Error |
| Catch-all | `_ => e` | `default:` | `_ => e` | `default:` |
| Guard | None: test in the arm body | `case n < 10:` in a tagless `switch` | `n if n < 10 =>` | `case let n where n < 10:` |
| Alternatives | One arm each | `case 6, 7:` | `6 \| 7 =>` | `case 6, 7:` |
| Bind or leave | `guard let Some(x) = e else { … }` | `x, ok := e; if !ok { … }` | `let Some(x) = e else { … };` | `guard let x = e else { … }` |
| Test one case | `match` | `if x, ok := v.(T); ok` | `if let Some(x) = e` | `if let x = e` |

`switch` and `case` are `foreign-switch-case`, and `if let` is
`foreign-if-let`. [Deliberate omissions](omissions.md) lists the other
borrowed forms.

## Not built yet

- `agl build` is not built yet, and with it the rule that
  `agl build --release` rejects a `todo` that is left. `agl check` and
  `agl run` accept one.
- The specification names a command, `agl query wildcards`, that lists every
  `_` and bare-name arm over a sum type. `agl query` does not have it.
- A guard and an or-pattern are reported as `syntax-token-unexpected`, with no
  message that names the replacement.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`match-arms-not-exhaustive`](../toolchain/diagnostics/match.md#match-arms-not-exhaustive), [`match-arm-unreachable`](../toolchain/diagnostics/match.md#match-arm-unreachable),
  [`match-binding-pattern-refutable`](../toolchain/diagnostics/match.md#match-binding-pattern-refutable), [`match-pattern-mismatch`](../toolchain/diagnostics/match.md#match-pattern-mismatch),
  [`match-coverage-uncheckable`](../toolchain/diagnostics/match.md#match-coverage-uncheckable), [`match-field-count-mismatch`](../toolchain/diagnostics/match.md#match-field-count-mismatch),
  [`match-field-form-invalid`](../toolchain/diagnostics/match.md#match-field-form-invalid), [`match-field-unknown`](../toolchain/diagnostics/match.md#match-field-unknown), [`match-field-duplicate`](../toolchain/diagnostics/match.md#match-field-duplicate),
  [`match-field-order-invalid`](../toolchain/diagnostics/match.md#match-field-order-invalid), [`match-field-missing`](../toolchain/diagnostics/match.md#match-field-missing), [`match-rest-unused`](../toolchain/diagnostics/match.md#match-rest-unused),
  [`match-loop-pattern-invalid`](../toolchain/diagnostics/match.md#match-loop-pattern-invalid), [`match-loop-pattern-refutable`](../toolchain/diagnostics/match.md#match-loop-pattern-refutable),
  [`match-guard-pattern-invalid`](../toolchain/diagnostics/match.md#match-guard-pattern-invalid), [`match-guard-pattern-refutable`](../toolchain/diagnostics/match.md#match-guard-pattern-refutable) and
  [`match-guard-not-diverging`](../toolchain/diagnostics/match.md#match-guard-not-diverging).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 7, defines patterns, `match`, `guard let` and `while let`.
- [Types](types.md) covers sum types and records, [Ranges](ranges.md) covers
  range patterns, and [Errors and traps](errors.md) covers error unions.
- Tour lesson: [Sum types](../tour/05-sum-types.md).
