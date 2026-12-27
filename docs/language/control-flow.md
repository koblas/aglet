# Control flow

`if` and `match` are expressions, and loops are statements. There are three
loops: `for` over a collection or a range, `while` over a condition, and
`for { }` with no condition. A `break` or `continue` that leaves through a
`match` names the loop it acts on.

## The problem

Control flow is where a habit from one language reads wrongly in another.

- **What `break` leaves.** In Go a bare `break` inside `switch` or `select`
  leaves only that statement, and the loop around it keeps running. C, Java
  and Swift do the same for `switch`. A reader with that habit and a reader
  without it disagree about the same line.
- **Truthiness.** In C, Python and JavaScript, `if count` and `if list` test
  for zero or for emptiness. The condition compiles whatever its type.
- **Several spellings of one loop.** Rust has `loop`, C has `for (;;)` and
  `while (1)`, and Go has `for { }`. A conditional value is `c ? a : b` in C
  and JavaScript, and `a if c else b` in Python.

AGL takes a `Bool` and nothing else as a condition, has one spelling for each
loop, and asks for the loop's name at the two places where a reader could be
wrong about what ends.

## The form

```rust title="AGL"
module app

fn sign(n: Int) -> String {
  if n < 0 {
    "negative"
  } else if n == 0 {
    "zero"
  } else {
    "positive"
  }
}

fn halvings(n: Positive) -> Int {
  var m = n.to_int()
  var steps = 0
  while m % 2 == 0 {
    m = m / 2
    steps = steps + 1
  }
  return steps
}

fn odd_total(xs: List<Int>; limit: Int) -> Int {
  var total = 0
  for x in xs {
    if x % 2 == 0 {
      continue
    }
    if total + x > limit {
      break
    }
    total = total + x
  }
  return total
}

fn countdown(from: Int) -> List<Int> {
  var out: List<Int> = []
  var n = from
  for {
    if n < 0 {
      break
    }
    out.push(n)
    n = n - 1
  }
  return out
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let size = if args.is_empty() { "no" } else { "some" }
  io.console.print(f"{size} arguments, {sign(-3)}, {sign(0)}")?
  io.console.print(f"{halvings(40)} {odd_total([1, 2, 3, 5, 7], limit: 10)}")?
  for n in countdown(2) {
    io.console.print(f"{n}")?
  }
  return Ok(())
}
```

```text title="agl run"
no arguments, negative, zero
3 9
2
1
0
```

`sign` is one `if` expression: each branch ends in a value, and the function
returns it. `size` in `main` is the same form on one line. `odd_total` adds 1,
3 and 5, skips 2 with `continue`, and leaves with `break` when 7 would pass
the limit.

## `if`

| Form | Rule |
| --- | --- |
| `if c { … }` | A statement. Its type is `()` |
| `if c { … } else { … }` | A statement, or a value when both branches end in an expression of one type |
| `if c { … } else if d { … } else { … }` | The same, chained |

- The condition is a `Bool`. A number, a list or an `Option` is
  `type-value-mismatch`: write the comparison, `xs.len() > 0` or
  `!xs.is_empty()`.
- The condition takes no parentheses, and the braces are required.
- An `if` used as a value has an `else`, and both branches have one type.
- There is no ternary operator. `c ? a : b` is `foreign-ternary-operator`.
- There is no `if let`. A value is taken apart with `match` or `guard let`,
  as [Match and patterns](match.md) describes.

`agl fmt` keeps an `if` on one line only where it is used as a value, as in
`let size = if … { "no" } else { "some" }`.

## Loops

| Form | Runs |
| --- | --- |
| `for x in xs { }` | Once per element of a `List`, a `Set` or a `Seq`. A `Set` gives them in no promised order |
| `for (key, value) in table { }` | Once per entry of a `Map`, in no promised order. Loop over `table.keys().sort()` for key order |
| `for i in 0..<n { }` | Once per integer in the range. [Ranges](ranges.md) gives the rules |
| `while c { }` | While the `Bool` condition `c` holds. `c` narrows the body, as an `if` condition does ([contracts](contracts.md)) |
| `while let Some(x) = e { }` | While `e`, an `Option` evaluated before each pass, is `Some` |
| `for { }` | Until a `break` or a `return` leaves it |

- A `for` loop walks the value the collection had when the loop began. A
  change to the collection inside the body does not change the walk.
- The name after `for` is a pattern that matches every element: a name, `_`
  or a tuple pattern. `for (i, x) in xs.enumerate()` gives each position with
  its element.
- A pass holds the whole element until it ends, the parts that the pattern
  does not name included. In `for (_, name) in pairs`, a `Sender` in the
  place of the `_` is released as the pass ends, so its
  [channel](concurrency.md#channels) does not close before that.
- The name is a copy taken from the element, so changing it is
  `name-binding-immutable`. `xs.update_all(fn(mut x) { ... })` changes every
  item of a `List` in place, and `m.update_all(fn(key, mut v) { ... })` every
  value of a `Map`: see
  [Changing every element](#changing-every-element). To change a `Set`, build
  a new one. To change one element, use `xs.update(i, …)` or
  `m.update(key, …)`: a `get`, a change and a put copy an element that is a
  collection itself, and
  [`format-element-copy-redundant`](../toolchain/diagnostics/format.md#format-element-copy-redundant)
  reports them.
- A `String` is not a collection: `for c in "text"` is
  `type-value-not-iterable`. `for c in "text".chars()` gives each character as
  a `Char`, and `for (i, c) in "text".chars().enumerate()` its position too:
  [Strings](strings.md#walking-text) says when each form fits. Each collection
  of `std.collections`, such as a `Deque` or a `Heap`, is walked with `seq()`.
- There is no C-style `for (i = 0; i < n; i++)`. It is `foreign-c-for-loop`,
  and the form is `for i in 0..<n`.
- The loop with no condition has one spelling. `while true { }` is
  `format-loop-condition-redundant`, and `loop { }` is `foreign-endless-loop`.
- A loop is a statement and has no value. A result leaves through a `var`
  declared before it, or through `return`.
- A `for { }` that no `break` leaves never ends: it has type `Never`, as
  `return` does. A function may end with one whatever its result type, and a
  `guard let` `else` block may end with one. A `break` in a nested loop counts
  only when it names the outer loop's label. A `for { }` that a `break` leaves
  has type `()`, like every other loop.

### Changing every element

A loop reads a collection. `update_all`, a method of `List` and `Map`, changes
one: it runs its body once on each item where the item sits.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var rows = [[1, 2], [], [3]]
  rows.update_all(fn(mut row) {
    if row.is_empty() {
      return
    }
    row.push(0)
  })
  io.console.print(string.debug(rows))?

  var prices = Map.from([("pear", 40), ("fig", 95)])
  prices.update_all(fn(name, mut price) { price = price + name.len() })
  io.console.print(string.debug(prices))?
  return Ok(())
}
```

```text title="agl run"
[[1, 2, 0], [], [3, 0]]
Map.from([("fig", 98), ("pear", 44)])
```

- The body of a `List` takes the item as `mut`. The body of a `Map` takes the
  key, then the value as `mut`. A `List` is walked first to last, a `Map` in no
  promised order.
- The body returns `()`. `return` ends it for that item only, and a `?` on a
  `Result` is `call-propagate-result-mismatch`. To stop early, or to pass an
  error on, loop over the indexes or the keys and call `update`.
- A body that names the collection reads it as it was before the call. That
  makes a second owner, so the collection's own storage is copied once, and
  each item's at its first change.
- No other type has `update_all`. A `SortedMap` and an `Lru` have `update` by
  key and a `Slots` has it by id, and an item of a `Set` or a `Heap` that
  changed could belong in another place.
- `map` builds a new list from an old one, and leaves the old one as it was.

### `while let`

`while let` is the loop for a source that runs out: a stack, a queue, lines
of input.

```rust title="AGL"
module app

fn drain(stack: List<Int>) -> Int {
  var rest = stack
  var total = 0
  while let Some(top) = rest.pop() {
    total = total + top
  }
  return total
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{drain([1, 2, 3])}")?
  return Ok(())
}
```

```text title="agl run"
6
```

The pattern is `Some(…)` and no other (`match-loop-pattern-invalid`). A loop
that matched `Ok` would end on the first error and drop it.

## `break`, `continue` and labels

`break` leaves a loop and `continue` starts its next pass. Bare, each acts on
the innermost loop. A loop takes a label, a name and a colon before `for` or
`while`, and `break name` or `continue name` acts on that loop.

```rust title="AGL"
module app

type Cell =
  | Wall
  | Open(cost: Int)
  | Exit

fn cost_to_exit(rows: List<List<Cell>>) -> Int {
  var total = 0
  grid: for row in rows {
    for cell in row {
      match cell {
        Wall => {
          continue grid
        },
        Open(cost) => {
          total = total + cost
        },
        Exit => {
          break grid
        },
      }
    }
  }
  return total
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let rows = [[Open(1), Wall, Open(50)], [Open(2), Exit, Open(50)], [Open(50)]]
  io.console.print(f"{cost_to_exit(rows)}")?
  return Ok(())
}
```

```text title="agl run"
3
```

A `Wall` abandons the rest of its row, and `Exit` ends the walk: the total is
1 from the first row and 2 from the second.

The rule says exactly when a label is written, so each jump has one form.

| The jump | Form |
| --- | --- |
| Acts on the innermost loop, directly in its body or inside `if` or `guard` | Bare. A label there is `syntax-loop-label-unused`, or `syntax-jump-label-redundant` when another jump of the loop needs the label |
| Leaves through a `match` or a `select` | Labelled, even when the loop is the innermost (`syntax-loop-label-missing`) |
| Acts on a loop other than the innermost | Labelled |

A label that no jump needs is `syntax-loop-label-unused`. A label differs
from the label of every loop around it (`syntax-loop-label-duplicate`), and a
jump names only a loop it is inside (`syntax-jump-label-unknown`).

`match` is an expression, and a `break` never stops at one. The label is
required anyway, because a reader from Go or C expects the opposite. The cost
is a name on loops that would not need one in Rust.

## What the compiler rejects

### A `break` inside `match` with no label

```rust title="AGL, rejected"
module app

type Step =
  | Stop
  | Charge(n: Int)

fn run(steps: List<Step>) -> Int {
  var total = 0
  for step in steps {
    match step {
      Stop => {
        break
      },
      Charge(n) => {
        total = total + n
      },
    }
  }
  return total
}
```

```text title="agl check"
src/main.agl:12:9-12:14: error[syntax-loop-label-missing] this `break` leaves through a `match` or a `select`, so it names the loop it acts on: `break run`. A `break` never stops at a `match` or a `select`
  fix (safe): name the loop
    12:14-12:14 -> " run"
    9:3-9:3 -> "run: "
  docs: agl explain syntax-loop-label-missing
```

`agl fix` labels the loop and names it at the jump. It chooses the label
`run` here; rename it where another word reads better.

### An `if` used as a value with no `else`

```rust title="AGL, rejected"
module app

fn label(n: Int) -> String {
  let size = if n < 10 { "small" }
  return size
}
```

```text title="agl check"
src/main.agl:4:26-4:33: error[call-value-unused] the value of this `String` expression is never used
  fix (review): discard it with `let _ =`
    4:26-4:26 -> "let _ = "
  docs: agl explain call-value-unused
src/main.agl:5:10-5:14: error[type-value-mismatch] expected `String`, found `()`
  docs: agl explain type-value-mismatch
```

Add the `else` branch. Without it the `if` is a statement of type `()`, so
`agl check` reports the unused `"small"` and the `()` that reaches `return`.

### `while true`

```rust title="AGL, rejected"
module app

fn spin(limit: Int) -> Int {
  var n = 0
  while true {
    n = n + 1
    if n > limit {
      break
    }
  }
  return n
}
```

```text title="agl check"
src/main.agl:5:3-5:13: error[format-loop-condition-redundant] a loop with no condition is written `for { … }`
  fix (safe): write `for`
    5:3-5:13 -> "for"
  docs: agl explain format-loop-condition-redundant
```

`agl fix` writes `for`.

### A jump out of a closure

```rust title="AGL, rejected"
module app

fn positives(xs: List<Int>) -> List<Int> {
  for x in xs {
    if x < 0 {
      break
    }
  }
  return xs.filter(fn(x) {
    if x < 0 {
      continue
    }
    return true
  })
}
```

```text title="agl check"
src/main.agl:11:7-11:15: error[syntax-enclosing-loop-missing] `continue` is outside a loop: it acts on the innermost loop of its own function or lambda, and a lambda cannot leave a loop around it
  docs: agl explain syntax-enclosing-loop-missing
```

A closure is its own function: return the value that says what to do, here
`return false`. The same diagnostic covers a `break` or `continue` outside
any loop.

## Coming from another language

| | AGL | Go | Rust | Python |
| --- | --- | --- | --- | --- |
| Conditional value | `if c { a } else { b }` | None: an `if` statement and a variable | `if c { a } else { b }` | `a if c else b` |
| Condition | A `Bool` | A `bool` | A `bool` | Any value |
| Each element | `for x in xs { }` | `for _, x := range xs { }` | `for x in &xs { }` | `for x in xs:` |
| Element and position | `for (i, x) in xs.enumerate() { }` | `for i, x := range xs { }` | `for (i, x) in xs.iter().enumerate() { }` | `for i, x in enumerate(xs):` |
| Count | `for i in 0..<n { }` | `for i := range n { }` | `for i in 0..n { }` | `for i in range(n):` |
| Condition loop | `while c { }` | `for c { }` | `while c { }` | `while c:` |
| No condition | `for { }` | `for { }` | `loop { }` | `while True:` |
| Until `None` | `while let Some(x) = e { }` | `for x, ok := next(); ok; x, ok = next() { }` | `while let Some(x) = e { }` | `while (x := e) is not None:` |
| Label | `grid: for … { break grid }` | `grid: for … { break grid }` | `'grid: for … { break 'grid }` | None |
| `break` inside `match` or `switch` | Names the loop, always | Leaves the `switch` | Leaves the loop | Leaves the loop |
| Loop as a value | None | None | `loop { break value }` | None |

Go's `for i := range n` needs Go 1.22. Python's `while (x := e)` needs
Python 3.8. `switch` and `case` are `foreign-switch-case`: the form is
`match`. The other borrowed forms are listed in
[Deliberate omissions](omissions.md).

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`syntax-loop-label-missing`](../toolchain/diagnostics/syntax.md#syntax-loop-label-missing), [`syntax-loop-label-unused`](../toolchain/diagnostics/syntax.md#syntax-loop-label-unused),
  [`syntax-loop-label-duplicate`](../toolchain/diagnostics/syntax.md#syntax-loop-label-duplicate), [`syntax-jump-label-redundant`](../toolchain/diagnostics/syntax.md#syntax-jump-label-redundant),
  [`syntax-jump-label-unknown`](../toolchain/diagnostics/syntax.md#syntax-jump-label-unknown), [`syntax-enclosing-loop-missing`](../toolchain/diagnostics/syntax.md#syntax-enclosing-loop-missing),
  [`format-loop-condition-redundant`](../toolchain/diagnostics/format.md#format-loop-condition-redundant), [`type-value-not-iterable`](../toolchain/diagnostics/type.md#type-value-not-iterable),
  [`name-binding-immutable`](../toolchain/diagnostics/name.md#name-binding-immutable),
  [`match-loop-pattern-invalid`](../toolchain/diagnostics/match.md#match-loop-pattern-invalid), [`call-value-unused`](../toolchain/diagnostics/call.md#call-value-unused), [`foreign-c-for-loop`](../toolchain/diagnostics/foreign.md#foreign-c-for-loop),
  [`foreign-endless-loop`](../toolchain/diagnostics/foreign.md#foreign-endless-loop), [`foreign-ternary-operator`](../toolchain/diagnostics/foreign.md#foreign-ternary-operator), [`foreign-if-let`](../toolchain/diagnostics/foreign.md#foreign-if-let) and
  [`foreign-switch-case`](../toolchain/diagnostics/foreign.md#foreign-switch-case).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 7, defines each form, the loop labels and the order of evaluation.
- [Ranges](ranges.md) covers `..<` and `..=`. [Match and patterns](match.md) covers
  `match`, patterns and `guard let`. [Functions](functions.md) covers
  `return`. [Concurrency](concurrency.md) covers `select`.
- Tour lesson: [Loops](../tour/07-loops.md).
