# Values

`let` binds a name to a value once. `var` binds a name that you can assign
again. The basic types are `Int` (a 64-bit integer), `Float`, `Bool`, `Char`
(one character) and `String`, and the checker works out the type from the
value, so an annotation such as `born: Int` is optional here.

A string that starts with `f` is an f-string: each `{expression}` in it is
replaced by the value. AGL has no `+` for strings and no `+=`: you build text
with an f-string and write `age = age + 1`.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let name = "Ada"
  let born: Int = 1815
  let ratio = 2.5
  let known = true
  var age = 36
  age = age + 1
  io.console.print(f"{name} was born in {born}")?
  io.console.print(f"age {age}, ratio {ratio}, known {known}")?
  return Ok(())
}
```

```text title="agl run"
Ada was born in 1815
age 37, ratio 2.5, known true
```

## Change it

Change `var age` on line 8 to `let age` and run `agl check`:

<!-- agl: replace src/main.agl:8 `var age` with `let age` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:9:3-9:6: error[name-binding-immutable] `age` cannot be assigned: `age` is bound with `let` or by a pattern, not `var`; only a `var` or a `mut` parameter can
  related 8:7-8:10: `age` is bound here
  docs: agl explain name-binding-immutable
```

You change it back to `var`. A second `let name = "Grace"` further down the
same block is also an error, `name-shadowing-forbidden`: a block binds each
name once, so a name means one thing from its `let` to the end of the block.

The full rules are in [Bindings](../language/bindings.md),
[Strings](../language/strings.md) and [Numbers](../language/numbers.md).

Next: [Functions](03-functions.md)
