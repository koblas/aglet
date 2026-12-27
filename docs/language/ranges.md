# Ranges

A range between two bounds says whether it includes its end. `a..<b` stops
before `b`. `a..=b` includes it. A bare `a..b` is an error.

## The problem

`0..10` does not mean one thing across languages. It leaves 10 out in Rust and
Zig, and includes it in Kotlin, Ruby and Haskell. A reader, or a model, brings
one habit or the other. The wrong guess is an off-by-one error that compiles.

AGL has no form to guess about: each range states its end.

## The two forms

```rust title="AGL"
module app

pub fn sum_below(n: Int) -> Int {
  var total = 0
  for i in 0..<n {
    total = total + i
  }
  return total
}

pub fn sum_through(n: Int) -> Int {
  var total = 0
  for i in 0..=n {
    total = total + i
  }
  return total
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{sum_below(4)} {sum_through(4)} {sum_below(0)}")?
  return Ok(())
}
```

```text title="agl run"
6 10 0
```

`sum_below(4)` adds 0, 1, 2 and 3. `sum_through(4)` adds 4 as well.
`sum_below(0)` is 0: when the start equals the end under `..<`, or is past
it, the body does not run.

## Where a range appears

A range appears in three places, and means the same thing in each.

| Place | Example | Meaning |
| --- | --- | --- |
| A `for` header | `for i in 0..<n { }` | `i` takes each value in turn |
| A pattern | `0..<50 => "fail"`, `'a'..='z' => "letter"` | The arm matches a value inside the range. Only a pattern ranges over `Char` |
| A refinement | `type Percent = Int in 0..=100` | The type holds only values inside the range |

```rust title="AGL"
module app

pub type Percent = Int in 0..=100

pub fn grade(score: Percent) -> String {
  match score {
    0..<50 => "fail",
    50..<80 => "pass",
    80..=100 => "merit",
  }
}
```

<!-- agl: save grade -->

The three arms cover every `Percent`, so the `match` needs no `_` arm.

A refinement may leave the upper bound off: `type Backlog = Int in 0..` holds
every `Int` from 0 up. This is the only range written with a bare `..`,
because there is no end to include or leave out.

## What the compiler rejects

### A bare `..` between two bounds

```rust title="AGL, rejected"
module app

pub fn sum_below(n: Int) -> Int {
  var total = 0
  for i in 0..n {
    total = total + i
  }
  return total
}
```

```text title="agl check"
src/main.agl:5:13-5:15: error[syntax-range-end-ambiguous] a range between two bounds says whether it includes its end: write `..<` to stop before the end, or `..=` to include it
  fix (safe): write `..<`
    5:13-5:15 -> "..<"
  docs: agl explain syntax-range-end-ambiguous
```

`agl fix` writes `..<`, the reading that Rust, Zig and Python's `range` give.
Write `..=` by hand where the end belongs in the range.

### Arms that leave a value out

Change the last arm of `grade` to `80..<100`, and 100 has no arm:

<!-- agl: restore grade -->
<!-- agl: replace src/main.agl:9 `80..=100` with `80..<100` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:6:3-10:4: error[match-arms-not-exhaustive] match does not cover `100`
  fix (safe): add arm _ => todo
    10:1-10:1 -> "    _ => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

This is the off-by-one error from the top of the page, reported before the
program runs.

### A range used as a value

```rust title="AGL, rejected"
module app

pub fn sum_below(n: Int) -> Int {
  let steps = 0..<n
  return 0
}
```

```text title="agl check"
src/main.agl:4:16-4:19: error[syntax-range-value-forbidden] a range is not a value: ranges appear only in `for` headers, patterns and refinements
  docs: agl explain syntax-range-value-forbidden
```

A range is syntax, not a value: it cannot be bound, passed or stored.

## Coming from another language

| Language | Leaves the end out | Includes the end |
| --- | --- | --- |
| AGL | `0..<n` | `0..=n` |
| Rust | `0..n` | `0..=n` |
| Go | `for i := range n` | `for i := 0; i <= n; i++` |
| Swift | `0..<n` | `0...n` |
| Kotlin | `0..<n`, `0 until n` | `0..n` |
| Python | `range(n)` | `range(n + 1)` |

A C-style `for (i = 0; i < n; i = i + 1)` and a call to `range(n)` are
`foreign-c-for-loop`, and the diagnostic names `for i in 0..<n`. The other
borrowed forms are listed in [Deliberate omissions](omissions.md).

## Look it up

- `agl explain syntax-range-end-ambiguous`, `syntax-range-bound-missing` and
  `syntax-range-value-forbidden` print each rule with an example and its fix.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 7, defines the bound types and the order of evaluation.
- [Diagnostics](../toolchain/diagnostics.md) explains how diagnostic names are
  built.
- Tour lesson: [Loops](../tour/07-loops.md).
