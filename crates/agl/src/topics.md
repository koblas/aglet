# AGL topics

## strings

`String` and `Char`, each line a passing test: read `t.equal(expr, want: v)` as "`expr` is `v`".

<!--
```agl
module app
```
-->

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
```

- `'a'` is a `Char`: one character, not a number. `for c in s.chars()` walks a `String`, and
  `for (i, c) in s.chars().enumerate()` gives positions for `slice`. `Int(c)` is its code point and
  `Char.of(n)` an `Option<Char>`; `s.scalars()` gives code points, for arithmetic.
- `slice` clamps both bounds. `find` gives the position of the first match.
- In a plain string braces are ordinary (`"[0-9]{3}"`), except that `{x}` where `x` is a binding in
  scope is `name-plain-placeholder-forbidden`: add `f`, or write `\{`.
- A placeholder holds no string or character literal and no brace (`lex-placeholder-invalid`): bind the
  value to a name first.
- `Int.parse` takes an optional `-` and digits, nothing else.

<!--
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
-->

## lists

Each line is a passing test: read `t.equal(expr, want: v)` as "`expr` is `v`".

```agl
module app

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
```

```agl file=src/main_test.agl
module app

import std.list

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

fn test_two_keys(t: Test) {
  let late = Booking(day: 2, room: "A")
  let early = Booking(day: 1, room: "C")
  let got = schedule([late, early, Booking(day: 1, room: "B")])
  t.equal(got.map(fn(b) { f"{b.day}{b.room}" }), want: ["1B", "1C", "2A"])
}
```

- An index is a plain `Int`: `get`, `replace`, `update` and `remove` return `None` when it is negative
  or past the end, and `slice` clamps both bounds. `len` and `count` return a `Natural`.
- In `for x in xs`, `x` is a copy and the list is as it was when the loop began. Change items in place
  with `update_all` or `update`. To visit items that the loop itself adds, use
  `while let Some(x) = xs.get(i)`.
- `sort` and `sort_by` are stable. Tuples have no `Ord`: for several keys, implement `Ord` for the item
  type and call `sort`, as `schedule` does.
- `xs.par_map(f)` gives `xs.map(f)` for a pure `f` and costly items.

<!--
```agl reject=type-bound-not-satisfied
module app

fn by_pair(pairs: List<(Int, Int)>) -> List<(Int, Int)> {
  pairs.sort()
}
```
-->

## maps

Each line is a passing test: read `t.equal(expr, want: v)` as "`expr` is `v`".

```agl
module app

fn tally(words: List<String>) -> Map<String, Int> {
  var counts: Map<String, Int> = Map.from([])
  for w in words {
    counts.insert(w, counts.get(w).or(0) + 1)
  }
  return counts
}
```

```agl file=src/main_test.agl
module app

import std.collections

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

fn test_change_in_place(t: Test) {
  var groups: Map<String, List<Int>> = Map.from([("a", [1])])
  t.equal(groups.update("a", fn(mut g) { g.push(2) }), want: Some(()))
  t.equal(groups.update("z", fn(mut g) { g.push(2) }), want: None)
  groups.update_all(fn(k, mut g) { g.push(k.len()) })
  t.equal(groups.get("a"), want: Some([1, 2, 1]))
}

fn test_key_order(t: Test) {
  var m = collections.SortedMap.from([("b", 2), ("a", 1)])
  m.insert("c", 3)
  t.equal(m.keys(), want: ["a", "b", "c"])
  t.equal(m.first(), want: Some(("a", 1)))
}
```

- `Map` and `Set` are in no order, and the next run may give another. Sort what you show, or use
  `collections.SortedMap` and `collections.SortedSet`, which keep their keys in order.
- `for (k, v) in m` walks the map as it was when the loop began.
- A `get`, a change and an `insert` copy a collection held in the map whole; `update` changes it in
  place. Drop its result with `let _ = m.update(…)`.
- `s.pop()` and `m.pop()` take out any one item or `(key, value)`: drain with
  `while let Some(x) = s.pop()`.

## options

`Option` and `Result`, each line a passing test: read `t.equal(expr, want: v)` as "`expr` is `v`".

<!--
```agl
module app
```
-->

```agl file=src/main_test.agl
module app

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
```

```agl
module app

fn length_or_problem(text: String) -> Int {
  guard let Ok(n) = Int.parse(text).ok_or("not a number") else problem {
    return problem.len()
  }
  return n
}
```

- `?` on a `Result` gives the `Ok` value or returns the `Err`; the function's error type must include
  it. A union is written `A | B`, and one of its types is matched with `Err(e is A)`.
- `guard let Ok(v) = e else err { … }` binds the value, or names the error and leaves.
- `let _ = f()` cannot drop a `Result` (`call-discard-forbidden`): use `?` or `match`.
- `or` is for an `Option`. A `Result` is matched, and an error that is dropped is named:
  `Err(fs.NotFound(_)) => 0`. `Err(_)` passes only where the arm gives another `Err`.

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

## sequences

A `Seq` is lazy and may be endless; `to_list`, `fold`, `first` and a `for` loop run it.

<!--
```agl
module app
```
-->

```agl file=src/main_test.agl
module app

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
```

`limit` and `skip` take a `Natural`. `agl query members Seq` prints the rest, such as `flat_map`,
`chain`, `keep_while`, `chunks` and `split_first`.

## methods

A method is a top-level function that names its type, with `self` as the first parameter. An interface
lists methods; the line `impl Interface for Type`, with no block, says that the type's own methods meet
it.

```agl
module app

type Point = { x: Int, y: Int }

type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

type Score = new Int

type Pair<T> = { a: T, b: T }

fn Point.plus(self, other: Point) -> Point {
  Point(x: self.x + other.x, y: self.y + other.y)
}

fn Point.shift(mut self, dx: Int) {
  self.x = self.x + dx
}

fn Point.show(self) -> String { f"({self.x}, {self.y})" }

impl Show for Point

fn Pair<T: Show>.show(self) -> String { f"{self.a} and {self.b}" }

impl<T: Show> Show for Pair<T>

fn Score.doubled(self) -> Score {
  Score(self.value * 2)
}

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

type Planet = new String

fn Planet.name(self) -> String {
  self.value
}

impl Named for Planet

fn describe_all<T: Named>(items: List<T>) -> List<String> {
  items.map(fn(item) { item.name() })
}

// `Named` as a type: the list holds values of different types.
fn all_names(items: List<Named>) -> List<String> {
  items.map(fn(item) { item.name() })
}

fn mixed() -> List<String> {
  all_names([Named(Dot), Named(Planet("Mars"))])
}

fn moved(p: Point) -> String {
  var q = p.plus(Point(x: 1, y: 1))
  q.shift(2)
  return f"{p} -> {q}"
}
```

- Interpolation needs `Show`, which your types get only from an `impl`.
- A type has one method per name: no overloads. One method serves every interface that lists it.
- When the interface and the type are both `pub`, the method is `pub` too.
- An interface is a type when a package declares it and each method takes `self` (not `mut` or `take`) and
  names `Self` nowhere else. `Named(x)` is the only way to make a value. It has the interface's methods
  only: no `==`, no `Show`, no way back to `x`, and it does not meet the bound `T: Named`.
- A module cannot add a method to a built-in type or another module's type. Wrap it in a newtype, as
  `Score` does; it starts with no methods of its base, so reach those by `.value`.
- Prelude names (`Add`, `Sub`, `Equal`, `Less`, `Some`, …) cannot be redefined, as variants either.

<!--
```agl reject=type-bound-not-satisfied
module app

type Point = { x: Int, y: Int }

fn show(p: Point) -> String { f"{p}" }
```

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
-->

## refinements

`type Percent = Int in 0..=100` is an `Int` the checker keeps in range; `0..` has no upper bound.
`Natural` (0 and up) and `Positive` (1 and up) are built in.

```agl
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

fn percent_of(n: Int) -> Option<Percent> {
  Percent.of(n)
}

fn mean(xs: List<Int>; count: Positive) -> Float {
  let total = xs.fold(0, fn(sum, x) { sum + x })
  return total.to_float() / count.to_float()
}

fn share(part: Int; whole: Int) -> Int {
  if whole == 0 {
    return 0
  }
  return part * 100 / whole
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

- A value the checker cannot prove in range is `contract-refinement-not-proved`: convert with
  `Percent.of(n)`, an `Option`. Dividing by an `Int` that may be zero is `contract-divisor-zero`.
  Both say what was known, what was needed and because of what.
- A comparison or a `match` arm narrows a name: after `if n < 0 { return 0 }`, `n` fits a `Natural`,
  and in `while y != 0 { x % y }` the body knows `y` is not 0.
- `assert n >= 0, "set by the caller"` narrows the rest of its block and traps when it is false: use it
  for a fact the checker cannot work out, not for input that may be wrong.
- A guard narrows a `var` only until the next assignment or call that passes it `mut`, so declare a
  counter at its type: `var i: Natural = 0`.
- In `for i in 0..<xs.len()`, `i` is a `Natural` with no conversion. A start that may be negative
  proves nothing. The bounds share one integer type (`type-range-bounds-mismatch`), and a bare `a..b`
  is `syntax-range-end-ambiguous`.

<!--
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

## files

`Io` reaches the world through its fields: `io.console` (`Console`), `io.fs` (`Fs`), `io.clock`
(`Clock`), `io.log` (`Log`), `io.net`, `io.native` (`Foreign`, to call a C function) and others. Pass a function the narrowest one it needs:
`fs.read_only()` gives an `FsRead`, `fs.add_only()` an `FsAdd` (never replaces a file),
`net.connect_only()` a `NetConnect` (for `http.get`), `net.listen_only()` a `NetListen` (for
`http.serve`), `console.print_only()` a `ConsolePrint`. `fs.dir(path)`, `net.only(hosts:)` and
`proc.only(programs:)` keep the type; outside their limit is `Denied`. Calls
that can block, printing included, return `Result<_, … | Cancelled>`; `io.log.info(text)` and
`io.clock.now()` do not. For a few at once, declare a `capability type`, as `CopyIo` below: it also has
`group`, `within` and `scope`, as `Io` does, and `main` may take a `pub` one in place of `Io`.

```agl
module app

import std.fs
import std.stream

fn ask_name(console: Console) -> Result<String, stream.Error | Cancelled> {
  console.print("name?")?
  return Ok(console.read_line()?.or("nobody"))
}

fn count_chars(io: Io) -> Result<Int, stream.Error | Cancelled> {
  var count = 0
  while let Some(line) = io.console.read_line()? {
    count = count + line.len()
  }
  return Ok(count)
}

// `fs.Error` is `NotFound(path:)`, `Denied(path:)`, `Exists(path:)` or `Failed(reason:)`.
fn describe(files: FsRead, path: String) -> Result<String, fs.Error | Cancelled> {
  match files.stat(path) {
    Ok(entry) => Ok(f"{entry.name}: {entry.size} bytes"),
    Err(fs.NotFound(_)) => Ok(f"{path}: none"),
    Err(e) => Err(e),
  }
}

capability type CopyIo = { input: FsRead, output: FsAdd }

fn copy(io: CopyIo, name: String) -> Result<(), fs.Error | Cancelled> {
  let text = io.input.read_string(name)?
  return io.output.write_string(name, content: text)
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
```

```agl file=src/main_test.agl
module app

import std.fs
import std.stream
import std.testing

fn test_files(t: Test) -> Result<(), fs.Error | stream.Error | Cancelled> {
  testing.stdin(t.io, ["Ada", "ab", "c"])
  t.equal(ask_name(t.io.console)?, want: "Ada")
  t.equal(count_chars(t.io)?, want: 3)
  t.equal(testing.printed(t.io), want: ["name?"])
  testing.file(t.io, "docs/a.txt", content: "hello")
  t.equal(describe(t.io.fs.read_only(), "docs/a.txt")?, want: "a.txt: 5 bytes")
  t.equal(describe(t.io.fs.read_only(), "docs/b.txt")?, want: "docs/b.txt: none")
  t.equal(subdirs(t.io.fs, "docs")?, want: ["new"])
  let files = t.io.fs
  let io = CopyIo(input: files.dir("docs").read_only(), output: files.add_only())
  t.equal(copy(io, "a.txt"), want: Ok(()))
  t.equal(copy(io, "a.txt"), want: Err(fs.Exists("a.txt")))
  return Ok(())
}
```

- `read_line` gives `None` at the end of the input. A line that is not UTF-8, or a failed read, is
  `Err(stream.Failed(reason))`.
- A capability cannot go in a field, a list or a `var` (`capability-storage-forbidden`), and a closure
  cannot capture one (`closure-capability-capture-forbidden`): it takes it as a parameter.
- A resource (an open file, say) cannot be copied and must be finished. Passing it to a function lends
  it; passing it with `take` gives it away.

<!--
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
-->

## time

```agl
module app

import std.time

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(n).times(3))?
  return Ok(n)
}

fn give_up_early(io: Io) -> String {
  match io.within(time.seconds(1), fn(inner) { inner.clock.sleep(time.seconds(5)) }) {
    Finished(_) => "finished",
    TimedOut => "timed out",
  }
}

fn timed(io: Io) -> Result<Int, Cancelled> {
  let start = io.clock.now()
  let slept = pause(io, 10)?
  return Ok(slept + io.clock.now().since(start).to_ms())
}
```

```agl file=src/main_test.agl
module app

import std.testing
import std.time

fn test_time(t: Test) -> Result<(), Cancelled> {
  t.equal(give_up_early(t.io), want: "timed out")
  t.equal(timed(t.io)?, want: 40)
  testing.advance(t.io, time.seconds(5))
  t.check(that: t.io.elapsed() >= time.seconds(5), reason: "clock moved")
  t.check(that: time.seconds(1) > time.ms(999) + time.ns(5), reason: "durations compare")
  t.equal(time.ms(5) - time.ms(2), want: time.ms(3))
  return Ok(())
}
```

- `std.time`: `ns`, `us`, `ms`, `seconds`, `minutes`, `hours` make a `Duration`, which has `+`, `-`,
  comparison, `times(n)` and `to_ms()`. `clock.now()` is an `Instant`; `later.since(earlier)` is a
  `Duration`.
- `io.within(span, fn(inner) { … })` gives `Finished(value)`, or `TimedOut` after cancelling the body
  at the deadline. `io.elapsed()` is the time since the program or test began.
- In a test the clock is virtual, so a `sleep` costs no real time.

## tasks

A plain call waits; there is no `async`. Tasks run at once only inside a group.

```agl
module app

import std.task
import std.time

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
```

```agl file=src/main_test.agl
module app

fn test_tasks(t: Test) -> Result<(), Cancelled> {
  t.equal(both(t.io)?, want: 190)
  t.equal(greet_all(t.io, ["Al", "Bea"]), want: [Ok(2), Ok(3)])
  return Ok(())
}
```

- A function that takes a group names its type `Group<Io>`. One that only uses channels, locks or groups
  takes a `TaskScope`: pass `io.scope`.
- `io.group`, `join` and `task.each` return their function's result as it is.
- A spawned task must be bound: `g.spawn(…)` as a statement is `call-value-unused`, and
  `let _ = g.spawn(…)` is `call-discard-forbidden`.
- A task, like a capability, cannot go in a list, a field or a `var` (`capability-storage-forbidden`).
  For a number of tasks known only at run time, use `task.each`.
- A closure gets an `Io` only as its parameter, as `g.spawn(fn(t) { … })` does.
- When the group body returns, tasks not yet joined are cancelled, and the group waits for them.
- Built programs run tasks on all cores: only `join`, channels, `Locked` and group ends order them.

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

```agl reject=call-value-unused
module app

fn start(io: Io) -> Int {
  io.group(fn(g) {
    g.spawn(fn(t) { 1 })
    return 0
  })
}
```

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

## channels

```agl
module app

import std.task
import std.time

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

import std.task

fn test_channels(t: Test) -> Result<(), task.Closed | Cancelled> {
  t.equal(letters(t.io, ["ab", "cde"])?, want: 5)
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

- `task.channel<T>(io, capacity: n)` gives a bounded `(Sender<T>, Receiver<T>)`; both are handles that
  copy freely. `send` waits while the channel is full and `recv` while it is empty; each takes the `Io`
  of the scope it runs in. `recv` gives `None` once the channel is closed and drained.
- A channel closes when `close` is called or its last `Sender` is gone. A `Sender` still bound
  anywhere, such as `tx` above, keeps it open, so close it when sending is done. A test in which no
  task can run and no timer is pending fails with a report naming what each task waits for.
- `select` waits, then makes one ready `recv` or `send` arm. A closed channel is always ready with
  `None`: guard its arm off with `if`. If all arms are guarded, add `else =>`. `io.clock.after(span)`
  is a channel, so it makes a timeout arm.

## contracts

`requires` states what a caller must ensure, `ensures` what the function then promises. Write the
`ensures` before the body: `agl test` generates arguments and checks it, with no test to write.

```agl
module app

type Items = Int in 0..=1_000_000

type PageSize = Int in 1..=1000

// Exact: every item has a page, and no page is empty.
fn pages(items: Items, size: PageSize) -> Int
  ensures result * size >= items
  ensures (result - 1) * size < items
{
  (items + size - 1) / size
}

type Amount = Int in 0..=10_000

// Exact: the same as a plain version, slow but easy to trust.
fn best_pair(xs: List<Amount>) -> Int
  ensures result == plain_best_pair(xs)
{
  var first = 0
  var second = 0
  for x in xs {
    if x > first {
      second = first
      first = x
    } else if x > second {
      second = x
    }
  }
  return first + second
}

fn plain_best_pair(xs: List<Amount>) -> Int {
  let down = xs.sort_by(fn(x) { -x })
  return down.slice(from: 0, to: xs.len().min(2))
    .fold(0, fn(sum, x) { sum + x })
}

fn take_out(balance: Natural; amount: Natural) -> Int
  requires amount <= balance
  ensures result + amount == balance
{
  balance - amount
}
```

- Ask of each `ensures`: would a wrong body still pass? `ensures result >= 0` on `pages` passes for
  most wrong ones. Give what fixes the result: a bound on each side, the input recovered from
  the output, the total kept, or a plain version of the function.
- In an `ensures`, `result` is the result and `old(x)` the value a `mut` parameter had on entry. A
  clause calls only pure functions.
- `agl test` runs `app.pages.contract` for each function with an `ensures`, no capability, and
  parameters of data types. It tries every argument set when there are at most 1,000. Otherwise it
  tries 100, with the values beside the constants in your code. That is a test, not a proof.
- Put a limit on one value in its type, `Int in 1..=1000`, and use `requires` for a relation between
  two. The contract test fails when `requires` refuses nearly every set it generates.
- When a contract test fails, the body or the clause is wrong: work out which from the values it
  prints. Do not drop or loosen a clause to make a test pass. If the promise itself has to change,
  say so to the person you work for: `agl oracle-diff <rev>` lists every such change for them.
- `agl query contracts` says how each clause is backed: proved, every input tried, sampled or unchecked.

<!--
```agl
module app

type Jar = { coins: Natural }

fn Jar.put(mut self, n: Natural)
  requires n < 1_000
  requires self.coins < 1_000
  ensures self.coins == old(self.coins) + n
{
  self.coins = self.coins + n
}
```
-->

## testing

Tests live in `src/…/<name>_test.agl` files of the module they test and run against a simulated world,
so they are repeatable.

```agl
module app

fn clamp(n: Int; low: Int, high: Int) -> Int {
  n.max(low).min(high)
}
```

```agl file=src/main_test.agl
module app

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
- `t.forall<T>(fn(each, value) { … })` runs the body with 100 generated values of `T`, or with every
  value when there are at most 1,000; use a tuple type for several. A failure is shrunk and prints its seed; `agl test --seed n` replays it and
  `agl test --explore n` tries `n` more seeds.
- `std.testing` (test files only) sets up and reads the simulated world: `testing.stdin(t.io, lines)`,
  `testing.stdin_failure(t.io, reason)` (the `read_line` after the lines queued so far is
  `Err(Failed(reason))`), `testing.file(t.io, path, content: text)`, `testing.advance(t.io, span)`,
  `testing.printed(t.io)` and `testing.log_lines(t.io)`.
- `agl test word` runs only the tests whose name contains `word`. A failure prints
  `FAIL  app.test_name`, the place of the check, and the `got:` and `want:` values.
- `Test` may be named only in a `_test.agl` file (`test-type-forbidden`), and no other file may use an
  item a test file declares.

<!--
```agl reject=test-type-forbidden
module app

fn test_here(t: Test) {
  t.equal(1, want: 1)
}
```
-->

## habits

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
| `.unwrap()`, `.expect("…")` | `match` or `?`; `.or(fallback)` on an `Option` only | `foreign-unwrap-call` |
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

## commands

| Command | Does |
| --- | --- |
| `agl check [path]` | Parses and checks the package; prints nothing when clean |
| `agl fix` | Applies every `safe` fix; `agl fix --review` also applies `review` fixes |
| `agl fmt [paths]` | Rewrites files into the canonical layout; changes no code (`agl fix` does) |
| `agl test [filter]` | Checks the package, then runs its tests; flags `--seed n`, `--explore n` |
| `agl run [-- args]` | Checks the package, then runs `main` with the real `Io` |
| `agl explain <name>` | Prints a diagnostic's rule, example and fix, or a topic |
| `agl guide` | Prints the core of the language |
| `agl query <kind> ...` | Answers from the checked code, not its text |
| `agl oracle-diff <rev>` | Lists contracts, refinements and tests made weaker, and access widened, since a git revision, for a person to approve |

Kinds of `agl query`: `members <type>` lists fields, methods and interfaces; `find <shape>` lists
functions by signature (order and labels ignored, `T` stands for any type, `...` for any result,
`--in <module>` narrows) and the closest ones when none fits; `def <name>`, `refs <name>`,
`callers <fn>` and `impls <name>` locate declarations and uses; `copies` lists lines that copy a whole
collection when a loop reaches them; `contracts` lists how each contract clause is backed.

Exit status: 0 clean, 1 when diagnostics or test failures were reported, 2 for a usage or internal
error. `agl run` exits 0 when `main` returns `Ok`, 1 when it returns `Err` (printed on stderr) or the
package fails to check, 101 on a trap.

`agl test` and `agl run` read a file in any layout; only `agl check` reports the `format-…` names.
`agl fmt` changes the layout, but code such as `while true` or a body that is only `return e`
(`format-loop-condition-redundant`, `format-return-redundant`) is rewritten by `agl fix`.

A diagnostic:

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

The line gives the file, the span as line:column, the severity and the name; act on the name. A
`fix (safe)` is applied by `agl fix`. A `review` fix changes behaviour or guesses intent, and only
`agl fix --review` applies it. Some diagnostics have no fix.

`--json`, before or after the command, prints one JSON object per line instead. A diagnostic object
has `code` (the name), `severity` (`error` or `note`), `message`, `span` (`file`, and `start` and `end`
as `line` and `col`, both counted from 1), `related` spans, `fixes` (each with `title`, `applicability`
and `edits`) and `docs`. `agl --json test` prints one object per test, then a summary object.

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

```agl reject=format-file-not-canonical unformatted
module app

fn note(xs: List<Int>) {
  let n = xs.len()
  assert n >= 0, "a length"
  return
}
```
-->
