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
`agl fix` applies the fixes marked `safe`, `agl fmt` rewrites files into the one canonical
layout (the checker rejects any other layout), and `agl explain <name>` prints the rule behind a
name. Read the names: they say what is wrong.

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
- `io` is the only way to reach the world. `io.console.print(text)` returns a `Result`, so it is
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
```

- `let` binds once; `var` can be assigned, and so can its fields: `p.x = 3`. Assigning to a
  `let` is `name-binding-immutable`. A binding may not reuse a name already visible, a
  parameter's included (`name-shadowing-forbidden`), and an unused local is
  `name-binding-unused`; name it `_`.
- A type annotation is needed only where nothing else gives the type: `var xs: List<Int> = []`.
- `if`, `match` and blocks are expressions. An `if` used as a value needs `else`. A `match` must
  cover every case, with no guards; `_` matches anything.
- Integers are `Int` (64-bit) unless written otherwise; overflow traps. `Float` is separate and
  nothing converts implicitly: `n.to_float()`. Strings are `"…"`; `f"{expr}"` interpolates,
  and `\{` is a literal brace there. A placeholder holds no string literal and no brace
  (`lex-placeholder-invalid`): bind the value to a name first. In a plain string braces are
  ordinary (`"[0-9]{3}"`), except that `{x}` where `x` is a binding in scope is
  `name-plain-placeholder-forbidden`: add `f`, or write `\{`.
- A one-field constructor takes its value without a label: `OrderId(7)`. A variant is named
  alone, never through its type: `Shape.Circle(2)` is `name-member-unknown`.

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
  for i in 0..limit {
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
    out.push(n)
    n = n - 1
  }
  return out
}
```

`for x in xs` walks a `List`, `Set`, `Seq` or `Map` (as `(key, value)`); `for i in a..b` counts
with `b` excluded, `a..=b` included. `while c { }`, the endless `for { }` with `break`, and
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

fn f(n: Int) -> Int {
  let n = 2
  return n
}
```

```agl reject=type-bound-not-satisfied
module app

type Point = { x: Int, y: Int }

fn show(p: Point) -> String { f"{p}" }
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
Dividing by an `Int` that may be zero is `contract-divisor-zero`: divide by a `Positive`.
`Natural` (0 and up) and `Positive` (1 and up) are built in.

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

### Habits from other languages

| Written | Write instead | Diagnostic |
| --- | --- | --- |
| `try`/`catch`, `throw` | Return a `Result`, pass it on with `?` | `foreign-try-catch` |
| `null`, `nil`, `undefined` | `Option`: `Some(x)`, `None` | `foreign-null-value` |
| `x += 1`, `x++` | `x = x + 1` | `foreign-compound-assignment` |
| `for (i = 0; …)`, `range(n)` | `for i in 0..n` | `foreign-c-for-loop` |
| `let mut x` | `var x` | `foreign-let-mut` |
| `class`, `this`, `extends` | `type`, `impl` and `self`; no inheritance | `foreign-class-inheritance` |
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

impl P {
  fn get(self) -> Int {
    this.x
  }
}
```

```agl reject=foreign-class-inheritance unformatted
module app

type P = { x: Int } extends Q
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

The prelude needs no import: `Int`, `Float`, `Bool`, `String`, `List`, `Map`, `Set`, `Option`,
`Result`, `Seq`, `Natural`, `Positive`, `Io`, `Test`. Modules such as `std.string` are imported.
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

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{args.len()} arguments")?
  return io.console.print("done")
}
```

```agl file=src/main_test.agl
module app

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
}

fn test_lists(t: Test) {
  let xs = [3, 1, 2]
  t.equal(xs.len(), want: 3)
  t.equal(xs.get(0), want: Some(3))
  t.equal(xs.get(5), want: None)
  t.equal(xs.first(), want: Some(3))
  t.equal(xs.map(fn(x) { x * 10 }), want: [30, 10, 20])
  t.equal(xs.filter(fn(x) { x > 1 }), want: [3, 2])
  t.equal(xs.fold(0, fn(sum, x) { sum + x }), want: 6)
  t.equal(xs.sort_by(fn(x) { x }), want: [1, 2, 3])
  t.equal(xs.slice(from: 1, to: 3), want: [1, 2])
  t.check(that: !xs.is_empty(), reason: "not empty")
  var ys = xs
  ys.push(4)
  ys.append([5, 6])
  t.equal(ys, want: [3, 1, 2, 4, 5, 6])
}

fn test_maps(t: Test) {
  var m = Map.from([("a", 1), ("b", 2)])
  m.insert("c", 3)
  t.equal(m.get("a"), want: Some(1))
  t.equal(m.get("z"), want: None)
  t.check(that: m.has("c"), reason: "has c")
  t.equal(m.len(), want: 3)
  t.equal(m.remove("a"), want: Some(1))
  t.equal(m.entries(), want: [("b", 2), ("c", 3)])
  t.equal(tally(["x", "y", "x"]).get("x"), want: Some(2))
}

fn test_options_and_results(t: Test) {
  let some: Option<Int> = Some(2)
  let none: Option<Int> = None
  t.equal(some.or(0), want: 2)
  t.equal(none.or(0), want: 0)
  t.equal(some.map(fn(x) { x + 1 }), want: Some(3))
  t.equal(none.ok_or("missing"), want: Err("missing"))
  let ok: Result<Int, String> = Ok(1)
  t.equal(ok.map(fn(x) { x * 2 }), want: Ok(2))
  t.equal(ok.and_then(fn(x) { Ok(x + 1) }), want: Ok(2))
  let bad: Result<Int, String> = Err("bad")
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
}
```

`io.console.print(text)` writes a line and returns `Result<(), Cancelled>`.
`io.console.read_line()` reads a line of standard input and returns
`Result<Option<String>, Cancelled>`, `None` at the end; loop over it with `while let`.

A `Seq` is lazy and may be endless: `map`, `filter`, `limit` and `skip` build a new one, and `to_list`, `fold`,
`first` and a `for` loop run it.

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
an item a test file declares. `agl test` checks the package first: a package with diagnostics
runs no tests.

## Commands

| Command | Does |
| --- | --- |
| `agl check [path]` | Parses and checks the package; prints nothing when clean |
| `agl fix` | Applies every `safe` fix; `agl fix --review` also applies `review` fixes |
| `agl fmt [paths]` | Rewrites files into canonical form |
| `agl test [filter]` | Checks the package, then runs its tests; flags `--seed n`, `--explore n` |
| `agl run [-- args]` | Checks the package, then runs `main` with the real `Io`; `args` reach `main` |
| `agl explain <name>` | Prints the rule, an example and the fix for one diagnostic |
| `agl guide` | Prints this guide |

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
