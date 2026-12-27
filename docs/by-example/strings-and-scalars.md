# Strings and scalars

A `String` is Unicode text. Its length and its positions count Unicode
scalar values, which Go calls runes. The bytes of the UTF-8 encoding are
a separate view, reached with `to_bytes`.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A `String` is Unicode text. This one is "hello" in Thai.
  let word = "สวัสดี"

  // `len` counts Unicode scalar values, not bytes.
  io.console.print(f"{word.len()} scalar values")?

  // `to_bytes` gives the UTF-8 encoding. Each scalar value here takes
  // three bytes.
  let bytes = word.to_bytes()
  io.console.print(f"{bytes.len()} bytes")?
  io.console.print(string.debug(bytes.get(0)))?

  // A `Char` is one scalar value. `chars` gives each one, and `enumerate`
  // pairs it with its position. `Int(c)` is its number, the code point.
  for (position, c) in word.chars().enumerate() {
    io.console.print(f"{position}: {string.debug(c)} {Int(c)}")?
  }

  // `slice` takes positions counted in scalar values, so it never cuts
  // one in half. A one-scalar slice is itself a `String`.
  let first = word.slice(from: 0, to: 1)
  io.console.print(f"{first} {first.len()} {first.to_bytes().len()}")?

  // A `\u` escape writes a scalar value by its number, in hex.
  let sara_a = "\u{E2A}"
  io.console.print(string.debug(first == sara_a))?

  // `scalars` gives the numbers alone, for arithmetic.
  io.console.print(string.debug("é".scalars()))?
  return Ok(())
}
```

```text title="agl run"
6 scalar values
18 bytes
Some(224)
0: 'ส' 3626
1: 'ว' 3623
2: 'ั' 3633
3: 'ส' 3626
4: 'ด' 3604
5: 'ี' 3637
ส 1 3
true
[233]
```

## Notes

- A string has no index form. `word[0]` is `foreign-bracket-index`: a
  part of a string is taken with `slice`, and a byte with
  `to_bytes().get(i)`, which returns an `Option`.
- `find` and `slice` use the same positions as `len`. `slice` clamps
  positions outside the text, so it has no failing case.
- A `Char` is not a number, where a Go rune is an integer: `c + 1` is
  `type-operator-not-defined`, and `Int(c)` gives the code point. 3626 is
  U+0E2A in decimal, the number the `\u{E2A}` escape writes in hex.
- In Go, `len(s)` counts bytes, `s[0]` is a byte, and a `range` loop
  yields runes with their byte offsets. A Go string may hold bytes that
  are not valid UTF-8. An AGL `String` is always valid Unicode and counts
  in scalar values; the byte view costs a call to `to_bytes`.

More: [Strings](../language/strings.md).

Next: [String functions](string-functions.md)
