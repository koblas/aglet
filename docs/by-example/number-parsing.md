# Number parsing

`Int.parse` and `Float.parse` turn text into a number. Each returns an
`Option`: text that is not a number gives `None`, and the caller decides
what `None` means.

```rust title="AGL"
module app

import std.string

// `Int.parse` returns an `Option<Int>`: `Some(n)`, or `None` when the
// text is not a number. `or` supplies a value for the `None`.
fn count_or_zero(text: String) -> Int {
  Int.parse(text).or(0)
}

// A `match` handles the two cases apart.
fn describe(text: String) -> String {
  match Float.parse(text) {
    Some(value) => f"{text} is {value}",
    None => f"{text} is not a number",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(string.debug(Int.parse("135")))?
  io.console.print(string.debug(Int.parse("-42")))?
  io.console.print(string.debug(Float.parse("1.234")))?

  // `Int.parse` takes digits with an optional leading `-` and nothing
  // else: no `+`, no spaces, no `0x`, no `_`.
  for text in ["wat", "+42", " 42", "0x1c8", "1_000"] {
    io.console.print(f"{text}: {string.debug(Int.parse(text))}")?
  }

  // Text typed by a person is trimmed first.
  let typed = " 42 "
  io.console.print(f"{count_or_zero(typed)} {count_or_zero(typed.trim())}")?
  io.console.print(describe("2.5e3"))?
  io.console.print(describe("1,5"))?

  // `filter_map` keeps the fields that parse and drops the rest.
  let fields = "8,x,15,,20".split(",")
  let numbers = fields.seq()
    .filter_map(fn(field) { Int.parse(field) })
    .to_list()
  io.console.print(string.debug(numbers))?
  return Ok(())
}
```

```text title="agl run"
Some(135)
Some(-42)
Some(1.234)
wat: None
+42: None
 42: None
0x1c8: None
1_000: None
0 42
2.5e3 is 2500.0
1,5 is not a number
[8, 15, 20]
```

## Notes

- The number cannot be used until the `None` is dealt with: by `match`,
  by `.or(fallback)`, or by `.ok_or(error)` and `?`, as
  [Errors](errors.md) shows. `.unwrap()` is `foreign-unwrap-call`.
- `Int.parse` reads base 10 only. A number too large for an `Int` is
  `None`, not a wrapped value.
- `Float.parse` reads `3` as `3.0` and accepts an exponent. It needs a
  digit on both sides of a decimal point: `.5` and `1.` are `None`.
- In Go, `strconv.Atoi("135")` returns `(int, error)`, and
  `strconv.ParseInt(s, 0, 64)` also reads `0x1c8` and chooses a bit size.
  Go's error says why the text failed; AGL's `None` says only that it
  did, and has one base.

More: [Numbers](../language/numbers.md).

Next: [Sorting](sorting.md)
