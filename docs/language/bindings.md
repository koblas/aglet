# Bindings

`let` binds a name once. `var` declares a variable that can be assigned. A
block binds each name at most once, and every local binding is used.

## The problem

In most languages a reader has to work out which value a name holds at a given
line, and whether anything may change it.

- **Rebinding in one block.** Rust allows `let text = text.trim();` on the
  line after `let text = …`, and the second `text` may have another type. Two
  values share one name in one block, and an edit between the two lines
  changes which one later code sees.
- **Redeclaring by accident.** In Go, `x, err := f()` inside an `if` declares
  a new `err` when the author meant to assign the outer one.
- **Mutability that is not written down.** Every Go variable can be assigned.
  JavaScript has `var`, `let` and `const`, and `const` still allows a change
  to a field.
- **Dead bindings.** An unused variable is an error in Go, a warning in Rust
  and nothing in JavaScript. A warning that scrolls past hides a value that
  was computed and never read.

AGL has two keywords and one rule for each case: `let` never changes, `var`
does, a name is bound once per block, and an unused binding is an error.

## The form

```rust title="AGL"
module app

type Cart = { items: List<String>, discount: Int }

let max_items: Int = 3

let empty: Cart = Cart(items: [], discount: 0)

fn fill(names: List<String>) -> Cart {
  var cart = empty
  for name in names {
    if cart.items.len() < max_items {
      cart.items.push(name)
    }
  }
  let count = cart.items.len()
  cart.discount = if count == max_items { 10 } else { 0 }
  return cart
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let cart = fill(["tea", "milk", "rice", "salt"])
  let (first, rest) = (cart.items.first().or("nothing"), cart.items.len() - 1)
  io.console.print(f"{first} and {rest} more, {cart.discount}% off")?
  io.console.print(f"{empty.items.len()} {max_items}")?
  return Ok(())
}
```

```text title="agl run"
tea and 2 more, 10% off
0 3
```

`cart` in `fill` is a `var`, so its field `discount` is assigned and its list
is pushed to. `var cart = empty` copies the constant: the last line prints 0
for `empty`, which no assignment reaches.

## The rules

| Form | Meaning |
| --- | --- |
| `let name = expr` | Binds `name` to the value. The name is never assigned again |
| `let (a, b) = expr` | Binds by pattern. The pattern matches every value of the type |
| `let _ = expr` | Evaluates `expr` and discards the value |
| `var name = expr` | Declares a variable |
| `name = expr` | Assigns a `var`, or a `mut` parameter |
| `name.field = expr` | Assigns a field of a `var`, or of a `mut` parameter |
| `let name: Type = expr` at module level | A constant |

- **A binding has a value.** `let` and `var` both take `= expr`. There is no
  declaration without a value, and so no uninitialised variable.
- **A type annotation is optional.** `let count: Int = 0` is legal, and the
  annotation is needed only where the value does not decide the type:
  `var out: List<Int> = []`, or a binding to `None`.
- **Assignment is a statement.** `=` is the only assignment operator. `x += 1`
  and `x++` are `foreign-compound-assignment`: write `x = x + 1`.
- **`let` is deep.** A `let` binding of a record cannot have a field assigned,
  and a `let` list cannot be pushed to. Mutability belongs to the binding, not
  to the type.
- **A parameter is a `let`.** A function assigns to a parameter only when it
  is declared `mut`, and then the caller writes `mut` too, as
  [Functions](functions.md) describes.
- **`let _ =` does not discard everything.** A `Result`, its error, a resource
  or a task cannot be dropped this way (`call-discard-forbidden`).
  [Errors and traps](errors.md) covers what to do with a `Result`
  and how an error is dropped.

A `var` that is never assigned is accepted: `agl check` does not ask for
`let` there.

## Shadowing

A binding may reuse a name from an enclosing scope. The new binding is the
meaning of the name until its block ends, and the outer one is visible again
after that.

```rust title="AGL"
module app

let limit: Int = 3

fn padded(limit: Int, text: String) -> Int {
  let text = text.trim()
  if limit > 0 {
    let limit = limit + 1
    return limit + text.len()
  }
  return limit
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let width = padded(4, " ab ")
  io.console.print(f"{width} {limit}")?
  return Ok(())
}
```

```text title="agl run"
7 3
```

Three bindings here shadow an outer name. The parameter `limit` shadows the
constant. `let text` in the function's top block shadows the parameter `text`,
because a parameter belongs to the scope around the body. `let limit` inside
the `if` shadows the parameter until the closing brace.

Shadowing an outer name is allowed so that adding a function, a constant or
an import to a module never breaks a local elsewhere in it. Four cases are
`name-shadowing-forbidden`:

| Case | Example |
| --- | --- |
| A name already bound earlier in the same block | `let text = …` twice in one block |
| One name bound twice in a pattern or a parameter list | `let (a, a) = pair`, `fn area(side: Int, side: Float)` |
| A type parameter with the name of a visible type | `fn same<Cart>(value: Cart)` beside `type Cart` |
| A type parameter with the name of a prelude type | `fn same<Int>(value: Int)` |

A type declared with a prelude name, such as `type Natural = new Int`, is
`name-prelude-redefinition-forbidden`. A local may take a name the prelude
does not spell the same way: `let string = "text"` is accepted beside the
type `String`.

The cost of the same-block rule is one more name. A value that goes through
three steps gets three names, `line`, `trimmed`, `lowered`, where Rust would
reuse one.

## Constants

A `let` at module level is a constant. One that names a type, such as
`let Money.zero`, is a constant of that type.

```rust title="AGL"
module app

type Money = new Int

let Money.zero: Money = Money(0)

pub let max_retries: Int = 3

let backoff_steps: Int = twice(max_retries)

fn twice(n: Int) -> Int {
  n * 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{max_retries} {backoff_steps} {Money.zero.value}")?
  return Ok(())
}
```

```text title="agl run"
3 6 0
```

- A constant states its type: `let max_retries = 3` at module level is
  `syntax-token-unexpected`, which expects the `:`.
- The initialiser is evaluated at compile time. It may call functions of the
  package, and those functions are pure: a constant never reads a file or a
  clock.
- An initialiser that traps is `type-constant-traps`, reported by
  `agl check`. An overflow in a constant never reaches a running program.
- A constant whose initialiser reads its own value, directly or through other
  constants, is `type-constant-cycle-forbidden`.
- There is no module-level `var`. A program has no global mutable state:
  state that changes is a `var` in a function, passed to whoever needs it.
- `pub` makes a constant visible outside its module. A constant of a type is
  read through the type, `Money.zero`.

## What the compiler rejects

### Assigning to a `let`

```rust title="AGL, rejected"
module app

fn total(prices: List<Int>) -> Int {
  let sum = 0
  for price in prices {
    sum = sum + price
  }
  return sum
}
```

```text title="agl check"
src/main.agl:6:5-6:8: error[name-binding-immutable] `sum` cannot be assigned: `sum` is bound with `let` or by a pattern, not `var`; only a `var` or a `mut` parameter can
  related 4:7-4:10: `sum` is bound here
  docs: agl explain name-binding-immutable
```

Declare the name with `var`.

### Binding a name twice in one block

```rust title="AGL, rejected"
module app

fn normalised(line: String) -> String {
  let text = line.trim()
  let text = text.lower()
  return text
}
```

```text title="agl check"
src/main.agl:5:7-5:11: error[name-shadowing-forbidden] `text` is already bound in this block
  related 4:7-4:11: `text` is bound here
  docs: agl explain name-shadowing-forbidden
```

Give the second value its own name, or join the steps into one expression:
`line.trim().lower()`.

### A binding that is never used

```rust title="AGL, rejected"
module app

fn area(width: Int; height: Int) -> Int {
  let scale = 2
  return width * height
}
```

```text title="agl check"
src/main.agl:4:7-4:12: error[name-binding-unused] `scale` is never used
  fix (safe): replace with `_`
    4:7-4:12 -> "_"
  docs: agl explain name-binding-unused
```

Remove the binding, or use it. `agl fix` writes `_`, which keeps the
expression and drops the name. The fix is `safe` when the value can be
discarded, and `review` or absent when it is, or may be, a `Result`, a
resource or a task.

### A change that nothing reads

```rust title="AGL, rejected"
module app

fn padded(rows: List<List<Int>>) -> List<List<Int>> {
  for row in rows {
    var r = row
    r.push(0)
  }
  return rows
}
```

```text title="agl check"
src/main.agl:6:5-6:14: error[name-change-unused] `r` is a copy of `row`, and nothing reads `r` after this change: `row` is not changed
  docs: agl explain name-change-unused
```

`var r = row` makes a copy, so `rows` keeps its values and the change is lost.
A change is an error when no path from it reaches a read of the variable:

- A change is an assignment to the variable or to a field of it. It is also a
  call that changes that variable and no other place, when the callee is pure
  and its result is `()` or is dropped with `let _ =`.
- The next pass of a loop is a path. A `var` declared in the loop's body is a
  new variable on each pass.
- A closure reads what it captures where the closure is made. A later change
  does not reach its copy. A deferred call reads where it runs.
- A change does not read its own variable: `n = n + 1` in a loop that never
  uses `n` is reported.
- `let _ = r` reads nothing. `let _ =` with a call in it reads what the call is
  given.

The rule is about the variable, not each value it holds: an initial value, or a
value overwritten before it is read, is not an error. A change to a place whose
type is not `Data` is not an error either, since it can close a channel. The
cost is that a dead change to a list of functions is missed.

There is no fix, since each repair is a guess at the intent. Change the original
value, use the changed one, or delete the change. When its operand calls
something that acts, keep that call under `let _ =`.

### `let mut`

```rust title="AGL, rejected"
module app

fn count_up(limit: Int) -> Int {
  let mut n = 0
  n = n + limit
  return n
}
```

```text title="agl check"
src/main.agl:4:3-4:10: error[foreign-let-mut] `let` bindings never change: a mutable variable is `var x = …`
  fix (review): write `var`
    4:3-4:10 -> "var"
  docs: agl explain foreign-let-mut
```

Write `var n = 0`.

## Coming from another language

| | AGL | Go | Rust | JavaScript |
| --- | --- | --- | --- | --- |
| Bind once | `let n = 1` | None: every variable can be assigned | `let n = 1;` | `const n = 1` |
| Variable | `var n = 1` | `n := 1`, `var n = 1` | `let mut n = 1;` | `let n = 1` |
| Constant | `let max: Int = 3` at module level | `const max = 3` | `const MAX: i64 = 3;` | `const max = 3` |
| Add one | `n = n + 1` | `n++`, `n += 1` | `n += 1;` | `n++`, `n += 1` |
| Rebind in the same block | `name-shadowing-forbidden` | A compile error with `:=` when no name on the left is new | Allowed | A `SyntaxError` with `let` |
| Shadow in an inner block | Allowed | Allowed | Allowed | Allowed |
| Unused local | `name-binding-unused` | A compile error | A warning | Nothing |
| Change that nothing reads | `name-change-unused` | Nothing | A warning for an assignment, nothing for a method call | Nothing |
| Declare without a value | None | `var n int`, the zero value | `let n;`, assigned once later | `let n`, `undefined` |
| Global variable | None | `var count int` at package level | `static mut`, in `unsafe` | `let` at module level |

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`name-binding-immutable`](../toolchain/diagnostics/name.md#name-binding-immutable), [`name-temporary-immutable`](../toolchain/diagnostics/name.md#name-temporary-immutable),
  [`name-shadowing-forbidden`](../toolchain/diagnostics/name.md#name-shadowing-forbidden), [`name-binding-unused`](../toolchain/diagnostics/name.md#name-binding-unused),
  [`name-change-unused`](../toolchain/diagnostics/name.md#name-change-unused),
  [`type-annotation-missing`](../toolchain/diagnostics/type.md#type-annotation-missing), [`syntax-assignment-target-invalid`](../toolchain/diagnostics/syntax.md#syntax-assignment-target-invalid),
  [`match-binding-pattern-refutable`](../toolchain/diagnostics/match.md#match-binding-pattern-refutable), [`call-discard-forbidden`](../toolchain/diagnostics/call.md#call-discard-forbidden),
  [`foreign-let-mut`](../toolchain/diagnostics/foreign.md#foreign-let-mut) and [`foreign-compound-assignment`](../toolchain/diagnostics/foreign.md#foreign-compound-assignment).
- For constants: [`type-constant-traps`](../toolchain/diagnostics/type.md#type-constant-traps), [`type-constant-cycle-forbidden`](../toolchain/diagnostics/type.md#type-constant-cycle-forbidden),
  [`type-constant-unfinished`](../toolchain/diagnostics/type.md#type-constant-unfinished) and [`type-constant-foreign-forbidden`](../toolchain/diagnostics/type.md#type-constant-foreign-forbidden).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 7, defines bindings, assignment and shadowing. Section 5 defines
  constants.
- [Functions](functions.md) covers `mut` parameters. [Match and patterns](match.md) covers
  the patterns a `let` accepts. [Modules and packages](modules.md) covers `pub` and
  imports.
- Tour lesson: [Values](../tour/02-values.md).
