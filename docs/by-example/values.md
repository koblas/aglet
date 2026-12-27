# Values

AGL has strings, integers, floats and booleans. Each value has one type, and
no value changes type unless the program writes the conversion.

```rust title="AGL"
module app

import std.string

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // Strings join inside an f-string. There is no `+` for strings.
  let first = "agl"
  let second = "lang"
  io.console.print(f"{first}{second}")?

  // Integers are `Int`, 64 bits wide. `/` on two integers drops the
  // remainder and `%` gives it.
  io.console.print(f"1 + 1 = {1 + 1}")?
  io.console.print(f"7 / 2 = {7 / 2}, 7 % 2 = {7 % 2}")?

  // A float literal has digits on both sides of the dot.
  io.console.print(f"7.0 / 2.0 = {7.0 / 2.0}")?

  // An `Int` never becomes a `Float` by itself: the program converts it.
  let count = 3
  io.console.print(f"half of {count} = {count.to_float() / 2.0}")?

  // Booleans, with `&&`, `||` and `!`.
  io.console.print(f"{true && false}")?
  io.console.print(f"{true || false}")?
  io.console.print(f"{!true}")?

  // `string.debug` prints a string as it is written in source.
  io.console.print(string.debug(first))?
  return Ok(())
}
```

```text title="agl run"
agllang
1 + 1 = 2
7 / 2 = 3, 7 % 2 = 1
7.0 / 2.0 = 3.5
half of 3 = 1.5
false
true
false
"agl"
```

## Notes

- An f-string, `f"…"`, embeds values in `{…}`. A placeholder holds an
  expression but no string or character literal and no brace: bind the value
  to a name first, or `agl check` reports `lex-placeholder-invalid`.
- An integer literal is never a `Float`. `count / 2.0` with an `Int` on the
  left is `type-value-mismatch`: write `count.to_float() / 2.0`.
- An integer result that does not fit in 64 bits stops the program with a
  trap. It does not wrap around.
- In Go strings join with `+`, as in `"go" + "lang"`, and `fmt.Println`
  prints several values of any type. AGL joins and formats with an f-string,
  and `"a" + "b"` is `foreign-string-plus`. Go converts an untyped constant
  to the type it meets; AGL has no untyped numbers.

More: [Numbers](../language/numbers.md).

Next: [Variables](variables.md)
