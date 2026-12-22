# Functions

A function is declared with `fn`. Its signature states the type of every
parameter and the type of the result. The shape of the body decides how
the result is returned.

```rust title="AGL"
module app

// A signature states the type of every parameter and, after `->`, the
// type of the result.
fn area(width: Int; height: Int) -> Int {
  // A body that is a single expression returns its value.
  width * height
}

// Every parameter has its own type, even when three share one.
fn volume(width: Int; height: Int, depth: Int) -> Int {
  // A body with statements returns its result with `return`.
  let base = area(width, height: height)
  return base * depth
}

// With no `->` the result is `()`, and the body needs no `return`.
fn check_size(size: Int) {
  assert size >= 0, "sides are not negative"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A call is `name(arguments)`. The arguments after the first carry a
  // label here, which the next page explains.
  let floor = area(3, height: 4)
  io.console.print(f"area = {floor}")?

  let room = volume(3, height: 4, depth: 2)
  check_size(room)
  io.console.print(f"volume = {room}")?
  return Ok(())
}
```

```text title="agl run"
area = 12
volume = 24
```

A body with a statement in it cannot end in a bare expression.

```rust title="AGL, rejected"
module app

fn area(width: Int; height: Int) -> Int {
  let size = width * height
  size
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{area(3, height: 4)}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:5:3-5:7: error[call-return-missing] this `Int` is never used: a body with statements returns its result with `return`
  fix (safe): return it
    5:3-5:3 -> "return "
  docs: agl explain call-return-missing
```

`agl fix` writes the `return`.

## Notes

- Types are inferred inside a body, never in a signature. A call can be
  checked against the signature alone.
- A result cannot be dropped. Calling `area(3, height: 4)` as a statement
  is `call-value-unused`.
- A function is in scope for its whole module: `main` may call a function
  declared below it.
- In Go, `func plus(a, b int) int` shares one type between two parameters
  and always ends in `return`. AGL writes each type out, and a one-line
  body needs no `return`. A Rust habit is the reason for
  `call-return-missing`: in Rust the last expression of any block is its
  value.

More: [Functions](../language/functions.md).

Next: [Labelled parameters](labelled-parameters.md)
