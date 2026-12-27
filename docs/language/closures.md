# Closures and iteration

A closure is a function written as a value: `fn(n) { n + 1 }`. It captures the
values it names by copy, and cannot assign to a captured variable or capture a
capability. Iteration follows from that: a function given to `map`, `filter` or
`fold` is pure, and a source with effects is read by a loop that names its
capability.

## The problem

A closure in Go, JavaScript, Python or Swift captures a variable, not a value.
Two closures made in one loop can share and change one counter, and a callback
that runs later sees whatever the variable holds by then. The reader of
`items.map(f)` cannot tell whether `f` also writes a file or changes a total
declared forty lines above.

Rust settles this with borrowing: a closure borrows or moves what it captures,
and the three traits `Fn`, `FnMut` and `FnOnce` say which. AGL has no borrows,
so it takes the plainer rule: a closure gets a copy, and a copy cannot be used
to change the original. The cost is that a loop which accumulates into a
variable is written as a `for` loop or a `fold`, never as a `map` with a side
effect.

## The form

```rust title="AGL"
module app

fn apply_twice(step: fn(Int) -> Int, start: Int) -> Int {
  step(step(start))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let bonus = 10
  let add_bonus = fn(n: Int) { n + bonus }
  let prices = [4, 15, 8, 23]
  let cheap = prices.filter(fn(p) { p < bonus })
  let total = prices.fold(0, fn(sum, p) { sum + p })
  io.console.print(f"{apply_twice(add_bonus, 1)} {cheap.len()} {total}")?
  return Ok(())
}
```

```text title="agl run"
21 2 50
```

`add_bonus` captures `bonus`. `fn(Int) -> Int` is the type of a function from
an `Int` to an `Int`, and a parameter of that type takes a closure or a named
function.

## Writing a closure

| Part | Form | Rule |
| --- | --- | --- |
| Parameters | `fn(p) { … }` | The type comes from the function type expected at that place, as in an argument to `filter` |
| Written types | `fn(n: Int) { … }` | Needed where nothing gives the type, as in `let add_bonus = …` |
| Tuple parameter | `fn((sku, count)) { … }` | A parameter may be a tuple pattern. An unused element is `_` |
| Unused parameter | `fn(inner) { … }` | A parameter is a name, never `_` alone. An unused one keeps its name |
| Body | `{ n + bonus }` | A single expression is the result. A body with statements ends in `return`, as a [function](functions.md) body does |
| Function type | `fn(Int, String) -> Bool` | Parameter types, then the result. `fn()` returns `()` |

A closure has no type parameters and no labelled parameters. `?` inside a
closure returns from the closure, not from the function around it.

## What a closure captures

A closure captures by value. Each name it uses from the surrounding scope is
copied into the closure when the closure is made, and later changes to the
variable do not reach the copy.

| Captured | Allowed | Otherwise |
| --- | --- | --- |
| A plain value: a number, a string, a record, a collection, a function | Yes, by copy | |
| An assignment to a captured `var`, or passing it as `mut` | No | `closure-capture-immutable` |
| A capability, such as `io` or `io.console` | No | `closure-capability-capture-forbidden` |
| A resource, such as an open file | No | `closure-resource-capture-forbidden` |

A closure written directly as the body of `update` captures less. `xs.update(i,
body)` on a `List` and `m.update(key, body)` on a `Map` change one item where it
sits, as `update` does on a `SortedMap`, an `Lru` and a `Slots`. `update_all` on a
`List` or a `Map` [changes every item](control-flow.md#changing-every-element), and
its body captures as little. The body captures each field path it names, such as
`self.width`, and not the record that holds the field:

```rust title="AGL"
module app

import std.string

type Grid = { rows: List<List<Int>>, width: Int }

fn Grid.widen(mut self, i: Int) -> Option<()> {
  self.rows
    .update(i, fn(mut row) { row.push(self.width) })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var grid = Grid(rows: [[1], [2]], width: 3)
  let first = grid.widen(0)
  let ninth = grid.widen(9)
  io.console.print(f"{string.debug(grid.rows)} {first.is_some()} {ninth.is_some()}")?
  return Ok(())
}
```

```text title="agl run"
[[1, 3], [2]] true false
```

A copy of `self` would hold `rows` too, and `update` would then have to copy the
list before each change. The table above applies to the field: a number read out
of a resource is allowed, and a field that is a resource is not. A body that uses
the whole variable, as in `self.total()`, captures all of it, and so does a
closure bound to a name before the call.

A closure that needs authority takes it as a parameter. That is why the
closure given to `io.isolate` or to a task group's `spawn` has a parameter: the
caller hands the capability in, and the closure cannot carry it anywhere else.
[Capabilities](capabilities.md) and [Values and resources](resources.md) give the rules
on each side.

## `List` methods and `seq()`

`List` methods such as `map` and `filter` are eager: each call runs at once and
returns a new list. `seq()` gives a `Seq<T>`, a lazy description of zero or
more values. Adapters on a `Seq` run nothing, and a consumer or a `for` loop
traverses it.

```rust title="AGL"
module app

import std.string

fn squares_below(limit: Int) -> List<Int> {
  Seq.count_from(1)
    .map(fn(n) { n * n })
    .keep_while(fn(sq) { sq < limit })
    .to_list()
}

fn powers_of_two(limit: Int) -> Seq<Int> {
  Seq.unfold(1, fn(n) {
    if n < limit {
      Some((n, n * 2))
    } else {
      None
    }
  })
}

fn low_stock(counts: Map<String, Int>; threshold: Int) -> List<String> {
  counts.seq()
    .filter(fn((_, count)) { count < threshold })
    .map(fn((sku, _)) { sku })
    .to_list()
    .sort()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let prices = [4, 15, 8, 23]
  let doubled = prices.map(fn(p) { p * 2 })
    .filter(fn(p) { p > 10 })
  let first_big = prices.seq()
    .map(fn(p) { p * 2 })
    .find(fn(p) { p > 10 })
  io.console.print(f"{string.debug(doubled)} {string.debug(first_big)}")?
  io.console.print(string.debug(squares_below(50)))?
  var sum = 0
  for power in powers_of_two(20) {
    sum = sum + power
  }
  io.console.print(f"{sum}")?
  let stock = Map.from([("bolt", 2), ("nut", 40), ("washer", 1)])
  io.console.print(string.debug(low_stock(stock, threshold: 5)))?
  return Ok(())
}
```

```text title="agl run"
[30, 16, 46] Some(30)
[1, 4, 9, 16, 25, 36, 49]
31
["bolt", "washer"]
```

`doubled` builds a list of four items and then a list of three. `first_big`
builds no list, and stops at the second price: `find` asks for items one at a
time. `squares_below` starts from `Seq.count_from(1)`, which has no end, and
`keep_while` bounds it. `low_stock` sorts its list, because a `Map` gives its
entries in no promised order.

| | `List` method | `Seq` |
| --- | --- | --- |
| Runs | At the call | When a consumer or a `for` loop asks |
| Each step returns | A new `List` | A new `Seq`, with nothing computed |
| May be unbounded | No | Yes: `Seq.count_from`, `Seq.repeat`, `Seq.unfold` |
| Stops early | No | Yes: `find`, `first`, `limit`, `keep_while` |
| Has `==`, can be stored in a `Data` type | Yes | No: it holds functions. Call `to_list()` first |

The adapters are `map`, `filter`, `filter_map`, `flat_map`, `limit`, `skip`,
`keep_while`, `skip_while`, `chain`, `zip`, `enumerate` and `chunks`. The
consumers are `to_list`, `to_set`, `fold`, `count`, `first`, `last`, `find`,
`any`, `all`, `min`, `max` and `split_first`. The adapter for "the first n
items" is `limit`, because `take` is a reserved word. A consumer on an
unbounded `Seq` does not return unless an adapter bounds it first.

A `Seq` can be traversed any number of times, and each traversal gives the same
values. `Seq.unfold(start, step)` defines one from a state and a step: `step`
returns `None` to stop, or `Some((item, next_state))` to give an item and go on.

## Iteration and the purity line

A function with no capability parameter is pure: the same arguments give the
same result. A closure cannot capture a capability, so every closure given to a
`List` or `Seq` method is pure. The order and timing of a lazy chain therefore
cannot be observed, and `map` can never hide a write.

Iteration has two forms, one on each side of that line.

| | Pure | With effects |
| --- | --- | --- |
| What it is | A `List`, `Set`, `Map` or `Seq<T>` value | A method that returns `Result<Option<T>, E>` |
| Loop | `for x in items { }` | `while let Some(x) = source.recv(io)? { }` |
| Ends when | The values run out | The method returns `Ok(None)` |
| A failure | Cannot happen | Leaves through the `?` at the loop |
| In the library | `xs.seq()`, `Seq.range`, `Seq.unfold` | `Receiver.recv`, `Reader.read_line`, `Console.read_line` |

```rust title="AGL"
module app

import std.stream

fn count_chars(io: Io) -> Result<Int, stream.Error | Cancelled> {
  var count = 0
  while let Some(line) = io.console.read_line()? {
    count = count + line.len()
  }
  return Ok(count)
}
```

The loop keeps the capability and the error in view: `io` is named, and `?`
marks where a failure leaves. There is no iterator interface and no `yield`. A
type makes itself iterable by offering a method that returns a `Seq`.
[Control flow](control-flow.md) covers `for` and `while let`.

## What the compiler rejects

### Assigning to a captured variable

```rust title="AGL, rejected"
module app

pub fn total(prices: List<Int>) -> Int {
  var sum = 0
  let _ = prices.map(fn(p) {
    sum = sum + p
    return p
  })
  return sum
}
```

```text title="agl check"
src/main.agl:6:5-6:8: error[closure-capture-immutable] `sum` is captured by this closure, which works on its own copy, so it cannot be assigned: return the new value from the closure instead
  related 4:7-4:10: `sum` is bound here
  docs: agl explain closure-capture-immutable
```

This is the accumulating callback of JavaScript's `forEach`. Write
`prices.fold(0, fn(sum, p) { sum + p })`, or a `for` loop that assigns to `sum`.

### A parameter with no type to infer

```rust title="AGL, rejected"
module app

pub fn doubled(prices: List<Int>) -> List<Int> {
  let double = fn(price) { price * 2 }
  return prices.map(double)
}
```

```text title="agl check"
src/main.agl:4:19-4:24: error[closure-parameter-type-missing] cannot infer the type of `price`: a function literal's parameter takes its type from the expected function type or has it written out, and this one has neither; write it after the name, as in `price: Int`
  docs: agl explain closure-parameter-type-missing
```

Write `fn(price: Int)`, or pass the closure straight to `map`, which gives the
parameter its type. The type is not worked out from the later use, as it is in
Rust.

### Capturing a capability

```rust title="AGL, rejected"
module app

pub fn announce(io: Io, names: List<String>) -> Result<(), Cancelled> {
  let lines = names.map(fn(name) { io.console.print(name) })
  for line in lines {
    line?
  }
  return Ok(())
}
```

```text title="agl check"
src/main.agl:4:36-4:38: error[closure-capability-capture-forbidden] this closure captures `io`, a capability (`Io`): a closure that needs it takes it as a parameter
  related 4:25-4:27: the closure
  docs: agl explain closure-capability-capture-forbidden
```

Printing is an effect, so it belongs in a loop:
`for name in names { io.console.print(name)? }`.

## Coming from another language

| | AGL | Go | Rust | JavaScript |
| --- | --- | --- | --- | --- |
| Closure | `fn(n) { n + 1 }` | `func(n int) int { return n + 1 }` | `\|n\| n + 1` | `n => n + 1` |
| Function type | `fn(Int) -> Int` | `func(int) int` | `impl Fn(i64) -> i64` | None |
| Capture | A copy | The variable | A borrow, or a move with `move` | The variable |
| Change a captured variable | `closure-capture-immutable` | Allowed | Allowed in an `FnMut` | Allowed |
| Lazy chain | `xs.seq().map(f)` | `iter.Seq` and a loop, from Go 1.23 | `xs.iter().map(f)` | Iterator helpers, from ES2025 |
| Realise it | `.to_list()` | `slices.Collect(seq)` | `.collect()` | `.toArray()` |
| First n items | `.limit(n)` | A loop with `break` | `.take(n)` | `.take(n)` |
| Generator | `Seq.unfold(start, step)` | A function that calls `yield` | `std::iter::from_fn` | `function*` with `yield` |

`x => …`, `|x| …` and `lambda x:` are `foreign-arrow-lambda`. `.iter()`,
`.collect()` and `.take(n)` are `foreign-iterator-method`, and `yield` is
`foreign-yield-statement`. [Deliberate omissions](omissions.md) lists the
others.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`closure-capture-immutable`](../toolchain/diagnostics/closure.md#closure-capture-immutable), [`closure-parameter-type-missing`](../toolchain/diagnostics/closure.md#closure-parameter-type-missing),
  [`closure-capability-capture-forbidden`](../toolchain/diagnostics/closure.md#closure-capability-capture-forbidden), [`closure-resource-capture-forbidden`](../toolchain/diagnostics/closure.md#closure-resource-capture-forbidden),
  [`type-value-not-iterable`](../toolchain/diagnostics/type.md#type-value-not-iterable) and [`call-value-not-callable`](../toolchain/diagnostics/call.md#call-value-not-callable).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 5, defines closures and capture. Section 7 defines iteration and the
  six rules a `Seq` obeys, and section 13 lists every `Seq` function with the
  order in which adapters pull.
- [Functions](functions.md) covers named functions and how a body returns.
  [Concurrency](concurrency.md) covers the closures given to `spawn`.
