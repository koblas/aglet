# Variables

`let` binds a name to a value once. `var` declares a variable that can be
assigned. Every binding has a value from its first line.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `let` binds a name to a value, once. The type comes from the value.
  let greeting = "initial"
  io.console.print(greeting)?

  // A type can be written after the name.
  let width: Int = 80
  let ready: Bool = true
  io.console.print(f"{width} {ready}")?

  // A pattern binds several names in one `let`.
  let (low, high) = (1, 2)
  io.console.print(f"{low} {high}")?

  // `var` declares a variable. Only a `var` can be assigned.
  var total = 0
  total = total + width
  total = total + 1
  io.console.print(f"{total}")?

  // Every binding has a value, so there is no zero value. An empty list
  // says what it holds.
  var names: List<String> = []
  names.push("ada")
  io.console.print(f"{names.len()}")?
  return Ok(())
}
```

```text title="agl run"
initial
80 true
1 2
81
1
```

Assigning to a `let` is rejected before the program runs.

```rust title="AGL, rejected"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let total = 0
  total = total + 1
  io.console.print(f"{total}")?
  return Ok(())
}
```

```text title="agl check"
src/main.agl:5:3-5:8: error[name-binding-immutable] `total` cannot be assigned: `total` is bound with `let` or by a pattern, not `var`; only a `var` or a `mut` parameter can
  related 4:7-4:12: `total` is bound here
  docs: agl explain name-binding-immutable
```

The binding becomes `var total = 0`.

## Notes

- A block binds each name once. A second `let width` in the same block is
  `name-shadowing-forbidden`. A nested block may reuse the name.
- A local binding that is never read is `name-binding-unused`. A change to a
  `var` that nothing reads afterwards is `name-change-unused`.
- `=` is the only assignment. `total += 1` and `total++` are
  `foreign-compound-assignment`: write `total = total + 1`.
- `let` covers the whole value. A list bound with `let` cannot be pushed
  to, and a record bound with `let` cannot have a field assigned.
- In Go `var count int` starts at zero, `:=` declares and assigns, and every
  variable can be assigned. AGL has no zero value and no `:=`, and the
  keyword says whether the name can change.

More: [Bindings](../language/bindings.md).

Next: [Constants](constants.md)
