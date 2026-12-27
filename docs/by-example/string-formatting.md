# String formatting

An `f` literal embeds values: `f"total: {n}"`. A placeholder takes any
value whose type has `Show`. Every other value goes through
`string.debug`.

```rust title="AGL"
module app

import std.string

type Point = { x: Int, y: Int }

// `Show` is the interface behind `{…}`. A type gets it from a `show` method
// and an `impl` line.
fn Point.show(self) -> String { f"({self.x}, {self.y})" }

impl Show for Point

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let point = Point(x: 1, y: 2)
  let name = "Ada"
  let scores = [90, 72]

  // An `f` literal embeds the value of each `{…}`. `Int`, `Float`, `Bool`,
  // `Char` and `String` have `Show`.
  io.console.print(f"{name} {42} {3.5} {2.0} {true}")?

  // A placeholder holds one expression, such as a call or a sum.
  io.console.print(f"{name.upper()} scored {90 + 72} in {scores.len()} rounds")?

  // `Point` prints as its `show` method says.
  io.console.print(f"at {point}")?

  // `string.debug` prints any value the way a literal writes it. It is
  // how a list, an `Option` or a tuple gets into text.
  io.console.print(f"scores: {string.debug(scores)}")?
  io.console.print(string.debug(point))?
  io.console.print(string.debug(name))?
  io.console.print(string.debug((scores.first(), 0.5)))?

  // A literal brace in an `f` literal is written `\{`.
  io.console.print(f"\{\"x\": {point.x}\}")?
  return Ok(())
}
```

```text title="agl run"
Ada 42 3.5 2.0 true
ADA scored 162 in 2 rounds
at (1, 2)
scores: [90, 72]
Point(x: 1, y: 2)
"Ada"
(Some(90), 0.5)
{"x": 1}
```

A value with no `Show` cannot go in a placeholder.

```rust title="AGL, rejected"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let scores = [90, 72]
  io.console.print(f"scores: {scores}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:5:31-5:37: error[type-bound-not-satisfied] `List<Int>` does not implement `Show`, so `{…}` cannot embed it: write `{string.debug(scores)}`, with `import std.string`
  fix (safe): wrap it in `string.debug` and import `std.string`
    5:31-5:37 -> "string.debug(scores)"
    1:11-1:11 -> "\n\nimport std.string"
  docs: agl explain type-bound-not-satisfied
```

`agl fix` wraps the value and adds the import.

## Notes

- A placeholder has no format options. `{pi:.2}` and `{count:>5}` are
  `lex-placeholder-invalid`. `String`, `Int` and `Float` have no method
  for width, padding or a fixed number of decimal places.
- A placeholder holds no string or character literal and no brace. A
  larger expression is bound to a name first.
- An `f` literal with no placeholder is `lex-placeholder-missing`, and a
  plain literal with `{name}` around a name in scope is
  `name-plain-placeholder-forbidden`.
- A whole `Float` prints with a decimal point: `2.0`, not `2`.
- In Go, `fmt.Printf("%v %+v %6.2f", ...)` chooses the format with a
  verb, apart from the value. `%v` is closest to a placeholder and `%#v`
  to `string.debug`. Go's verbs cover width, base and precision, which
  AGL does not have; an AGL placeholder cannot name the wrong type for
  its value.

More: [Strings](../language/strings.md).

Next: [Number parsing](number-parsing.md)
