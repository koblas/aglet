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
<name>` prints the rule behind a name. Only `agl check` reports layout and the other `format-…`
names: `format-conversion-redundant`, `format-literal-conversion-redundant`,
`format-loop-condition-redundant` (`while true`), `format-return-redundant` (a body that is only
`return e`), `format-negated-test-redundant` (`!x.is_some()`) and `format-element-copy-redundant`
(get, change, put back). Those six change the code, so `agl fix` rewrites them, never `agl fmt`.
`agl test` and `agl run` read a file in any layout and stop on every other diagnostic, so run
`agl fix` before you commit, not while you write.

<!--
```agl reject=format-conversion-redundant
module app

fn same(n: Int) -> Int {
  Int(n)
}
```

```agl reject=format-literal-conversion-redundant
module app

fn three() -> Int32 {
  let x = Int32(3)
  return x
}
```

```agl reject=format-loop-condition-redundant
module app

fn spin() {
  while true {
    break
  }
}
```

```agl reject=format-return-redundant
module app

fn double(n: Int) -> Int {
  return n * 2
}
```

```agl reject=format-negated-test-redundant
module app

fn absent(x: Option<Int>) -> Bool {
  !x.is_some()
}
```

```agl reject=format-element-copy-redundant
module app

fn add(m: mut Map<String, List<Int>>, k: String, x: Int) {
  var g = m.get(k).or([])
  g.push(x)
  m.insert(k, g)
}
```
-->

## A whole program and its test

`agl.toml`:

```toml
[package]
name = "app"
version = "0.1.0"
edition = "2027"
```

`src/main.agl`. Every file starts with `module`, then the package name; a file under
`src/<dir>/` says `module app.<dir>`.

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

`src/main_test.agl`, beside it. A test file belongs to the same module and sees its private
items. A test is a function named `test_…` that takes one `Test`; there is no `test` keyword.

```agl file=src/main_test.agl
module app

fn test_words_skip_extra_spaces(t: Test) {
  t.equal(words(" a  b "), want: ["a", "b"])
}

fn test_summary_counts_and_joins(t: Test) {
  t.equal(summary("x y"), want: "2 words: x,y")
}
```

- `main` is always `pub fn main(io: Io, args: List<String>) -> Result<(), E>`, where `E` has
  `Show`. `Cancelled` is the error of every operation that can block, printing included.
- Types in a `pub fn` signature, `main`'s `E` too, must be `pub`.
- `io` is the only way to reach the world. `io.console.print(text)` writes a line and returns a
  `Result`, so it is followed by `?` or returned.
- `?` on a `Result` gives the `Ok` value or returns the `Err` from the function.

<!--
```agl reject=name-private-type-exposed
module app

type Problem = | Empty

pub fn run() -> Result<Int, Problem> {
  Ok(1)
}
```
-->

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

// A constructor with two or more fields is labelled at every call, a variant
// as much as a record.
let unit_square: Shape = Rect(width: 1, height: 1)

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

// Literal patterns: `Int`, `Char`, `String`, `Bool`.
fn opposite(side: String) -> String {
  match side {
    "left" => "right",
    "right" => "left",
    _ => side,
  }
}
```

- `let` binds once; `var` can be assigned, and so can its fields: `p.x = 3`. Assigning to a
  `let` is `name-binding-immutable`. A binding may shadow an enclosing scope's name, but not
  one bound earlier in its block, and no pattern or parameter list binds a name twice
  (`name-shadowing-forbidden`). An unused local is `name-binding-unused`; name it `_` alone
  (`_total` is still unused). A change that nothing reads is `name-change-unused`: `var r = row`
  copies.
- A type annotation is needed only where nothing else gives the type: `var xs: List<Int> = []`.
- `if`, `match` and blocks are expressions. An `if` used as a value needs `else`. A `match` must
  cover every case, with no guards; `_` matches anything. Literals (`"left"`, `3`, `true`)
  and ranges of integers or characters (`1..=9`, `'a'..='z'`) are patterns.
- Integers are `Int` (64-bit) unless written otherwise; overflow traps. `Float` is separate and
  nothing converts implicitly: `n.to_float()`. Strings are `"…"`; `f"{expr}"` interpolates,
  and `\{` is a literal brace there. A placeholder holds no string or character literal and
  no brace (`lex-placeholder-invalid`): bind the value to a name first. In a plain string braces are
  ordinary (`"[0-9]{3}"`), except that `{x}` where `x` is a binding in scope is
  `name-plain-placeholder-forbidden`: add `f`, or write `\{`.
- `'a'` is a `Char`: one character, not a number. `for c in s.chars()` walks a `String`. `Int(c)`
  is its code point and `Char.of(n)` an `Option<Char>`; `s.scalars()` gives code points, for
  arithmetic.
- A one-field constructor takes its value without a label: `OrderId(7)`. A variant is named
  alone, never through its type: `Shape.Circle(2)` is `name-member-unknown`.
- With two or more fields, every call has every label, in declaration order:
  `Rect(width: 2, height: 3)`, never `Rect(2, 3)` (`call-arguments-mismatch`; `agl fix` adds the
  labels). In a pattern a bare name is the field's own name, as in `Rect(width, height)`; to bind
  other names, write `Rect(width: w, height: h)`.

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
    low = low.min(x)
    high = high.max(x)
  }
  return Some((low, high))
}

fn spread(xs: List<Int>) -> Int {
  match min_max(xs) {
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
  twice(fn(n) { n + 2 }, 1)
}

fn length_or_problem(text: String) -> Int {
  guard let Ok(n) = Int.parse(text).ok_or("not a number") else problem {
    return problem.len()
  }
  return n
}

fn share(part: Int; whole: Positive) -> Int {
  assert part >= 0, "part is a count"
  return part * 100 / whole
}

fn mean(xs: List<Int>; count: Positive) -> Float {
  let total = xs.fold(0, fn(sum, x) { sum + x })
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

// Visits the jobs it adds: `for` would not.
fn worklist(first: Int) -> List<Int> {
  var jobs = [first]
  var i = 0
  while let Some(n) = jobs.get(i) {
    if n > 0 {
      jobs.push(n - 1)
    }
    i = i + 1
  }
  return jobs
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
```

`for x in xs` walks a `List`, `Set`, `Seq` or `Map` (as `(key, value)`) as it was when the loop
began; use `while` to see changes. `x` is a copy: change every item in place with
`xs.update_all(fn(mut x) { … })`, on a `Map` `fn(k, mut v)`, and one with
`xs.update(i, fn(mut x) { … })`. `for i in a..<b` counts with `b` excluded, `a..=b` included. A bare
`a..b` is `syntax-range-end-ambiguous`; `..` alone is for a refinement with no upper bound (`0..`).
The bounds share one integer type (a refinement counts as its base, a literal takes the other
bound's; `UInt8` against `Int32` is `type-range-bounds-mismatch`), and the loop name has it.
`while c { }`, the endless `for { }` with `break`, and `while let Some(x) = e { }` loop too;
`continue` skips to the next pass. `while let` runs while `e` is `Some` (no other pattern). It reads
input:

```agl file=src/input.agl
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

A method is a top-level function that names its type, with `self` as the first parameter. An
interface lists methods; the line `impl Interface for Type`, with no block, says that the type's
own methods meet it. Interpolation needs `Show`, which your types get only from an `impl`.

- A type has one method per name: no overloads. One method serves every interface that lists it.
- When the interface and the type are both `pub`, the method is `pub` too.
- A module cannot add a method to a built-in type or another module's type. Wrap it in a newtype,
  `type Score = new Int`, which starts with no methods of its base: reach those by `.value`.
- A generic type lists its parameters: `fn Pair<T: Show>.show(self)`, `impl<T: Show> Show for Pair<T>`.

```agl file=src/methods.agl
module app

fn Point.plus(self, other: Point) -> Point {
  Point(x: self.x + other.x, y: self.y + other.y)
}

fn Point.shift(mut self, dx: Int) {
  self.x = self.x + dx
}

fn Point.show(self) -> String { f"({self.x}, {self.y})" }

impl Show for Point

interface Named {
  fn name(self) -> String
}

fn Shape.name(self) -> String {
  match self {
    Circle(_) => "circle",
    Rect(width: _, ..) => "rect",
    Dot => "dot",
  }
}

impl Named for Shape

// Generic, with a bound.
fn describe_all<T: Named>(items: List<T>) -> List<String> {
  items.map(fn(item) { item.name() })
}

fn moved(p: Point) -> String {
  var q = p.plus(origin)
  q.shift(2)
  return f"{p} -> {q}"
}
```

A module is a directory under `src/`. `pub` makes an item visible outside it. `import` names a
module, and its items are then written `qualifier.item`, the qualifier being the path's last part:

```agl file=src/geometry/grid.agl
module app.geometry

pub fn cells(width: Int; height: Int) -> Int {
  width * height
}
```

```agl file=src/board.agl
module app

import app.geometry

fn board_size() -> Int {
  geometry.cells(8, height: 8)
}
```

Library modules work the same way: `import std.string`, then `string.join(...)`.

<!--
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

```agl
module app

fn digits() -> String { "[0-9]{3} {x}" }
```

```agl reject=name-plain-placeholder-forbidden
module app

fn greet(name: String) -> String { "hi {name}" }
```

```agl reject=lex-placeholder-invalid unformatted
module app

fn f(xs: List<String>) -> String { f"{xs.len()} {"x"}" }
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
-->

## Rules that differ from Go, Rust and TypeScript

**A body with statements ends in `return`.** Only a body that is a single expression returns its
value; a final bare expression after statements is `call-return-missing`. The exception is a
function whose result is `()`: it needs no `return`, and a bare `return` as its last statement is
`format-file-not-canonical` (`agl fmt` removes it).

<!--
```agl reject=format-file-not-canonical unformatted
module app

fn note(xs: List<Int>) {
  let n = xs.len()
  assert n >= 0, "a length"
  return
}
```
-->

```agl
module app

fn double(n: Int) -> Int {
  n * 2
}

fn clamp_low(n: Int) -> Int {
  let floor = 0
  return n.max(floor)
}

fn check_counts(xs: List<Int>) {
  for x in xs {
    assert x >= 0, "a count"
  }
}
```

**Parameters before `;` are positional; after `;` they are labelled at every call.** Two positional
parameters of one type are `call-positional-type-duplicate`, and a `Bool` parameter must be
labelled (`call-bool-label-missing`). So `fn move(p: Point, dx: Int, dy: Int)` becomes:

```agl file=src/moves.agl
module app

type Point = { x: Int, y: Int }

fn move(p: Point; dx: Int, dy: Int) -> Point {
  Point(x: p.x + dx, y: p.y + dy)
}

fn render(p: Point; verbose: Bool) -> String {
  if verbose {
    f"Point(x: {p.x}, y: {p.y})"
  } else {
    f"{p.x},{p.y}"
  }
}

fn demo() -> String {
  let p = move(Point(x: 1, y: 1), dx: 2, dy: 0)
  return render(p, verbose: false)
}
```

**`mut` is written at the parameter and at the call.** The callee may change the caller's
variable, which must be a `var` or a `mut` parameter, or a field of one. Leaving out the call's `mut` is `call-mode-marker-mismatch`. A
method's `mut self` takes no marker at the call.

```agl file=src/tax.agl
module app

fn add_tax(total: mut Int; percent: Int) {
  total = total + total * percent / 100
}

fn priced(base: Int) -> Int {
  var price = base
  add_tax(mut price, percent: 8)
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
  second.push(3)
  t.equal(first, want: [1, 2])
  t.equal(second, want: [1, 2, 3])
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
  console.print(greeting(name))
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
  return Int.parse(text).ok_or(NotANumber(text))
}

fn capped(text: String) -> Result<Int, ParseError | TooLarge> {
  let n = quantity(text)?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}

fn explain_failure(text: String) -> String {
  match capped(text) {
    Ok(n) => f"ok {n}",
    Err(Blank) => "blank",
    Err(NotANumber(bad)) => f"not a number: {bad}",
    Err(e is TooLarge) => f"over {e.limit}",
  }
}
```

**Refinements are checked where the checker can prove them.** `type Percent = Int in 0..=100` is
an `Int` the checker keeps in range. A value it cannot prove in range is
`contract-refinement-not-proved`; convert with `Percent.of(n)`, which returns an `Option`.
Dividing by an `Int` that may be zero is `contract-divisor-zero`: divide by a `Positive`, or
guard the division with `if d != 0` (or return early on `d == 0`).
These diagnostics state what was known, what was needed and because of what (a type, a
guard, the assignment that ended it).
`Natural` (0 and up) and `Positive` (1 and up) are built in. A comparison or a `match` arm
narrows a name: after `if n < 0 { return 0 }`, `n` fits a `Natural`, and in
`while y != 0 { x % y }` the body knows `y` is not 0. `assert n >= 0, "set by the
caller"` narrows the rest of its block the same way and traps when it is false: use it for a
fact the checker cannot work out, not for input that may be wrong. A guard narrows a `var` only
until the next assignment or call that passes it `mut`, so declare a counter at its type:
`var i: Natural = 0`, and `i = i + 1` stays a `Natural`.

```agl file=src/percent.agl
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

fn percent_of(n: Int) -> Option<Percent> {
  Percent.of(n)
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

<!--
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
-->

**Smaller rules.**

- No or-patterns (`1 | 2 =>`): write one arm per value.
- A match arm is an expression; an assignment there needs braces: `_ => { x = 2 },`.
- `let _ = f()` cannot drop a `Result` (`call-discard-forbidden`): use `?` or `match`.
- Prelude names (`Add`, `Sub`, `Equal`, `Less`, `Some`, …) cannot be redefined, as variants
  either (`name-prelude-redefinition-forbidden`).
- A lambda parameter is a name, never `_` alone; an unused one keeps its name. Inside a tuple
  parameter an unused element is `_`: `fn((_, n)) { n }`.

<!--
```agl reject=syntax-token-unexpected unformatted
module app

fn small(n: Int) -> Bool {
  match n {
    1 | 2 => true,
    _ => false,
  }
}
```
-->

<!--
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
-->

<!--
```agl reject=call-discard-forbidden
module app

fn parse(text: String) -> Result<Int, String> {
  Int.parse(text).ok_or(text)
}

fn ignore() {
  let _ = parse("1")
}
```
-->

<!--
```agl reject=name-prelude-redefinition-forbidden
module app

type Op = | Add | Times

fn rank(op: Op) -> Int {
  match op {
    Add => 1,
    Times => 2,
  }
}
```
-->

<!--
```agl reject=syntax-token-unexpected unformatted
module app

fn ones(xs: List<Int>) -> List<Int> {
  xs.map(fn(_) { 1 })
}
```
-->

<!--
```agl reject=call-arguments-mismatch
module app

type Shape =
  | Rect(width: Int, height: Int)

fn square() -> Shape {
  Rect(2, 2)
}
```
-->

### Habits from other languages

| Written | Write instead | Diagnostic |
| --- | --- | --- |
| `try`/`catch`, `throw` | Return a `Result`, pass it on with `?` | `foreign-try-catch` |
| `null`, `nil`, `undefined` | `Option`: `Some(x)`, `None` | `foreign-null-value` |
| `x += 1`, `x++` | `x = x + 1` | `foreign-compound-assignment` |
| `for (i = 0; …)`, `range(n)` | `for i in 0..<n` | `foreign-c-for-loop` |
| `let mut x` | `var x` | `foreign-let-mut` |
| `class`, `this`, `extends` | `type`, `fn Type.name(self)`; no inheritance | `foreign-class-inheritance` |
| `impl T { fn f(self) … }` | `fn T.f(self) …` | `syntax-impl-block-forbidden` |
| `c ? a : b` | `if c { a } else { b }` | `foreign-ternary-operator` |
| `async`, `await` | A plain call that passes `Io` | `foreign-async-await` |
| `.unwrap()`, `.expect("…")` | `match`, `?` or `.or(fallback)` | `foreign-unwrap-call` |
| `print(…)`, `println!`, `console.log` | `io.console.print(…)` | `foreign-print-call` |
| `from x import y`, `use x::*` | `import x`, then `x.name` | `foreign-from-import` |
| `;` after a statement | Nothing | `foreign-statement-semicolon` |
| `xs[i]` | `xs.get(i)`, an `Option` | `foreign-bracket-index` |
| `switch`, `case` | `match` | `foreign-switch-case` |
| `new Foo(…)` | `Foo(…)` | `foreign-new-operator` |
| `x => …`, `\|x\| …`, `lambda x:` | `fn(x) { … }` | `foreign-arrow-lambda` |
| `func`, `def`, `function` | `fn` | `foreign-function-keyword` |
| `&x`, `*p`, `&mut x` | `mut` at the parameter and the call | `foreign-reference-pointer` |
| `"a" + b` | `f"a{b}"` | `foreign-string-plus` |
| `if let Some(x) = e` | `match`, or `guard let Some(x) = e else { … }` | `foreign-if-let` |
| `.iter()`, `.collect()`, `.take(n)` | `.seq()`, `.to_list()`, `.limit(n)` | `foreign-iterator-method` |
| `yield` | Return a `Seq` built with `Seq.unfold` | `foreign-yield-statement` |
| `\(x)`, `format!(…)`, `"%d" % n`, backtick strings | `f"…{x}…"` | `foreign-interpolation-syntax` |
| `"${x}"` | `f"{x}"` | `name-plain-placeholder-forbidden` |
| `#[test]`, `assert_eq!`, `expect(…)`, `test name { }`, `func TestX(t *testing.T)` | `fn test_name(t: Test)` in a `_test.agl` file, with `t.equal(got, want: w)` | `foreign-test-form` |
| `loop { }`, `while (true)`, `for (;;)` | `for { }` | `foreign-endless-loop` |
| `/* … */` | `//` on each line | `foreign-block-comment` |

<!--
```agl reject=foreign-try-catch unformatted
module app

fn f() -> Int {
  try {
    return 1
  } catch (e) {
    return 0
  }
}
```

```agl reject=foreign-try-catch unformatted
module app

fn f() -> Int {
  throw(1)
}
```

```agl reject=foreign-null-value unformatted
module app

fn f() -> Option<Int> { null }
```

```agl reject=foreign-null-value unformatted
module app

fn f() -> Option<Int> { nil }
```

```agl reject=foreign-null-value unformatted
module app

fn f() -> Option<Int> { undefined }
```

```agl reject=foreign-compound-assignment unformatted
module app

fn f() -> Int {
  var x = 1
  x += 1
  return x
}
```

```agl reject=foreign-compound-assignment unformatted
module app

fn f() -> Int {
  var x = 1
  x++
  return x
}
```

```agl reject=foreign-c-for-loop unformatted
module app

fn f() -> Int {
  var t = 0
  for (i = 0; i < 3; i = i + 1) {
    t = t + i
  }
  return t
}
```

```agl reject=foreign-c-for-loop unformatted
module app

fn f() -> Int {
  var t = 0
  for i in range(3) {
    t = t + i
  }
  return t
}
```

```agl reject=foreign-let-mut unformatted
module app

fn f() -> Int {
  let mut x = 1
  return x
}
```

```agl reject=foreign-class-inheritance unformatted
module app

class Point {
  x: Int
}
```

```agl reject=foreign-class-inheritance unformatted
module app

type P = { x: Int }

fn P.get(self) -> Int {
  this.x
}
```

```agl reject=foreign-class-inheritance unformatted
module app

type P = { x: Int } extends Q
```

```agl reject=syntax-impl-block-forbidden unformatted
module app

type P = { x: Int }

impl P {
  fn get(self) -> Int {
    self.x
  }
}
```

```agl reject=type-method-misplaced
module app

pub fn Int.doubled(self) -> Int {
  self * 2
}
```

```agl reject=type-method-duplicate
module app

type P = { x: Int }

pub fn P.get(self) -> Int {
  self.x
}

pub fn P.get(self; plus: Int) -> Int {
  self.x + plus
}
```

```agl reject=type-impl-member-private
module app

pub type P = { x: Int }

fn P.show(self) -> String { f"{self.x}" }

impl Show for P
```

```agl reject=name-member-unknown
module app

type Score = new Int

fn size(score: Score) -> Natural {
  score.abs()
}
```

```agl reject=foreign-ternary-operator unformatted
module app

fn f(c: Bool) -> Int {
  c ? 1 : 2
}
```

```agl reject=foreign-async-await unformatted
module app

async fn f() -> Int {
  1
}
```

```agl reject=foreign-async-await unformatted
module app

fn g() -> Int { 1 }

fn f() -> Int {
  await g()
}
```

```agl reject=foreign-unwrap-call
module app

fn f(xs: List<Int>) -> Int {
  xs.first().unwrap()
}
```

```agl reject=foreign-unwrap-call
module app

fn f(xs: List<Int>) -> Int {
  xs.first().expect("empty")
}
```

```agl reject=foreign-print-call
module app

fn f() {
  print("hi")
}
```

```agl reject=foreign-print-call unformatted
module app

fn f() {
  println!("hi")
}
```

```agl reject=foreign-print-call
module app

fn f() {
  console.log("hi")
}
```

```agl reject=foreign-from-import unformatted
module app

from std import string
```

```agl reject=foreign-from-import unformatted
module app

use std::string::*
```

```agl reject=foreign-statement-semicolon unformatted
module app

fn f() -> Int {
  let x = 1;
  return x
}
```

```agl reject=foreign-bracket-index unformatted
module app

fn f(xs: List<Int>) -> Int {
  xs[0]
}
```

```agl reject=foreign-switch-case unformatted
module app

fn f(n: Int) -> Int {
  switch n {
    case 1:
      return 1
  }
  return 0
}
```

```agl reject=foreign-new-operator unformatted
module app

type P = { x: Int }

fn f() -> P {
  new P(x: 1)
}
```

```agl reject=foreign-arrow-lambda unformatted
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.map(x => x + 1)
}
```

```agl reject=foreign-arrow-lambda unformatted
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.map(|x| x + 1)
}
```

```agl reject=foreign-arrow-lambda unformatted
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.map(lambda x: x + 1)
}
```

```agl reject=foreign-function-keyword unformatted
module app

func f() -> Int {
  1
}
```

```agl reject=foreign-function-keyword unformatted
module app

def f() -> Int {
  1
}
```

```agl reject=foreign-function-keyword unformatted
module app

function f() -> Int {
  1
}
```

```agl reject=foreign-reference-pointer unformatted
module app

fn g(x: Int) -> Int { x }

fn f(x: Int) -> Int {
  g(&x)
}
```

```agl reject=foreign-reference-pointer unformatted
module app

fn f(p: Int) -> Int {
  *p
}
```

```agl reject=foreign-reference-pointer unformatted
module app

fn g(x: mut Int) {
  x = 1
}

fn f() {
  var x = 0
  g(&mut x)
}
```

```agl reject=foreign-string-plus unformatted
module app

fn f(name: String) -> String {
  "hi " + name
}
```

```agl reject=foreign-if-let unformatted
module app

fn f(x: Option<Int>) -> Int {
  if let Some(n) = x {
    return n
  }
  return 0
}
```

```agl reject=foreign-iterator-method
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.iter().to_list()
}
```

```agl reject=foreign-iterator-method
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.seq().collect()
}
```

```agl reject=foreign-iterator-method unformatted
module app

fn f(xs: List<Int>) -> List<Int> {
  xs.seq().take(2).to_list()
}
```

```agl reject=foreign-yield-statement unformatted
module app

fn f() -> Int {
  yield(1)
}
```

```agl reject=foreign-interpolation-syntax unformatted
module app

fn f(name: String) -> String {
  "hi \(name)"
}
```

```agl reject=foreign-interpolation-syntax unformatted
module app

fn f(name: String) -> String {
  format!("hi {}", name)
}
```

```agl reject=foreign-interpolation-syntax unformatted
module app

fn f(name: String) -> String {
  `hi ${name}`
}
```

```agl reject=foreign-interpolation-syntax unformatted
module app

fn f(n: Int) -> String {
  "%d" % n
}
```

```agl reject=foreign-test-form unformatted
module app

test adds {
  1
}
```

```agl reject=name-plain-placeholder-forbidden unformatted
module app

fn f(name: String) -> String { "hi ${name}" }
```

```agl reject=foreign-test-form unformatted
module app

#[test]
fn adds() {
}
```

```agl reject=foreign-test-form unformatted
module app

fn adds() {
  assert_eq!(1, 1)
}
```

```agl reject=foreign-test-form
module app

fn adds() {
  expect(1 == 1)
}
```

```agl reject=foreign-test-form unformatted
module app

test "adds" {
  1
}
```

```agl reject=foreign-test-form unformatted
module app

func TestAdds(t *testing.T) {
}
```

```agl reject=foreign-endless-loop unformatted
module app

fn f() {
  loop {
    break
  }
}
```

```agl reject=foreign-endless-loop unformatted
module app

fn f() {
  while (true) {
    break
  }
}
```

```agl reject=foreign-endless-loop unformatted
module app

fn f() {
  for (;;) {
    break
  }
}
```

```agl reject=foreign-block-comment unformatted
module app

/* note */
fn f() -> Int {
  1
}
```
-->

## Standard library at a glance

The prelude needs no import: `Int`, `Float`, `Bool`, `Char`, `String`, `List`, `Map`, `Set`,
`Option`, `Result`, `Seq`, `Natural`, `Positive`, `Io`, `Test`.
Every line below is a passing test; read `t.equal(expr, want: v)` as "`expr` is `v`".

```agl
module app

fn tally(words: List<String>) -> Map<String, Int> {
  var counts: Map<String, Int> = Map.from([])
  for w in words {
    counts.insert(w, counts.get(w).or(0) + 1)
  }
  return counts
}

fn gaps(xs: List<Int>) -> List<Int> {
  var out: List<Int> = []
  for (i, x) in xs.enumerate() {
    match xs.get(i + 1) {
      Some(next) => out.push(next - x),
      None => {},
    }
  }
  return out
}

type Booking = { day: Int, room: String }

// By day, then by room.
fn Booking.cmp(self, other: Booking) -> Ordering {
  match self.day.cmp(other.day) {
    Equal => self.room.cmp(other.room),
    order => order,
  }
}

impl Ord for Booking

fn schedule(bookings: List<Booking>) -> List<Booking> {
  bookings.sort()
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{args.len()} arguments")?
  return io.console.print("done")
}
```

```agl file=src/main_test.agl
module app

import std.list
import std.string

fn test_strings(t: Test) {
  t.equal("  hi  ".trim(), want: "hi")
  t.equal("a,b,c".split(","), want: ["a", "b", "c"])
  t.equal(string.join(["a", "b"], separator: "-"), want: "a-b")
  t.equal(string.concat(["a", "b", "c"]), want: "abc")
  t.equal("héllo".len(), want: 5)
  t.equal("hello".find("l"), want: Some(2))
  t.equal("a-b".replace(from: "-", to: "+"), want: "a+b")
  t.equal("Hi".upper(), want: "HI")
  t.equal("Hi".lower(), want: "hi")
  t.check(that: "hello".contains("ell"), reason: "contains")
  t.check(that: "hello".starts_with("he"), reason: "prefix")
  t.check(that: "hello".ends_with("lo"), reason: "suffix")
  t.equal(Int.parse("42"), want: Some(42))
  t.equal(Int.parse("4x"), want: None)
  t.equal(Int.parse("-4"), want: Some(-4))
  t.equal(Int.parse("+4"), want: None)
  t.equal("héllo".slice(from: 1, to: 2), want: "é")
  t.equal("hé".chars(), want: ['h', 'é'])
  t.equal(string.from_chars(['h', 'i']), want: "hi")
  t.equal("AZ".scalars(), want: [65, 90])
  t.equal('7'.to_digit(radix: 10), want: Some(7))
  t.check(that: '7'.is_ascii_digit(), reason: "digit")
  t.equal("a\nb".lines(), want: ["a", "b"])
  t.equal(7.checked_div(0), want: None)
  t.equal(Natural.of(-1), want: None)
}

fn test_lists(t: Test) {
  let xs = [3, 1, 2]
  t.equal(xs.len(), want: 3)
  t.equal(xs.get(0), want: Some(3))
  t.equal(xs.get(5), want: None)
  t.equal(xs.get(-1), want: None)
  t.equal(xs.first(), want: Some(3))
  t.equal(xs.map(fn(x) { x * 10 }), want: [30, 10, 20])
  t.equal(xs.filter(fn(x) { x > 1 }), want: [3, 2])
  t.equal(xs.fold(0, fn(sum, x) { sum + x }), want: 6)
  t.equal(xs.sort_by(fn(x) { x }), want: [1, 2, 3])
  t.equal(xs.slice(from: 1, to: 3), want: [1, 2])
  t.check(that: !xs.is_empty(), reason: "not empty")
  t.equal(xs.last(), want: Some(2))
  t.equal(xs.sort(), want: [1, 2, 3])
  t.equal(xs.reverse(), want: [2, 1, 3])
  t.check(that: xs.contains(2), reason: "has 2")
  t.check(that: xs.any(fn(x) { x > 2 }), reason: "some x > 2")
  t.check(that: xs.all(fn(x) { x > 0 }), reason: "every x > 0")
  t.equal(xs.find(fn(x) { x < 3 }), want: Some(1))
  t.equal(xs.zip(["a", "b", "c"]), want: [(3, "a"), (1, "b"), (2, "c")])
  t.equal(list.repeat(0, count: 2), want: [0, 0])
  t.equal(gaps([1, 4, 6]), want: [3, 2])
  var ys = xs
  ys.push(4)
  ys.append([5, 6])
  t.equal(ys, want: [3, 1, 2, 4, 5, 6])
  t.equal(ys.pop(), want: Some(6))
  t.equal(ys.replace(0, 9), want: Some(3))
  t.equal(ys.update(0, fn(mut y) { y = y + 1 }), want: Some(()))
  t.equal(ys.remove(1), want: Some(1))
  t.equal(ys, want: [10, 2, 4, 5])
  ys.update_all(fn(mut y) { y = y * 2 })
  t.equal(ys, want: [20, 4, 8, 10])
}

fn test_maps(t: Test) {
  var m = Map.from([("a", 1), ("b", 2)])
  m.insert("c", 3)
  t.equal(m.get("a"), want: Some(1))
  t.equal(m.get("z"), want: None)
  t.check(that: m.has("c"), reason: "has c")
  t.equal(m.len(), want: 3)
  t.check(that: !m.is_empty(), reason: "not empty")
  t.equal(m.remove("a"), want: Some(1))
  t.equal(m, want: Map.from([("c", 3), ("b", 2)]))
  t.equal(m.keys().sort(), want: ["b", "c"])
  t.equal(m.values().sort(), want: [2, 3])
  var s = Set.from([3, 1, 3])
  s.insert(2)
  t.check(that: s.has(1), reason: "has 1")
  t.check(that: !s.is_empty(), reason: "not empty")
  t.equal(s.to_list().sort(), want: [1, 2, 3])
  t.equal(tally(["x", "y", "x"]).get("x"), want: Some(2))
}

fn test_options_and_results(t: Test) {
  let some: Option<Int> = Some(2)
  let none: Option<Int> = None
  t.equal(some.or(0), want: 2)
  t.check(that: some.is_some(), reason: "is some")
  t.equal(none.or(0), want: 0)
  t.check(that: none.is_none(), reason: "is none")
  t.equal(some.map(fn(x) { x + 1 }), want: Some(3))
  t.equal(none.ok_or("missing"), want: Err("missing"))
  let ok: Result<Int, String> = Ok(1)
  t.equal(ok.map(fn(x) { x * 2 }), want: Ok(2))
  t.check(that: ok.is_ok(), reason: "is ok")
  t.equal(ok.and_then(fn(x) { Ok(x + 1) }), want: Ok(2))
  let bad: Result<Int, String> = Err("bad")
  t.check(that: bad.is_err(), reason: "is err")
  t.equal(bad.map_err(fn(e) { e.len() }), want: Err(3))
}

fn test_sequences(t: Test) {
  t.equal(Seq.range(from: 0, to: 4).to_list(), want: [0, 1, 2, 3])
  let evens = [1, 2, 3, 4].seq()
    .filter(fn(x) { x % 2 == 0 })
  t.equal(evens.to_list(), want: [2, 4])
  t.equal(Seq.repeat("a").limit(2).to_list(), want: ["a", "a"])
  let doubling = Seq.unfold(1, fn(n) { Some((n, n * 2)) })
  t.equal(doubling.limit(4).to_list(), want: [1, 2, 4, 8])
  t.equal(["a", "b"].enumerate(), want: [(0, "a"), (1, "b")])
  let numbers = ["1", "x", "3"].seq()
    .filter_map(fn(s) { Int.parse(s) })
  t.equal(numbers.to_list(), want: [1, 3])
}

fn test_two_keys(t: Test) {
  let late = Booking(day: 2, room: "A")
  let early = Booking(day: 1, room: "C")
  let got = schedule([late, early, Booking(day: 1, room: "B")])
  t.equal(got.map(fn(b) { f"{b.day}{b.room}" }), want: ["1B", "1C", "2A"])
}
```

`io.console.read_line()` reads a line of standard input and returns
`Result<Option<String>, stream.Error | Cancelled>`, `None` at the end; loop over it with `while let`.
A line that is not UTF-8, or a failed read, is `Err(stream.Failed(reason))`.

A `Seq` is lazy and may be endless; `to_list`, `fold`, `first` and a `for` loop run it.

`Map` and `Set` are in no order, and the next run may give another. Sort what you show, or use
`collections.SortedMap` and `collections.SortedSet`, which keep their keys in order. `s.pop()` and
`m.pop()` take out any one item or `(key, value)`: drain with `while let Some(x) = s.pop()`.

Change a collection held in another with `update`: `let _ = m.update(k, fn(mut g) { g.push(x) })`
changes it in place and gives `None` for a missing key or index. A `get`, a change and an `insert`
copy it whole.

`sort` and `sort_by` are stable. Tuples have no `Ord`, so to sort on several keys implement `Ord`
for the item type and call `sort`, as `schedule` does. The variable of `for i in a..<b` runs from
`a` to the last value it takes, and the checker knows it: in `for i in 0..<xs.len()`, `i` is a
`Natural` with no conversion. A start that may be negative proves nothing.

An index is a plain `Int`: `get`, `replace`, `update` and `remove` return `None` when it is negative
or past the end, and `slice` clamps both bounds. A count or a size (`limit`, `skip`, `repeat`,
`pow`) is `Natural` or `Positive`. `len`, `count` and `find` return a `Natural`.

<!--
```agl reject=type-bound-not-satisfied
module app

fn by_pair(pairs: List<(Int, Int)>) -> List<(Int, Int)> {
  pairs.sort()
}
```
-->

<!--
```agl reject=contract-refinement-not-proved
module app

fn total(xs: List<Int>, start: Int) -> Int {
  var sum = 0
  for i in start..<xs.len() {
    let k: Natural = i
    sum = sum + k
  }
  return sum
}
```
-->

<!--
```agl reject=syntax-range-end-ambiguous unformatted
module app

fn total(xs: List<Int>) -> Int {
  var sum = 0
  for i in 0..xs.len() {
    sum = sum + xs.get(i).or(0)
  }
  return sum
}
```
-->

<!--
```agl reject=type-range-bounds-mismatch
module app

fn count(a: UInt8, b: Int32) -> Int {
  var n = 0
  for _ in a..<b {
    n = n + 1
  }
  return n
}
```
-->

## Effects: files, time, tasks and channels

`Io` reaches the world through its fields: `io.console` (`Console`), `io.fs` (`Fs`),
`io.clock` (`Clock`), `io.log` (`Log`). Pass a function the narrowest one it needs. Their calls, and
channel `send` and `recv`, return `Result<_, … | Cancelled>`; `io.group`, `join` and
`task.each` return their function's result as it is, and `io.within` returns `Timed<T>`. In tests all of them run on the simulated
`t.io`; `agl run` uses the real ones.

```agl
module app

import std.fs
import std.stream
import std.task
import std.time

fn ask_name(console: Console) -> Result<String, stream.Error | Cancelled> {
  console.print("name?")?
  return Ok(console.read_line()?.or("nobody"))
}

// `fs.Error` is `NotFound(path:)`, `Denied(path:)`, `Exists(path:)` or `Failed(reason:)`.
fn describe(files: Fs, path: String) -> Result<String, fs.Error | Cancelled> {
  match files.stat(path) {
    Ok(entry) => Ok(f"{entry.name}: {entry.size} bytes"),
    Err(fs.NotFound(_)) => Ok(f"{path}: none"),
    Err(e) => Err(e),
  }
}

// `list` gives `fs.Entry` records: `name`, `size`, `is_dir`, `modified`.
fn subdirs(files: Fs, dir: String) -> Result<List<String>, fs.Error | Cancelled> {
  files.make_dir(f"{dir}/new")?
  files.write_string(f"{dir}/new/a.txt", content: "x")?
  assert files.read_string(f"{dir}/new/a.txt")? == "x", "written"
  var out: List<String> = []
  for entry in files.list(dir)? {
    if entry.is_dir {
      out.push(entry.name)
    }
  }
  return Ok(out)
}

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(n).times(3))?
  return Ok(n)
}

// A group runs tasks at once and returns only when all have finished.
// `g.spawn` gives each task its own `Io`; `join` waits for its result.
fn both(io: Io) -> Result<Int, Cancelled> {
  let start = io.clock.now()
  let sum = io.group(fn(g) -> Result<Int, Cancelled> {
    let a = g.spawn(fn(t) { pause(t, 30) })
    let b = g.spawn(fn(t) { pause(t, 40) })
    return Ok(a.join()? + b.join()?)
  })?
  let spent = io.clock.now().since(start)
  return Ok(sum + spent.to_ms())
}

// One task per item, at most `limit` at once; results in input order.
fn greet_all(io: Io, names: List<String>) -> List<Result<Int, Cancelled>> {
  task.each(io, names, fn(t, name) { pause(t, name.len()) }, limit: 2)
}

fn give_up_early(io: Io) -> String {
  match io.within(time.seconds(1), fn(inner) { inner.clock.sleep(time.seconds(5)) }) {
    Finished(_) => "finished",
    TimedOut => "timed out",
  }
}

fn count_letters(io: Io, inbox: Receiver<String>) -> Result<Int, Cancelled> {
  var n = 0
  while let Some(word) = inbox.recv(io)? {
    n = n + word.len()
  }
  return Ok(n)
}

// The body sends while a spawned task receives.
fn letters(io: Io, words: List<String>) -> Result<Int, task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 2)
  return io.group(fn(g) -> Result<Int, task.Closed | Cancelled> {
    let counter = g.spawn(fn(t) { count_letters(t, rx) })
    for word in words {
      tx.send(g.io, word)?
    }
    tx.close(g.io)
    return Ok(counter.join()?)
  })
}

// Sums both until both close, or nothing arrives for 1 s.
fn drain(io: Io, a: Receiver<Int>; b: Receiver<Int>) -> Result<Int, Cancelled> {
  var sum = 0
  var on_a = true
  var on_b = true
  while on_a || on_b {
    select {
      m = a.recv(io) if on_a => {
        sum = sum + m.or(0)
        on_a = m.is_some()
      },
      m = b.recv(io) if on_b => {
        sum = sum + m.or(0)
        on_b = m.is_some()
      },
      _ = io.clock.after(time.seconds(1)).recv(io) => return Ok(sum),
    }?
  }
  return Ok(sum)
}
```

```agl file=src/main_test.agl
module app

import std.fs
import std.stream
import std.task
import std.testing
import std.time

fn test_effects(t: Test) -> Result<(), fs.Error | stream.Error | task.Closed | Cancelled> {
  testing.stdin(t.io, ["Ada"])
  t.equal(ask_name(t.io.console)?, want: "Ada")
  t.equal(testing.printed(t.io), want: ["name?"])
  testing.file(t.io, "docs/a.txt", content: "hello")
  t.equal(describe(t.io.fs, "docs/a.txt")?, want: "a.txt: 5 bytes")
  t.equal(describe(t.io.fs, "docs/b.txt")?, want: "docs/b.txt: none")
  t.equal(subdirs(t.io.fs, "docs")?, want: ["new"])
  t.equal(both(t.io)?, want: 190)
  t.equal(greet_all(t.io, ["Al", "Bea"]), want: [Ok(2), Ok(3)])
  t.equal(give_up_early(t.io), want: "timed out")
  t.equal(letters(t.io, ["ab", "cde"])?, want: 5)
  t.io.log.info("checked")
  t.equal(testing.log_lines(t.io).len(), want: 1)
  testing.advance(t.io, time.seconds(5))
  t.check(that: t.io.elapsed() >= time.seconds(5), reason: "clock moved")
  t.check(that: time.seconds(1) > time.ms(999) + time.ns(5), reason: "durations compare")
  t.equal(time.ms(5) - time.ms(2), want: time.ms(3))
  return Ok(())
}
```

<!--
```agl file=src/drain_test.agl
module app

import std.task

fn test_drain(t: Test) -> Result<(), task.Closed | Cancelled> {
  let (atx, a) = task.channel<Int>(t.io, capacity: 1)
  let (btx, b) = task.channel<Int>(t.io, capacity: 1)
  atx.send(t.io, 2)?
  atx.close(t.io)
  btx.send(t.io, 3)?
  t.equal(drain(t.io, a, b: b)?, want: 5)
  t.equal([1, 2].par_map(fn(x) { x * 2 }), want: [2, 4])
  return Ok(())
}
```
-->

- A task, like a capability, is second-class: it cannot go in a list, a field or a `var`
  (`capability-storage-forbidden`). For a number of tasks known only at run time, use
  `task.each`. A spawned task must be bound: `g.spawn(…)` as a statement is
  `call-value-unused` and `let _ = g.spawn(…)` is `call-discard-forbidden`. When the group
  body returns, tasks not yet joined are cancelled, and the group waits for them. A closure gets an `Io` only as its parameter, as `g.spawn(fn(t) { … })` does.
- `task.channel<T>(io, capacity: n)` gives a bounded `(Sender<T>, Receiver<T>)`; both are
  handles that copy freely. `send` waits while the channel is full and `recv` while it is empty;
  each takes the `Io` of the scope it runs in. `recv` gives `None` once the channel is closed
  and drained, which ends a `while let` loop.
- A channel closes when `close` is called or its last `Sender` is gone. A `Sender` still bound
  anywhere, such as `tx` above, keeps it open, so close it when sending is done. A test in
  which no task can run and no timer is pending fails with a deadlock report naming what each
  task waits for.
- `select` waits, then makes one ready `recv` or `send` arm. A closed channel is always ready with
  `None`: guard its arm off with `if`. If all arms are guarded, add `else =>`.
  `io.clock.after(span)` is a channel, so it makes a timeout arm.
- `xs.par_map(f)` gives `xs.map(f)` for a pure `f` and costly items.
- Built programs run both on all cores: only `join`, channels, `Locked` and group ends order tasks.
- `io.within(span, fn(inner) { … })` gives `Finished(value)`, or `TimedOut` after cancelling
  the body at the deadline. `io.elapsed()` is the time since the program or test began.
- `std.time`: `ns`, `us`, `ms`, `seconds`, `minutes`, `hours` make a `Duration`, which has
  `+`, `-`, comparison, `times(n)` and `to_ms()`. `clock.now()` is an `Instant`;
  `later.since(earlier)` is a `Duration`.

<!--
```agl reject=call-value-unused
module app

fn start(io: Io) -> Int {
  io.group(fn(g) {
    g.spawn(fn(t) { 1 })
    return 0
  })
}
```
-->

<!--
```agl reject=capability-storage-forbidden
module app

fn first(io: Io) -> Int {
  io.group(fn(g) {
    let tasks = [g.spawn(fn(t) { 1 })]
    return tasks.len()
  })
}
```
-->

## Tests

Tests live in `src/…/<name>_test.agl` files of the module they test and run against a simulated
world, so they are repeatable.

```agl
module app

fn clamp(n: Int; low: Int, high: Int) -> Int {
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
  t.equal(clamp(5, low: 0, high: 10), want: 5)
  t.equal(clamp(-3, low: 0, high: 10), want: 0)
}

fn test_clamp_is_always_in_bounds(t: Test) {
  t.forall<Int>(fn(each, n) {
    let c = clamp(n, low: 0, high: 10)
    each.check(that: c >= 0 && c <= 10, reason: "out of bounds")
  })
}

fn test_pairs_of_values(t: Test) {
  t.forall<(Int, Int)>(fn(each, (a, b)) {
    let low = a.min(b)
    each.check(that: clamp(a, low: low, high: a.max(b)) == a, reason: "a is in range")
  })
}

// A test may return a `Result` to use `?`; an `Err` fails it.
fn test_parsed_input(t: Test) -> Result<(), String> {
  let n = Int.parse("12").ok_or("not a number")?
  t.equal(clamp(n, low: 0, high: 10), want: 10)
  t.not_equal(n, unwanted: 0)
  return Ok(())
}

// `t.io` is a simulated `Io` to hand to code under test.
fn test_printing(t: Test) -> Result<(), Cancelled> {
  t.io.console.print("from a test")
}
```

- `t.equal(got, want: w)` compares any two values of a data type and prints both on failure.
  `t.check(that: cond, reason: "…")` is for what `equal` cannot say.
- `t.forall<T>(fn(each, value) { … })` runs the body with 100 generated values of `T`; use a tuple
  type for several. A failure is shrunk and prints its seed; `agl test --seed n` replays it and
  `agl test --explore n` tries `n` more seeds.
- `std.testing` (test files only) sets up and reads the simulated world:
  `testing.stdin(t.io, lines)`, `testing.stdin_failure(t.io, reason)` (the next `read_line` after
  the lines queued so far is `Err(Failed(reason))`), `testing.file(t.io, path, content: text)`,
  `testing.advance(t.io, span)` to move the virtual clock, and `testing.printed(t.io)` and
  `testing.log_lines(t.io)`, the lines printed and logged so far. The clock is virtual, so a
  `sleep` costs no real time.
- `agl test word` runs only the tests whose name contains `word`.
- A failure prints `FAIL  app.test_name`, the file, line and column of the check, and the
  `got:` and `want:` values; the run exits 1.

<!--
```agl reject=test-type-forbidden
module app

fn test_here(t: Test) {
  t.equal(1, want: 1)
}
```
-->

`Test` may be named only in a `_test.agl` file (`test-type-forbidden`), and no other file may use
an item a test file declares.

## Commands

| Command | Does |
| --- | --- |
| `agl check [path]` | Parses and checks the package; prints nothing when clean |
| `agl fix` | Applies every `safe` fix; `agl fix --review` also applies `review` fixes |
| `agl fmt [paths]` | Rewrites files into the canonical layout; changes no code (`agl fix` does) |
| `agl test [filter]` | Checks the package, then runs its tests; flags `--seed n`, `--explore n` |
| `agl run [-- args]` | Checks the package, then runs `main` with the real `Io` |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic |
| `agl guide` | Prints this guide |
| `agl query <kind> ...` | Answers from the checked code, not its text; see below |

Unsure what a function is called? Ask `agl query` instead of guessing a name from another
language: `members <type>` lists fields, methods and interfaces; `find "String, String -> Int"`
lists functions by signature shape (order and labels ignored, `T` stands for any type, `...`
for any result, `--in <module>` narrows) and the closest ones when none fits; `def <name>`,
`refs <name>`, `callers <fn>` and `impls <name>` locate declarations and uses.

Once the tests pass, run `agl query copies`: it lists lines that copy a whole collection when a
loop reaches them.

Exit status: 0 clean, 1 when diagnostics or test failures were reported, 2 for a usage or
internal error. `agl run` exits 0 when `main` returns `Ok`, 1 when it returns `Err` (printed on
stderr) or the package fails to check, 101 on a trap, and 2 for a usage or internal
error, or a call that is not built yet, such as `http.fetch`. `agl test` is what judges a program:
write a test for what `main` should do and use `agl run` only to try it.

`--json`, before or after the command, prints one JSON object per line instead:

```sh
agl --json check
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
  let sum = xs.fold(0, fn(acc, x) { acc + x })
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
