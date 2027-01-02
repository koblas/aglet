# AGL guide

## Working in AGL

AGL is statically typed, with no `null`, no exceptions and no hidden effects. This guide is the core
of the language. The rest is in topics: `agl explain <topic>` prints one, and the last section lists
them.

A program is a package: a directory with an `agl.toml` and `.agl` files under `src/`. From there:

```sh
agl check
agl fix
agl fmt
agl test
```

`agl check` prints nothing when the package is clean, else one diagnostic per mistake, usually with a
fix. `agl fix` applies the `safe` fixes, layout and labels included, and `agl fmt` only the layout.
`agl explain <name>` prints the rule behind a diagnostic. There are no warnings.

## A whole program and its test

`agl.toml`:

```toml
[package]
name = "app"
version = "0.1.0"
edition = "2027"
```

`src/main.agl` (a file under `src/<dir>/` says `module app.<dir>`):

```agl
module app

import std.string

// Words of a line, with runs of spaces skipped.
fn words(line: String) -> List<String> {
  line.split(" ")
    .filter(fn(w) { !w.is_empty() })
}

fn summary(line: String) -> String {
  let found = words(line)
  let joined = string.join(found, separator: ",")
  return f"{found.len()} words: {joined}"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for arg in args {
    io.console.print(summary(arg))?
  }
  return Ok(())
}
```

`src/main_test.agl` belongs to the same module and sees its private items:

```agl file=src/main_test.agl
module app

fn test_words_skip_extra_spaces(t: Test) {
  t.equal(words(" a  b "), want: ["a", "b"])
  t.check(that: words("").is_empty(), reason: "no words")
}
```

`main` always has this signature; its error type may be any with `Show`. `?` gives the `Ok` value, or
returns the `Err` from the function.

## Declarations and types

```agl
module app

// A record, a sum, and a newtype (read with `.value`).
type Point = { x: Int, y: Int }

type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

type OrderId = new Int

// A module constant. With two or more fields, every label is written, in order;
// a single field takes none.
let unit_square: Shape = Rect(width: 1, height: 1)

type Cents = Int in 0..=1_000_000

// `ensures` says what every result satisfies. `agl test` generates arguments
// and checks it, with no test to write.
fn half_up(amount: Cents) -> Int
  ensures result * 2 == amount || result * 2 == amount + 1
{
  (amount + 1) / 2
}

fn next_id(id: OrderId) -> OrderId {
  OrderId(id.value + 1)
}

fn right_by(p: Point, dx: Int) -> Point {
  Point(x: p.x + dx, ..p)
}

// A `match` covers every case. With two or more fields, a bare name in a
// pattern is the field's own name; a single field takes any name.
fn area(shape: Shape) -> Int {
  match shape {
    Circle(r) => 3 * r * r,
    Rect(width: w, height: h) => w * h,
    Dot => 0,
  }
}

fn grade(score: Int) -> String {
  match score {
    100 => "top",
    70..=99 => "pass",
    _ => "fail",
  }
}

// A method names its type. `impl Show` lets `f"{p}"` print one.
fn Point.show(self) -> String { f"({self.x}, {self.y})" }

impl Show for Point

fn Point.shift(mut self, dx: Int) {
  self.x = self.x + dx
}

fn label(n: Int) -> String {
  let size = if n < 10 { "small" } else { "large" }
  return f"{n} is {size}"
}

fn even_total(xs: List<Int>; limit: Int) -> Int {
  var total = 0
  for x in xs {
    if x % 2 != 0 {
      continue
    }
    total = total + x
  }
  for i in 0..<limit {
    total = total + i
  }
  while total > 100 {
    total = total - 100
  }
  return total
}

// `guard let` binds or leaves. A lambda is `fn(params) { body }`, and its type
// `fn(Int) -> Int`.
fn min_max(xs: List<Int>) -> Option<(Int, Int)> {
  guard let Some(first) = xs.first() else {
    return None
  }
  let low = xs.fold(first, fn(m, x) { m.min(x) })
  let high = xs.fold(first, fn(m, x) { m.max(x) })
  return Some((low, high))
}

fn spread(xs: List<Int>) -> Int {
  let (low, high) = min_max(xs).or((0, 0))
  return high - low
}

fn twice(f: fn(Int) -> Int, x: Int) -> Int {
  f(f(x))
}
```

- `let` binds once; `var` can be assigned, and so can its fields. A name is bound once in a block. An
  unused binding is an error; so is a changed `var` that nothing reads.
- A type is written only where nothing else gives it: `var xs: List<Int> = []`.
- `Int` is 64-bit and traps on overflow. No number becomes a `Float` by itself: `n.to_float()`.
- `len` gives a `Natural`, so a `var` that starts from it and may go below 0 needs its type:
  `var i: Int = xs.len()`.
- `f"{expr}"` interpolates any type with `Show`; `\{` is a brace there. A placeholder holds no string
  literal: bind it to a name first.
- `'a'` is a `Char`, not a number: `for c in s.chars()`.
- Loops: `for x in xs` over a `List`, `Set`, `Seq` or `Map` (`for (k, v) in m`), with `x` a copy;
  `for i in a..<b` or `a..=b`; `while`; `while let Some(x) = e { }`; `for { }` with `break`.
- `pub` shows an item outside its module, and a `pub fn` names only `pub` types. `import app.geometry`
  names a module, whose items are then `geometry.cells(…)`.
- `assert cond, "why"` traps when false. `todo` stands for code not yet written.

## Rules that differ from Go, Rust and TypeScript

**A function or lambda body with statements ends in `return`.** Only a body that is one expression is
its own value. A function with no result needs no `return`. A block in an `if` or a `match` arm is
different: its last expression is its value, and `return` there leaves the whole function.

**Parameters before `;` are positional; after it, labelled at every call.** Two positional parameters
of one type, or a positional `Bool`, are errors.

**`mut` is written at the parameter and at the call**, but not for a method's `mut self`.

```agl
module app

fn clamp(n: Int; low: Int, high: Int) -> Int {
  let floor = n.max(low)
  return floor.min(high)
}

fn add_tax(total: mut Int; percent: Int) {
  total = total + total * percent / 100
}

fn priced(base: Int) -> Int {
  var price = clamp(base, low: 0, high: 500)
  add_tax(mut price, percent: 8)
  return price
}

fn fee(n: Int) -> Int {
  let rate = if n < 10 {
    1
  } else {
    let extra = n / 10
    extra + 1
  }
  return n * rate
}
```

**Values copy.** Assigning or passing never shares a mutable thing, and there are no references. To
change an item inside a collection, use `update`, not a `get` and an `insert`.

**Effects need a capability parameter.** `Io` and its parts (`io.console`, `io.fs`, `io.clock`, …) are
passed as parameters, never stored in a field or captured by a closure. A function without one is pure. Narrow one where it is
passed: `load(io.fs.read_only(), path)`. A `capability type JobIo = { files: FsRead, log: Log }` passes a
few as one parameter.

**Errors are values.** `Result<T, E>` for failure, with `E` a type or a union of types; `Option<T>` for
absence. A `Result` may not be dropped: use `?` or `match`. `Err(_) => fallback` is refused
(`match-error-ignored`): name what may be dropped, `Err(fs.NotFound(_)) => fallback`, then
`Err(e) => return Err(e)`. `Err(_) => return Err(Mine)` is fine. List no error that is never returned.

```agl
module app

import std.fs

type ParseError =
  | Blank
  | NotANumber(text: String)

type TooLarge = { limit: Int }

fn quantity(text: String) -> Result<Int, ParseError | TooLarge> {
  if text.is_empty() {
    return Err(Blank)
  }
  let n = Int.parse(text).ok_or(NotANumber(text))?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}

fn explain_failure(text: String) -> String {
  match quantity(text) {
    Ok(n) => f"ok {n}",
    Err(Blank) => "blank",
    Err(NotANumber(bad)) => f"not a number: {bad}",
    Err(e is TooLarge) => f"over {e.limit}",
  }
}

fn load(files: FsRead, path: String) -> Result<List<String>, fs.Error | Cancelled> {
  let text = files.read_string(path)?
  return Ok(text.lines())
}
```

`e is T` must use `e`. To tell a type apart without its value, write its pattern: `Err(TooLarge(_))`.

**Refinements are proved by the checker.** `type Percent = Int in 0..=100` is an `Int` kept in range;
`Natural` is 0 and up, `Positive` 1 and up. A comparison, a `match` arm or an `assert` narrows a name.
`Percent.of(n)` gives an `Option`. A divisor must be known not to be 0: take a `Positive`, or test
`if d != 0` first.

**Forms that do not exist**, and what to write:

- `x += 1`: `x = x + 1`. `xs[i]`: `xs.get(i)`, an `Option`. `"a" + b`: `f"a{b}"`.
- `.unwrap()`: `match` or `?`; `.or(fallback)` on an `Option` only. `if let`: `match` or `guard let`. `c ? a : b`:
  `if c { a } else { b }`.
- `impl T { fn f(self) }`: `fn T.f(self)` at the top level. A built-in type takes no new methods.
- `p.0`: `let (a, b) = p`, or `fn((a, b)) { … }` in a lambda.
- Match guards and `1 | 2 =>`: one arm per value. An assignment in an arm needs braces:
  `_ => { x = 2 },`. An unused lambda parameter keeps its name, never `_` alone; an unused part of a
  tuple is `_`: `fn((_, x)) { x }`.
- Tuples have no order. To sort on several keys, `impl Ord` for the item type.

<!--
```agl reject=name-private-type-exposed
module app

type Problem = | Empty

pub fn run() -> Result<Int, Problem> {
  Err(Empty)
}
```

```agl reject=name-binding-immutable
module app

fn f() -> Int {
  let x = 1
  x = 2
  return x
}
```

```agl reject=name-binding-unused
module app

fn f(x: Int) -> Int {
  let y = x
  return x
}
```

```agl reject=name-change-unused
module app

fn f(rows: List<List<Int>>) {
  for row in rows {
    var r = row
    r.push(0)
  }
}
```

```agl reject=name-member-unknown
module app

type Shape =
  | Circle(radius: Int)
  | Dot

fn f() -> Shape {
  Shape.Circle(2)
}
```

```agl reject=name-shadowing-forbidden
module app

fn f() -> Int {
  let (a, a) = (1, 2)
  return a
}
```

```agl reject=name-shadowing-forbidden
module app

fn f() -> Int {
  let x = 1
  let x = x + 1
  return x
}
```

```agl reject=type-bound-not-satisfied
module app

type Point = { x: Int, y: Int }

fn show(p: Point) -> String { f"{p}" }
```

```agl
module app

type Shape =
  | Rect(width: Int, height: Int)
  | Dot

fn area(shape: Shape) -> Int {
  match shape {
    Rect(width: w, height: h) => w * h,
    Dot => 0,
  }
}
```

```agl reject=match-field-unknown
module app

type Shape =
  | Rect(width: Int, height: Int)
  | Dot

fn area(shape: Shape) -> Int {
  match shape {
    Rect(w, h) => w * h,
    Dot => 0,
  }
}
```

```agl reject=lex-placeholder-invalid unformatted
module app

fn f(xs: List<String>) -> String { f"{xs.len()} {"x"}" }
```

```agl reject=call-return-missing
module app

fn f(x: Int) -> Int {
  let y = x + 1
  y
}
```

```agl reject=call-positional-type-duplicate
module app

fn area(width: Int, height: Int) -> Int {
  width * height
}
```

```agl reject=call-bool-label-missing
module app

fn render(n: Int, verbose: Bool) -> Int {
  if verbose {
    n
  } else {
    0
  }
}
```

```agl reject=call-mode-marker-mismatch
module app

fn bump(count: mut Int) {
  count = count + 1
}

fn f() -> Int {
  var n = 0
  bump(n)
  return n
}
```

```agl reject=capability-storage-forbidden
module app

type App = { console: Console }
```

```agl reject=closure-capability-capture-forbidden
module app

fn run(io: Io) -> Result<(), Cancelled> {
  let say = fn(s: String) -> Result<(), Cancelled> { io.console.print(s) }
  return say("hi")
}
```

```agl reject=contract-refinement-not-proved
module app

type Percent = Int in 0..=100

fn pct(n: Int) -> Percent { n }
```

```agl reject=contract-divisor-zero
module app

fn per_item(total: Int; count: Int) -> Int {
  total / count
}
```

```agl reject=syntax-token-unexpected unformatted
module app

fn small(n: Int) -> Bool {
  match n {
    1 | 2 => true,
    _ => false,
  }
}
```

```agl reject=syntax-token-unexpected unformatted
module app

fn reset(n: Int) -> Int {
  var x = n
  match n {
    _ => x = 0,
  }
  return x
}
```

```agl reject=call-discard-forbidden
module app

fn parse(text: String) -> Result<Int, String> {
  Int.parse(text).ok_or(text)
}

fn ignore() {
  let _ = parse("1")
}
```

```agl reject=syntax-token-unexpected unformatted
module app

fn ones(xs: List<Int>) -> List<Int> {
  xs.map(fn(_) { 1 })
}
```

```agl reject=call-arguments-mismatch
module app

type Shape =
  | Rect(width: Int, height: Int)

fn square() -> Shape {
  Rect(2, 2)
}
```

```agl reject=type-bound-not-satisfied
module app

fn by_pair(pairs: List<(Int, Int)>) -> List<(Int, Int)> {
  pairs.sort()
}
```

```agl reject=name-binding-unused
module app

type A = { n: Int }

type B = { n: Int }

fn f(r: Result<Int, A | B>) -> Int {
  match r {
    Ok(n) => n,
    Err(e is A) => 0,
    Err(B(_)) => 1,
  }
}
```

```agl reject=match-error-ignored
module app

type Blank = { line: Int }

fn lines(r: Result<Int, Blank>) -> Int {
  match r {
    Ok(n) => n,
    Err(_) => 0,
  }
}
```

```agl reject=contract-refinement-not-proved
module app

fn f(xs: List<Int>) -> Int {
  var i = xs.len()
  i = i - 1
  return i
}
```

```agl
module app

type Blank = { line: Int }

type TooLarge = { limit: Int }

fn advice(r: Result<Int, Blank | TooLarge>) -> String {
  match r {
    Ok(_) => "fine",
    Err(e is TooLarge) => f"stay under {e.limit}",
    Err(Blank(_)) => "write a number",
  }
}

fn sum_of_values(pairs: List<(String, Int)>) -> Int {
  pairs.fold(0, fn(sum, (_, n)) { sum + n })
}

fn last_filled(xs: List<String>) -> Int {
  var i: Int = xs.len()
  while i > 0 && xs.get(i - 1).or("").is_empty() {
    i = i - 1
  }
  return i - 1
}
```
-->

## Standard library

No import is needed for these types. An index out of range, negative included, gives `None`.

- `String`: `len`, `is_empty`, `contains`, `starts_with`, `ends_with`, `find`, `slice(from:, to:)`,
  `split`, `lines`, `trim`, `upper`, `lower`, `replace(from:, to:)`, `chars`; `Int.parse(s)` is an
  `Option`. In `std.string`: `join(parts, separator:)`, `concat`, `from_chars`.
- `List`: `len`, `is_empty`, `get`, `first`, `last`, `push`, `pop`, `append`, `replace(i, x)`,
  `update(i, fn(mut x) { … })`, `update_all`, `remove(i)`, `slice(from:, to:)`, `map`, `filter`,
  `fold(start, fn(acc, x) { … })`, `any`, `all`, `find`, `contains`, `sort`, `sort_by(key)`,
  `reverse`, `enumerate`, `zip`, `seq`.
- `Map`: `Map.from([(k, v)])`, empty `Map.from([])`, `get`, `has`, `insert(k, v)`, `update(k, fn(mut v) { … })`, `remove`,
  `keys`, `values`, `len`. `Set`: `Set.from([x])`, `insert`, `has`, `remove`, `to_list`. Neither has
  an order: sort what you show, or use `SortedMap` of `std.collections`.
- `Option`: `or(fallback)`, `map`, `ok_or(error)`, `is_some`, `is_none`. `Result`: `map`, `map_err`,
  `and_then`, `is_ok`, `is_err`.
- `Seq` (lazy, from `xs.seq()`): `map`, `filter`, `filter_map`, `skip(n)`, `limit(n)`, `to_list`.

Look a name up; do not guess it from another language. `agl query members List` prints every method
with its signature. The other kinds are `find`, by signature shape (`"String, String -> Int"`), and
`def`, `refs`, `callers` and `impls`, for declarations and uses in your code.

## Topics

`agl explain <topic>` prints one, with examples. Read it before you first use what it covers.

| Topic | Holds |
| --- | --- |
| `strings` | Every string and `Char` call by example |
| `lists` | Every list call by example, indexes, sorting on several keys |
| `maps` | `Map` and `Set` by example, changing a value in place, order |
| `options` | `Option` and `Result` calls by example |
| `sequences` | `Seq`: ranges, lazy steps, `unfold` |
| `methods` | Interfaces, `impl`, generics, methods on a newtype |
| `refinements` | What the checker proves, and how to help it |
| `files` | The parts of `Io`, files, standard input |
| `time` | Durations, the clock, deadlines |
| `tasks` | Running tasks at once, in groups |
| `channels` | Channels and `select` |
| `contracts` | `requires` and `ensures`: what a function promises, checked with no test to write |
| `testing` | Generated values, simulated input and files, reading a failure |
| `habits` | Forms from other languages, with the AGL form of each |
| `commands` | The usual commands, exit status, `--json`, reading a diagnostic |
