# String functions

Most string operations are methods on `String`, in scope with no import.
Joining and debug printing are functions in `std.string`.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A shorter name for the console: this program prints many lines.
  let out = io.console
  let word = "test"
  let part = "es"

  // Questions about a string are methods. `find` answers an `Option`:
  // the position of the first match, or `None`.
  out.print(f"contains:    {word.contains(part)}")?
  out.print(f"starts_with: {word.starts_with(part)}")?
  out.print(f"ends_with:   {word.ends_with(part)}")?
  out.print(f"len:         {word.len()}")?
  out.print(f"find:        {string.debug(word.find(part))}")?

  // These return a new string. A `String` is never changed in place.
  out.print(word.upper())?
  out.print("TEST".lower())?
  out.print("foo".replace(from: "o", to: "0"))?
  out.print("  padded  ".trim())?
  out.print("hello".slice(from: 1, to: 3))?

  // `split` and `lines` give a `List<String>`.
  out.print(string.debug("a-b-c-d-e".split("-")))?
  out.print(string.debug("one\ntwo".lines()))?

  // Joining is in `std.string`. A `String` has no `+`.
  out.print(string.join(["a", "b"], separator: "-"))?
  out.print(string.concat(["a", "b", "c"]))?
  return Ok(())
}
```

```text title="agl run"
contains:    true
starts_with: false
ends_with:   false
len:         4
find:        Some(1)
TEST
test
f00
padded
el
["a", "b", "c", "d", "e"]
["one", "two"]
a-b
abc
```

## Notes

- `"a" + b` is `foreign-string-plus`. Text is built with an `f` literal,
  `string.join` or `string.concat`.
- `replace` replaces every match and labels both arguments, since both
  are strings: `replace(from: "o", to: "0")`.
- `find` returns `Option<Natural>`, never `-1`. The `None` case is
  handled with `match` or `.or(fallback)`.
- A placeholder cannot hold a string literal, so `{word.contains("es")}`
  is `lex-placeholder-invalid`. The program binds `part` first.
- In Go these are functions in the `strings` package:
  `strings.Contains(s, "es")`, `strings.Index`, `strings.Repeat`. AGL
  writes them as methods, and has fewer: no `repeat`, no `count` and no
  one-match `replace` on `String`.

More: [Strings](../language/strings.md).

Next: [String formatting](string-formatting.md)
