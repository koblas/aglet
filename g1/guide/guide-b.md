# AGL guide

## Working in AGL

AGL is a statically typed language with no `null`, no exceptions and no hidden effects. Every
code block below is checked by the toolchain: each example passes the checker, the formatter
and its tests as written, and the one in the last section shows a real diagnostic.

A program is a package: a directory with an `agl.toml` and `.agl` files under `src/`. Work in a
loop, from the package directory:

```sh
agl check
agl fix
agl fmt
agl test
```

`agl check` prints nothing and exits 0 when the package is clean. Otherwise it prints one
diagnostic per mistake, each with a name such as `call-return-missing`, and usually a fix.
`agl fix` applies the fixes marked `safe`, `agl fmt` changes only the layout, and `agl explain
<name>` prints the rule behind a name. Read the names: they say what is wrong. Only `agl check`
reports layout and the other `format-…` names: `format-conversion-redundant`,
`format-literal-conversion-redundant`, `format-loop-condition-redundant` (`while true`),
`format-return-redundant` (a body that is only `return e`) and `format-negated-test-redundant`
(`!x.is_some()`). Those five change the code, so `agl fix` rewrites them, never `agl fmt`.
`agl test` and `agl run` read a file in any layout and stop on every other diagnostic, so run
`agl fix` before you commit, not while you write.

## A whole program and its test

`agl.toml`:

```toml
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[bootstrap.experiment]
labels = "always"
```

`src/main.agl`. Every file starts with `module`, then the package name; a file under
`src/<dir>/` says `module app.<dir>`.

```agl
module app

import std.string

// Words of a line, with runs of spaces skipped.
fn words(line: String) -> List<String> {
  line.split(separator: " ")
    .filter(keep: fn(w) { !w.is_empty() })
}

fn summary(line: String) -> String {
  let found = words(line: line)
  let joined = string.join(parts: found, separator: ",")
  return f"{found.len()} words: {joined}"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for arg in args {
    io.console.print(line: summary(line: arg))?
  }
  return Ok(())
}
```

`src/main_test.agl`, beside it. A test file belongs to the same module and sees its private
items. A test is a function named `test_…` that takes one `Test`; there is no `test` keyword.

```agl file=src/main_test.agl
module app

fn test_words_skip_extra_spaces(t: Test) {
  t.equal(got: words(line: " a  b "), want: ["a", "b"])
}

fn test_summary_counts_and_joins(t: Test) {
  t.equal(got: summary(line: "x y"), want: "2 words: x,y")
}
```

- `main` is always `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, where `E` has
  `Show`. `Cancelled` is the error of every operation that can block, printing included.
- `io` is the only way to reach the world. `io.console.print(line: text)` returns a `Result`, so it is
  followed by `?` or returned.
- `?` on a `Result` gives the `Ok` value or returns the `Err` from the function.

## Declarations and types

```agl
module app

// A record: fields by name. Built with labels, read with `.`.
type Point = { x: Int, y: Int }

// A sum: a closed set of variants, read with `match`.
type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

// A newtype: a distinct type, built with `OrderId(7)`, read with `.value`.
type OrderId = new Int

// A module constant.
let origin: Point = Point(x: 0, y: 0)

fn area(shape: Shape) -> Int {
  match shape {
    Circle(r) => 3 * r * r,
    Rect(width, height) => width * height,
    Dot => 0,
  }
}

fn label(n: Int) -> String {
  let size = if n < 10 { "small" } else { "large" }
  return f"{n} is {size}"
}

fn next_id(id: OrderId) -> OrderId {
  OrderId(id.value + 1)
}

// Literal and range patterns: `Int`, `String`, `Bool`.
fn opposite(side: String) -> String {
  match side {
    "left" => "right",
    "right" => "left",
    _ => side,
  }
}
```

- `let` binds once; `var` can be assigned, and so can its fields: `p.x = 3`. Assigning to a
  `let` is `name-binding-immutable`. A binding may shadow a name of an enclosing scope until its
  block ends, but not one bound earlier in the same block, and one pattern or parameter list
  may not bind a name twice (`name-shadowing-forbidden`),
  and an unused local is `name-binding-unused`; name it `_`.
- A type annotation is needed only where nothing else gives the type: `var xs: List<Int> = []`.
- `if`, `match` and blocks are expressions. An `if` used as a value needs `else`. A `match` must
  cover every case, with no guards; `_` matches anything. Literals (`"left"`, `3`, `true`)
  and `Int` ranges (`1..=9`) are patterns.
- Integers are `Int` (64-bit) unless written otherwise; overflow traps. `Float` is separate and
  nothing converts implicitly: `n.to_float()`. Strings are `"…"`; `f"{expr}"` interpolates,
  and `\{` is a literal brace there. A placeholder holds no string literal and no brace
  (`lex-placeholder-invalid`): bind the value to a name first. In a plain string braces are
  ordinary (`"[0-9]{3}"`), except that `{x}` where `x` is a binding in scope is
  `name-plain-placeholder-forbidden`: add `f`, or write `\{`.
- A one-field constructor takes its value without a label: `OrderId(7)`. A variant is named
  alone, never through its type: `Shape.Circle(2)` is `name-member-unknown`.
- With two or more fields, a bare name in a pattern is the field's own name, as in
  `Rect(width, height)`; to bind other names, write `Rect(width: w, height: h)`.

```agl file=src/more.agl
module app

// `guard let` binds an `Option`'s value or leaves; tuples are taken apart by
// pattern.
fn min_max(xs: List<Int>) -> Option<(Int, Int)> {
  guard let Some(first) = xs.first() else {
    return None
  }
  var low = first
  var high = first
  for x in xs {
    low = low.min(other: x)
    high = high.max(other: x)
  }
  return Some((low, high))
}

fn spread(xs: List<Int>) -> Int {
  match min_max(xs: xs) {
    Some((low, high)) => high - low,
    None => 0,
  }
}

fn grade(score: Int) -> String {
  match score {
    90..=100 => "A",
    70..=89 => "B",
    _ => "C",
  }
}

// A function type, and a lambda: `fn(params) { body }`.
fn twice(f: fn(Int) -> Int, x: Int) -> Int {
  f(f(x))
}

fn five() -> Int {
  twice(f: fn(n) { n + 2 }, x: 1)
}

fn length_or_problem(text: String) -> Int {
  guard let Ok(n) = Int.parse(text: text).ok_or(error: "not a number") else problem {
    return problem.len()
  }
  return n
}

fn share(part: Int, whole: Positive) -> Int {
  assert part >= 0, "part is a count"
  return part * 100 / whole
}

fn mean(xs: List<Int>, count: Positive) -> Float {
  let total = xs.fold(start: 0, step: fn(sum, x) { sum + x })
  return total.to_float() / count.to_float()
}

fn later() -> Int { todo }
```

`guard let Ok(v) = e else err { … }` does the same for a `Result`, and names its error. `assert
cond, "why"` stops the program (a trap) when `cond` is false; `todo` stands for code not yet
written and traps when reached.

```agl file=src/flow.agl
module app

fn sum_below(limit: Int) -> Int {
  var total = 0
  for i in 0..<limit {
    total = total + i
  }
  return total
}

fn first_even(xs: List<Int>) -> Option<Int> {
  for x in xs {
    if x % 2 == 0 {
      return Some(x)
    }
  }
  return None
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

fn countdown(from: Int) -> List<Int> {
  var out: List<Int> = []
  var n = from
  for {
    if n < 0 {
      break
    }
    out.push(item: n)
    n = n - 1
  }
  return out
}
```

`for x in xs` walks a `List`, `Set`, `Seq` or `Map` (as `(key, value)`); `for i in a..<b` counts
with `b` excluded, `a..=b` included. A range between two bounds always says which, in a `for`, a
pattern or a refinement: a bare `a..b` is `syntax-range-end-ambiguous`, and `..` alone is left for a
refinement with no upper bound, `Int in 0..`. The bounds share one integer type, any of them (a
refinement counts as its base, a literal takes the other bound's type; `UInt8` against `Int32` is
`type-range-bounds-mismatch`), and the loop name has it. `while c { }`, the endless `for { }` with `break`, and
`while let Some(x) = e { }` are the other loops; `continue` skips to the next pass. `while let`
runs while `e`, an `Option`, is `Some` (no other pattern), which is how input is read:

```agl file=src/input.agl
module app

fn count_chars(io: Io) -> Result<Int, Cancelled> {
  var count = 0
  while let Some(line) = io.console.read_line()? {
    count = count + line.len()
  }
  return Ok(count)
}
```

Methods live in `impl` blocks, with `self` as the first parameter. An interface lists methods;
`impl Interface for Type` provides them. Interpolation needs `Show`, which your types get only
from an `impl`.

```agl file=src/methods.agl
module app

impl Point {
  fn plus(self, other: Point) -> Point {
    Point(x: self.x + other.x, y: self.y + other.y)
  }

  fn shift(mut self, dx: Int) {
    self.x = self.x + dx
  }
}

impl Show for Point {
  fn show(self) -> String { f"({self.x}, {self.y})" }
}

interface Named {
  fn name(self) -> String
}

impl Named for Shape {
  fn name(self) -> String {
    match self {
      Circle(_) => "circle",
      Rect(width: _, ..) => "rect",
      Dot => "dot",
    }
  }
}

// Generic, with a bound.
fn describe_all<T: Named>(items: List<T>) -> List<String> {
  items.map(f: fn(item) { item.name() })
}

fn moved(p: Point) -> String {
  var q = p.plus(other: origin)
  q.shift(dx: 2)
  return f"{p} -> {q}"
}
```

A module is a directory under `src/`. `pub` makes an item visible outside it. `import` names a
module, and its items are then written `qualifier.item`, the qualifier being the path's last part:

```agl file=src/geometry/grid.agl
module app.geometry

pub fn cells(width: Int, height: Int) -> Int {
  width * height
}
```

```agl file=src/board.agl
module app

import app.geometry

fn board_size() -> Int {
  geometry.cells(width: 8, height: 8)
}
```

Library modules work the same way: `import std.string`, then `string.join(...)`.

## Rules that differ from Go, Rust and TypeScript

**A body with statements ends in `return`.** Only a body that is a single expression returns its
value; a final bare expression after statements is `call-return-missing`. The exception is a
function whose result is `()`: it needs no `return`, and a bare `return` as its last statement is
`format-file-not-canonical` (`agl fmt` removes it).

```agl
module app

fn double(n: Int) -> Int {
  n * 2
}

fn clamp_low(n: Int) -> Int {
  let floor = 0
  return n.max(other: floor)
}

fn check_counts(xs: List<Int>) {
  for x in xs {
    assert x >= 0, "a count"
  }
}
```

**Every argument is labelled with its parameter's name, at every call.** Two
parameters may share a type, since the labels tell them apart, and a `Bool` parameter is
labelled like every other. At a call, a label left out is
`call-label-missing` and a label that names no parameter is `call-label-unknown`; `agl fix`
repairs both. Arguments keep the declared order, and a method's receiver is not an argument:
`xs.push(item: x)`, `s.slice(from: 2, to: 5)`. For example:

```agl file=src/moves.agl
module app

type Point = { x: Int, y: Int }

fn move(p: Point, dx: Int, dy: Int) -> Point {
  Point(x: p.x + dx, y: p.y + dy)
}

fn scale(p: Point, factor: Int) -> Point {
  Point(x: p.x * factor, y: p.y * factor)
}

fn render(p: Point, verbose: Bool) -> String {
  if verbose {
    f"Point(x: {p.x}, y: {p.y})"
  } else {
    f"{p.x},{p.y}"
  }
}

fn demo() -> String {
  let p = move(p: Point(x: 1, y: 1), dx: 2, dy: 0)
  let q = scale(p: p, factor: 3)
  return render(p: q, verbose: false)
}
```

**`mut` is written at the parameter and at the call.** The callee may change the caller's
variable, which must be a `var` or a `mut` parameter, or a field of one. Leaving out the call's `mut` is `call-mode-marker-mismatch`. A
method's `mut self` takes no marker at the call.

```agl file=src/tax.agl
module app

fn add_tax(total: mut Int, percent: Int) {
  total = total + total * percent / 100
}

fn priced(base: Int) -> Int {
  var price = base
  add_tax(total: mut price, percent: 8)
  return price
}
```

**Values copy.** Plain data (numbers, strings, records, sums, tuples, collections, functions)
behaves as its own copy: assigning or passing never shares a mutable thing, and there are no
references or pointers. Handles such as channel `Sender`s copy the name of one object. A resource
(an open file, say) is linear: it cannot be copied and must be finished, passing it to a
function lends it, and passing it with `take` gives it away.

```agl file=src/main_test.agl
module app

fn test_a_copy_is_its_own_value(t: Test) {
  let first = [1, 2]
  var second = first
  second.push(item: 3)
  t.equal(got: first, want: [1, 2])
  t.equal(got: second, want: [1, 2, 3])
}
```

**Effects need a capability parameter.** `Io` and its parts (`io.console`, `io.log`, `io.fs`,
`io.net`, `io.clock`, …) are passed as parameters, never stored in a field
(`capability-storage-forbidden`) or captured by a closure
(`closure-capability-capture-forbidden`). A function with no capability or resource parameter
is pure: same arguments, same result. Functions given to `map`, `filter` and `fold` must be pure.

```agl file=src/hello.agl
module app

fn greeting(name: String) -> String { f"hello, {name}" }

fn greet(console: Console, name: String) -> Result<(), Cancelled> {
  console.print(line: greeting(name: name))
}
```

**Errors are values.** A function that can fail returns `Result<T, E>`; `?` passes an `Err` up,
and the function's `E` must include it. `E` may be a union of types, matched with `is`. Absence
is `Option<T>` (`Some(x)` or `None`). There is no `try`, no `throw`, no `null`, no `unwrap`.

```agl file=src/parse.agl
module app

type ParseError =
  | Blank
  | NotANumber(text: String)

type TooLarge = { limit: Int }

fn quantity(text: String) -> Result<Int, ParseError> {
  if text.is_empty() {
    return Err(Blank)
  }
  return Int.parse(text: text).ok_or(error: NotANumber(text))
}

fn capped(text: String) -> Result<Int, ParseError | TooLarge> {
  let n = quantity(text: text)?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}

fn explain_failure(text: String) -> String {
  match capped(text: text) {
    Ok(n) => f"ok {n}",
    Err(Blank) => "blank",
    Err(NotANumber(bad)) => f"not a number: {bad}",
    Err(e is TooLarge) => f"over {e.limit}",
  }
}
```

**Refinements are checked where the checker can prove them.** `type Percent = Int in 0..=100` is
an `Int` the checker keeps in range. A value it cannot prove in range is
`contract-refinement-not-proved`; convert with `Percent.of(value: n)`, which returns an `Option`.
Dividing by an `Int` that may be zero is `contract-divisor-zero`: divide by a `Positive`.
These diagnostics state what was known, what was needed and because of what (a type, a
guard, the assignment that ended it).
`Natural` (0 and up) and `Positive` (1 and up) are built in. A comparison or a `match` arm
narrows a name: after `if n < 0 { return 0 }`, `n` fits a `Natural`. A guard narrows a `var` only
until the next assignment or call that passes it `mut`, so declare a counter at its type:
`var i: Natural = 0`, and `i = i + 1` stays a `Natural`.

```agl file=src/percent.agl
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

fn percent_of(n: Int) -> Option<Percent> {
  Percent.of(value: n)
}

fn per_item(total: Int, count: Positive) -> Int {
  total / count
}

fn floor_zero(k: Int) -> Natural {
  var n = k
  if n < 0 {
    return 0
  }
  return n
}

fn tally(xs: List<Int>) -> Natural {
  var i: Natural = 0
  for _ in xs {
    i = i + 1
  }
  return i
}
```

**Smaller rules.**

- No or-patterns (`1 | 2 =>`): write one arm per value.
- A match arm is an expression; an assignment there needs braces: `_ => { x = 2 },`.
- `let _ = f()` cannot drop a `Result` (`call-discard-forbidden`): use `?` or `match`.
- Prelude names (`Add`, `Sub`, `Equal`, `Less`, `Some`, …) cannot be redefined, as variants
  either (`name-prelude-redefinition-forbidden`).
- A lambda parameter is a name, never `_` alone; an unused one keeps its name. Inside a tuple
  parameter an unused element is `_`: `fn((_, n)) { n }`.
- A variant or record with two or more fields is built with every label, in declaration
  order: `Rect(width: 2, height: 3)`.

### Habits from other languages

| Written | Write instead | Diagnostic |
| --- | --- | --- |
| `try`/`catch`, `throw` | Return a `Result`, pass it on with `?` | `foreign-try-catch` |
| `null`, `nil`, `undefined` | `Option`: `Some(x)`, `None` | `foreign-null-value` |
| `x += 1`, `x++` | `x = x + 1` | `foreign-compound-assignment` |
| `for (i = 0; …)`, `range(n)` | `for i in 0..<n` | `foreign-c-for-loop` |
| `let mut x` | `var x` | `foreign-let-mut` |
| `class`, `this`, `extends` | `type`, `impl` and `self`; no inheritance | `foreign-class-inheritance` |
| `c ? a : b` | `if c { a } else { b }` | `foreign-ternary-operator` |
| `async`, `await` | A plain call that passes `Io` | `foreign-async-await` |
| `.unwrap()`, `.expect("…")` | `match`, `?` or `.or(fallback: v)` | `foreign-unwrap-call` |
| `print(…)`, `println!`, `console.log` | `io.console.print(…)` | `foreign-print-call` |
| `from x import y`, `use x::*` | `import x`, then `x.name` | `foreign-from-import` |
| `;` after a statement | Nothing | `foreign-statement-semicolon` |
| `xs[i]` | `xs.get(index: i)`, an `Option` | `foreign-bracket-index` |
| `switch`, `case` | `match` | `foreign-switch-case` |
| `new Foo(…)` | `Foo(…)` | `foreign-new-operator` |
| `x => …`, `\|x\| …`, `lambda x:` | `fn(x) { … }` | `foreign-arrow-lambda` |
| `func`, `def`, `function` | `fn` | `foreign-function-keyword` |
| `&x`, `*p`, `&mut x` | `mut` at the parameter and the call | `foreign-reference-pointer` |
| `"a" + b` | `f"a{b}"` | `foreign-string-plus` |
| `if let Some(x) = e` | `match`, or `guard let Some(x) = e else { … }` | `foreign-if-let` |
| `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(count: n)` | `foreign-iterator-method` |
| `yield` | Return a `Seq` built with `Seq.unfold` | `foreign-yield-statement` |
| `\(x)`, `format!(…)`, `"%d" % n`, backtick strings | `f"…{x}…"` | `foreign-interpolation-syntax` |
| `"${x}"` | `f"{x}"` | `name-plain-placeholder-forbidden` |
| `#[test]`, `assert_eq!`, `expect(…)`, `test name { }`, `func TestX(t *testing.T)` | `fn test_name(t: Test)` in a `_test.agl` file, with `t.equal(got: g, want: w)` | `foreign-test-form` |
| `loop { }`, `while (true)`, `for (;;)` | `for { }` | `foreign-endless-loop` |
| `/* … */` | `//` on each line | `foreign-block-comment` |

## Standard library at a glance

The prelude needs no import: `Int`, `Float`, `Bool`, `String`, `List`, `Map`, `Set`, `Option`,
`Result`, `Seq`, `Natural`, `Positive`, `Io`, `Test`. Modules such as `std.string` are imported.
Every line below is a passing test; read `t.equal(got: expr, want: v)` as "`expr` is `v`".

```agl
module app

fn tally(words: List<String>) -> Map<String, Int> {
  var counts: Map<String, Int> = Map.from(pairs: [])
  for w in words {
    counts.insert(key: w, value: counts.get(key: w).or(fallback: 0) + 1)
  }
  return counts
}

// `List.get` takes any `Int` and answers `None` outside the list.
fn gaps(xs: List<Int>) -> List<Int> {
  var out: List<Int> = []
  for (i, x) in xs.enumerate() {
    match xs.get(index: i + 1) {
      Some(next) => out.push(item: next - x),
      None => {},
    }
  }
  return out
}

// Tuples have no `Ord`: to sort on two keys, give the type an `Ord` and use `sort`.
type Booking = { day: Int, room: String }

// By day, then by room.
impl Ord for Booking {
  fn cmp(self, other: Booking) -> Ordering {
    match self.day.cmp(other: other.day) {
      Equal => self.room.cmp(other: other.room),
      order => order,
    }
  }
}

fn schedule(bookings: List<Booking>) -> List<Booking> {
  bookings.sort()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(line: f"{args.len()} arguments")?
  return io.console.print(line: "done")
}
```

```agl file=src/main_test.agl
module app

import std.list
import std.string

fn test_strings(t: Test) {
  t.equal(got: "  hi  ".trim(), want: "hi")
  t.equal(got: "a,b,c".split(separator: ","), want: ["a", "b", "c"])
  t.equal(got: string.join(parts: ["a", "b"], separator: "-"), want: "a-b")
  t.equal(got: string.concat(parts: ["a", "b", "c"]), want: "abc")
  t.equal(got: "héllo".len(), want: 5)
  t.equal(got: "hello".find(part: "l"), want: Some(2))
  t.equal(got: "a-b".replace(from: "-", to: "+"), want: "a+b")
  t.equal(got: "Hi".upper(), want: "HI")
  t.equal(got: "Hi".lower(), want: "hi")
  t.check(that: "hello".contains(part: "ell"), reason: "contains")
  t.check(that: "hello".starts_with(prefix: "he"), reason: "prefix")
  t.check(that: "hello".ends_with(suffix: "lo"), reason: "suffix")
  t.equal(got: Int.parse(text: "42"), want: Some(42))
  t.equal(got: Int.parse(text: "4x"), want: None)
  t.equal(got: Int.parse(text: "-4"), want: Some(-4))
  t.equal(got: Int.parse(text: "+4"), want: None)
  t.equal(got: "héllo".slice(from: 1, to: 2), want: "é")
  t.equal(got: "AZ".scalars(), want: [65, 90])
  t.equal(got: "a\nb".lines(), want: ["a", "b"])
  t.equal(got: 7.checked_div(divisor: 0), want: None)
  t.equal(got: Natural.of(value: -1), want: None)
}

fn test_lists(t: Test) {
  let xs = [3, 1, 2]
  t.equal(got: xs.len(), want: 3)
  t.equal(got: xs.get(index: 0), want: Some(3))
  t.equal(got: xs.get(index: 5), want: None)
  t.equal(got: xs.get(index: -1), want: None)
  t.equal(got: xs.first(), want: Some(3))
  t.equal(got: xs.map(f: fn(x) { x * 10 }), want: [30, 10, 20])
  t.equal(got: xs.filter(keep: fn(x) { x > 1 }), want: [3, 2])
  t.equal(got: xs.fold(start: 0, step: fn(sum, x) { sum + x }), want: 6)
  t.equal(got: xs.sort_by(key: fn(x) { x }), want: [1, 2, 3])
  t.equal(got: xs.slice(from: 1, to: 3), want: [1, 2])
  t.check(that: !xs.is_empty(), reason: "not empty")
  t.equal(got: xs.last(), want: Some(2))
  t.equal(got: xs.sort(), want: [1, 2, 3])
  t.equal(got: xs.reverse(), want: [2, 1, 3])
  t.check(that: xs.contains(item: 2), reason: "has 2")
  t.check(that: xs.any(check: fn(x) { x > 2 }), reason: "some x > 2")
  t.check(that: xs.all(check: fn(x) { x > 0 }), reason: "every x > 0")
  t.equal(got: xs.find(check: fn(x) { x < 3 }), want: Some(1))
  t.equal(got: xs.zip(other: ["a", "b", "c"]), want: [(3, "a"), (1, "b"), (2, "c")])
  t.equal(got: list.repeat(item: 0, count: 2), want: [0, 0])
  t.equal(got: gaps(xs: [1, 4, 6]), want: [3, 2])
  var ys = xs
  ys.push(item: 4)
  ys.append(more: [5, 6])
  t.equal(got: ys, want: [3, 1, 2, 4, 5, 6])
  t.equal(got: ys.pop(), want: Some(6))
  t.equal(got: ys.replace(index: 0, item: 9), want: Some(3))
  t.equal(got: ys.remove(index: 1), want: Some(1))
  t.equal(got: ys, want: [9, 2, 4, 5])
}

fn test_maps(t: Test) {
  var m = Map.from(pairs: [("a", 1), ("b", 2)])
  m.insert(key: "c", value: 3)
  t.equal(got: m.get(key: "a"), want: Some(1))
  t.equal(got: m.get(key: "z"), want: None)
  t.check(that: m.has(key: "c"), reason: "has c")
  t.equal(got: m.len(), want: 3)
  t.check(that: !m.is_empty(), reason: "not empty")
  t.equal(got: m.remove(key: "a"), want: Some(1))
  t.equal(got: m.entries(), want: [("b", 2), ("c", 3)])
  t.equal(got: m.keys(), want: ["b", "c"])
  t.equal(got: m.values(), want: [2, 3])
  var s = Set.from(items: [3, 1, 3])
  s.insert(item: 2)
  t.check(that: s.has(item: 1), reason: "has 1")
  t.check(that: !s.is_empty(), reason: "not empty")
  t.equal(got: s.to_list(), want: [1, 2, 3])
  t.equal(got: tally(words: ["x", "y", "x"]).get(key: "x"), want: Some(2))
}

fn test_options_and_results(t: Test) {
  let some: Option<Int> = Some(2)
  let none: Option<Int> = None
  t.equal(got: some.or(fallback: 0), want: 2)
  t.check(that: some.is_some(), reason: "is some")
  t.equal(got: none.or(fallback: 0), want: 0)
  t.check(that: none.is_none(), reason: "is none")
  t.equal(got: some.map(f: fn(x) { x + 1 }), want: Some(3))
  t.equal(got: none.ok_or(error: "missing"), want: Err("missing"))
  let ok: Result<Int, String> = Ok(1)
  t.equal(got: ok.map(f: fn(x) { x * 2 }), want: Ok(2))
  t.check(that: ok.is_ok(), reason: "is ok")
  t.equal(got: ok.and_then(f: fn(x) { Ok(x + 1) }), want: Ok(2))
  let bad: Result<Int, String> = Err("bad")
  t.check(that: bad.is_err(), reason: "is err")
  t.equal(got: bad.map_err(f: fn(e) { e.len() }), want: Err(3))
}

fn test_sequences(t: Test) {
  t.equal(got: Seq.range(from: 0, to: 4).to_list(), want: [0, 1, 2, 3])
  let evens = [1, 2, 3, 4].seq()
    .filter(keep: fn(x) { x % 2 == 0 })
  t.equal(got: evens.to_list(), want: [2, 4])
  t.equal(got: Seq.repeat(item: "a").limit(count: 2).to_list(), want: ["a", "a"])
  let doubling = Seq.unfold(start: 1, step: fn(n) { Some((n, n * 2)) })
  t.equal(got: doubling.limit(count: 4).to_list(), want: [1, 2, 4, 8])
  t.equal(got: ["a", "b"].enumerate(), want: [(0, "a"), (1, "b")])
  let numbers = ["1", "x", "3"].seq()
    .filter_map(f: fn(s) { Int.parse(text: s) })
  t.equal(got: numbers.to_list(), want: [1, 3])
}

fn test_two_keys(t: Test) {
  let late = Booking(day: 2, room: "A")
  let early = Booking(day: 1, room: "C")
  let got = schedule(bookings: [late, early, Booking(day: 1, room: "B")])
  t.equal(got: got.map(f: fn(b) { f"{b.day}{b.room}" }), want: ["1B", "1C", "2A"])
}
```

`io.console.print(line: text)` writes a line and returns `Result<(), Cancelled>`.
`io.console.read_line()` reads a line of standard input and returns
`Result<Option<String>, Cancelled>`, `None` at the end; loop over it with `while let`.

A `Seq` is lazy and may be endless: `map`, `filter`, `limit` and `skip` build a new one, and `to_list`, `fold`,
`first` and a `for` loop run it.

`Map` and `Set` keep their keys in order: `keys`, `values`, `entries`, `to_list` and a `for`
loop all go in key order. `Int.parse` takes digits with an optional leading `-` and nothing
else. `sort` and `sort_by` are stable: equal items or keys keep their order. Tuples have no `Ord`,
so to sort on several keys implement `Ord` for the item type and call `sort`, as `schedule`
does, or chain `sort_by` calls, minor key first. The variable of `for i in a..<b` runs from `a`
to the last value it takes, and the checker knows it: in `for i in 0..<xs.len()`, `i` is a
`Natural` with no conversion. A start that may be negative proves nothing. A counter kept by
hand is `var i: Natural = 0`: a guard narrows a `var` only until the next assignment or `mut`
call.

An index or a position is a plain `Int` wherever the function already answers a value out of
range: `get`, `replace` and `remove` on `List`, and `get` on `Bytes`, return `None` for a negative
or past-the-end index, and `slice` on `String`, `Bytes` and `List` clamps both bounds. A count, a
size or an exponent stays `Natural` or `Positive`, since a negative one has no answer: `limit`,
`skip`, `repeat`, `pow`. Results that cannot be negative, such as `len`, `count`, `find` and
`enumerate`'s index, are `Natural`.

## Effects: files, time, tasks and channels

`Io` reaches the world through its fields: `io.console` (`Console`), `io.fs` (`Fs`),
`io.clock` (`Clock`), `io.log` (`Log`). Pass a function the narrowest one it needs. Their calls, and
channel `send` and `recv`, return `Result<_, … | Cancelled>`; `io.group`, `join` and
`task.each` return their function's result as it is, and `io.within` returns `Timed<T>`. In tests all of them run on the simulated
`t.io`; under `agl run`, `Fs` and `read_line` are not built yet.

```agl
module app

import std.fs
import std.task
import std.time

fn ask_name(console: Console) -> Result<String, Cancelled> {
  console.print(line: "name?")?
  return Ok(console.read_line()?.or(fallback: "nobody"))
}

// `fs.Error` is `NotFound(path:)`, `Denied(path:)`, `Exists(path:)` or `Failed(reason:)`.
fn describe(files: Fs, path: String) -> Result<String, fs.Error | Cancelled> {
  match files.stat(path: path) {
    Ok(entry) => Ok(f"{entry.name}: {entry.size} bytes"),
    Err(fs.NotFound(_)) => Ok(f"{path}: none"),
    Err(e) => Err(e),
  }
}

// `list` gives `fs.Entry` records: `name`, `size`, `is_dir`, `modified`.
fn subdirs(files: Fs, dir: String) -> Result<List<String>, fs.Error | Cancelled> {
  files.make_dir(path: f"{dir}/new")?
  files.write_string(path: f"{dir}/new/a.txt", content: "x")?
  assert files.read_string(path: f"{dir}/new/a.txt")? == "x", "written"
  var out: List<String> = []
  for entry in files.list(path: dir)? {
    if entry.is_dir {
      out.push(item: entry.name)
    }
  }
  return Ok(out)
}

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(span: time.ms(count: n).times(count: 3))?
  return Ok(n)
}

// A group runs tasks at once and returns only when all have finished.
// `g.spawn` gives each task its own `Io`; `join` waits for its result.
fn both(io: Io) -> Result<Int, Cancelled> {
  let start = io.clock.now()
  let sum = io.group(body: fn(g) -> Result<Int, Cancelled> {
    let a = g.spawn(body: fn(t) { pause(io: t, n: 30) })
    let b = g.spawn(body: fn(t) { pause(io: t, n: 40) })
    return Ok(a.join()? + b.join()?)
  })?
  let spent = io.clock.now().since(earlier: start)
  return Ok(sum + spent.to_ms())
}

// One task per item, at most `limit` at once; results in input order.
fn greet_all(io: Io, names: List<String>) -> List<Result<Int, Cancelled>> {
  task.each(io: io, items: names, body: fn(t, name) { pause(io: t, n: name.len()) }, limit: 2)
}

fn give_up_early(io: Io) -> String {
  match io.within(limit: time.seconds(count: 1), body: fn(inner) {
    inner.clock.sleep(span: time.seconds(count: 5))
  }) {
    Finished(_) => "finished",
    TimedOut => "timed out",
  }
}

fn count_letters(io: Io, inbox: Receiver<String>) -> Result<Int, Cancelled> {
  var n = 0
  while let Some(word) = inbox.recv(io: io)? {
    n = n + word.len()
  }
  return Ok(n)
}

// The body sends while a spawned task receives.
fn letters(io: Io, words: List<String>) -> Result<Int, task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io: io, capacity: 2)
  return io.group(body: fn(g) -> Result<Int, task.Closed | Cancelled> {
    let counter = g.spawn(body: fn(t) { count_letters(io: t, inbox: rx) })
    for word in words {
      tx.send(io: g.io, message: word)?
    }
    tx.close(io: g.io)
    return Ok(counter.join()?)
  })
}
```

```agl file=src/main_test.agl
module app

import std.fs
import std.task
import std.testing
import std.time

fn test_effects(t: Test) -> Result<(), fs.Error | task.Closed | Cancelled> {
  testing.stdin(io: t.io, lines: ["Ada"])
  t.equal(got: ask_name(console: t.io.console)?, want: "Ada")
  t.equal(got: testing.printed(io: t.io), want: ["name?"])
  testing.file(io: t.io, path: "docs/a.txt", content: "hello")
  t.equal(got: describe(files: t.io.fs, path: "docs/a.txt")?, want: "a.txt: 5 bytes")
  t.equal(got: describe(files: t.io.fs, path: "docs/b.txt")?, want: "docs/b.txt: none")
  t.equal(got: subdirs(files: t.io.fs, dir: "docs")?, want: ["new"])
  t.equal(got: both(io: t.io)?, want: 190)
  t.equal(got: greet_all(io: t.io, names: ["Al", "Bea"]), want: [Ok(2), Ok(3)])
  t.equal(got: give_up_early(io: t.io), want: "timed out")
  t.equal(got: letters(io: t.io, words: ["ab", "cde"])?, want: 5)
  t.io.log.info(message: "checked")
  t.equal(got: testing.log_lines(io: t.io).len(), want: 1)
  testing.advance(io: t.io, span: time.seconds(count: 5))
  t.check(that: t.io.elapsed() >= time.seconds(count: 5), reason: "clock moved")
  t.check(
    that: time.seconds(count: 1) > time.ms(count: 999) + time.ns(count: 5),
    reason: "durations compare",
  )
  t.equal(got: time.ms(count: 5) - time.ms(count: 2), want: time.ms(count: 3))
  return Ok(())
}
```

- A task, like a capability, is second-class: it cannot go in a list, a field or a `var`
  (`capability-storage-forbidden`). For a number of tasks known only at run time, use
  `task.each`. A spawned task must be bound: `g.spawn(…)` as a statement is
  `call-value-unused` and `let _ = g.spawn(…)` is `call-discard-forbidden`. When the group
  body returns, tasks not yet joined are cancelled, and the group waits for them. A closure gets an `Io` only as its parameter, as `g.spawn(body: fn(t) { … })` does.
- `task.channel<T>(io: io, capacity: n)` gives a bounded `(Sender<T>, Receiver<T>)`; both are
  handles that copy freely. `send` waits while the channel is full and `recv` while it is empty;
  each takes the `Io` of the scope it runs in. `recv` gives `None` once the channel is closed
  and drained, which ends a `while let` loop.
- A channel closes when `close` is called or its last `Sender` is gone. A `Sender` still bound
  anywhere, such as `tx` above, keeps it open, so close it when sending is done. A test in
  which no task can run and no timer is pending fails with a deadlock report naming what each
  task waits for.
- `io.within(limit: span, body: fn(inner) { … })` gives `Finished(value)`, or `TimedOut` after cancelling
  the body at the deadline. `io.elapsed()` is the time since the program or test began.
- `std.time`: `ns`, `us`, `ms`, `seconds`, `minutes`, `hours` make a `Duration`, which has
  `+`, `-`, comparison, `times(count: n)` and `to_ms()`. `clock.now()` is an `Instant`;
  `later.since(earlier: earlier)` is a `Duration`.

## Tests

Tests live in `src/…/<name>_test.agl` files of the module they test and run against a simulated
world, so they are repeatable.

```agl
module app

fn clamp(n: Int, low: Int, high: Int) -> Int {
  if n < low {
    low
  } else if n > high {
    high
  } else {
    n
  }
}
```

```agl file=src/main_test.agl
module app

fn test_clamp_keeps_values_in_range(t: Test) {
  t.equal(got: clamp(n: 5, low: 0, high: 10), want: 5)
  t.equal(got: clamp(n: -3, low: 0, high: 10), want: 0)
}

fn test_clamp_is_always_in_bounds(t: Test) {
  t.forall<Int>(body: fn(each, n) {
    let c = clamp(n: n, low: 0, high: 10)
    each.check(that: c >= 0 && c <= 10, reason: "out of bounds")
  })
}

fn test_pairs_of_values(t: Test) {
  t.forall<(Int, Int)>(body: fn(each, (a, b)) {
    let low = a.min(other: b)
    each.check(that: clamp(n: a, low: low, high: a.max(other: b)) == a, reason: "a is in range")
  })
}

// A test may return a `Result` to use `?`; an `Err` fails it.
fn test_parsed_input(t: Test) -> Result<(), String> {
  let n = Int.parse(text: "12").ok_or(error: "not a number")?
  t.equal(got: clamp(n: n, low: 0, high: 10), want: 10)
  t.not_equal(got: n, unwanted: 0)
  return Ok(())
}

// `t.io` is a simulated `Io` to hand to code under test.
fn test_printing(t: Test) -> Result<(), Cancelled> {
  t.io.console.print(line: "from a test")
}
```

- `t.equal(got: g, want: w)` compares any two values of a data type and prints both on failure.
  `t.check(that: cond, reason: "…")` is for what `equal` cannot say.
- `t.forall<T>(body: fn(each, value) { … })` runs the body with 100 generated values of `T`; use a tuple
  type for several. A failure is shrunk and prints its seed; `agl test --seed n` replays it and
  `agl test --explore n` tries `n` more seeds.
- `std.testing` (test files only) sets up and reads the simulated world:
  `testing.stdin(io: t.io, lines: lines)`, `testing.file(io: t.io, path: path, content: text)`,
  `testing.advance(io: t.io, span: span)` to move the virtual clock, and `testing.printed(io: t.io)` and
  `testing.log_lines(io: t.io)`, the lines printed and logged so far. The clock is virtual, so a
  `sleep` costs no real time.
- `agl test word` runs only the tests whose name contains `word`.
- A failure prints `FAIL  app.test_name`, the file, line and column of the check, and the
  `got:` and `want:` values; the run exits 1.

`Test` may be named only in a `_test.agl` file (`test-type-forbidden`), and no other file may use
an item a test file declares. `agl test` checks the package first: a package with diagnostics
runs no tests.

## Commands

| Command | Does |
| --- | --- |
| `agl check [path]` | Parses and checks the package; prints nothing when clean |
| `agl fix` | Applies every `safe` fix; `agl fix --review` also applies `review` fixes |
| `agl fmt [paths]` | Rewrites files into the canonical layout; changes no code (`agl fix` does) |
| `agl test [filter]` | Checks the package, then runs its tests; flags `--seed n`, `--explore n` |
| `agl run [-- args]` | Checks the package, then runs `main` with the real `Io`; `args` reach `main` |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic |
| `agl guide` | Prints this guide |
| `agl query <kind> ...` | Answers from the checked code, not its text; see below |

Unsure what a function is called? Ask `agl query` instead of guessing a name from another
language: `members <type>` lists fields, methods and interfaces; `find "String, String -> Int"`
lists functions by signature shape (order and labels ignored, `T` stands for any type, `...`
for any result, `--in <module>` narrows) and the closest ones when none fits; `def <name>`,
`refs <name>`, `callers <fn>` and `impls <name>` locate declarations and uses.

Exit status: 0 clean, 1 when diagnostics or test failures were reported, 2 for a usage or
internal error. `agl run` exits 0 when `main` returns `Ok`, 1 when it returns `Err` (printed on
stderr) or the package fails to check, 101 on a trap, and 2 for a usage or internal error. Under
`agl run`, `Fs`, `Net`, `Proc`, `Rand` and `io.console.read_line` are not built yet and stop
with exit 2. `agl test` is what judges a program: write a test for what `main` should do and
use `agl run` only to try it.

`--json`, before or after the command, prints one JSON object per line instead:

```sh
agl --json check
agl --json test
```

A diagnostic object has `code` (the name), `severity` (`error` or `note`), `message`, `span`
(`file`, and `start` and `end` as `line` and `col`, both counted from 1), `related` spans,
`fixes` (each with `title`, `applicability` `safe` or `review`, and `edits`) and `docs`. There
are no warnings and no way to silence a diagnostic. `agl --json test` prints one object per test,
then a summary object.

## Reading a diagnostic

```agl reject=call-return-missing
module app

fn total(xs: List<Int>) -> Int {
  let sum = xs.fold(start: 0, step: fn(acc, x) { acc + x })
  sum
}
```

`agl check` prints:

```text output
src/main.agl:5:3-5:6: error[call-return-missing] this `Int` is never used: a body with statements returns its result with `return`
  fix (safe): return it
    5:3-5:3 -> "return "
  docs: agl explain call-return-missing
```

- `src/main.agl:5:3-5:6` is the file and the span, line:column to line:column.
- `error[call-return-missing]` is the severity and the name; the message after it is for
  reading, the name is what to act on.
- `fix (safe)` is a fix `agl fix` applies, as an edit: at `5:3`, insert `return `. A `review`
  fix changes behaviour or guesses intent; `agl fix --review` applies those too. Some
  diagnostics have no fix.
- `docs:` names the command that explains the rule: `agl explain call-return-missing`.

Each diagnostic is one mistake. Fix it, by hand or with `agl fix`, and run `agl check` again.
