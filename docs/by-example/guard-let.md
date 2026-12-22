# Guard let

`guard let` binds the value inside an `Option` or a `Result`, or leaves.
The happy path stays at the left margin, with no nesting.

```rust title="AGL"
module app

type Order = { item: String, count: Int }

fn parse_order(line: String) -> Result<Order, String> {
  let parts = line.split(" ")
  // `guard let` binds the value inside a `Some`, or runs the `else`
  // block. That block must leave: here it returns.
  guard let Some(item) = parts.first() else {
    return Err("empty line")
  }
  // `item` is in scope from here to the end of the function. The code
  // that uses it is not nested inside a block.
  guard let Some(text) = parts.get(1) else {
    return Err(f"{item}: no count")
  }
  // For a `Result` the pattern is `Ok(…)`, and a name after `else`
  // binds the error.
  guard let Ok(count) = Int.parse(text).ok_or(text) else bad {
    return Err(f"{item}: `{bad}` is not a count")
  }
  return Ok(Order(item: item, count: count))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for line in ["tea 4", "milk", "sugar two"] {
    match parse_order(line) {
      Ok(order) => io.console.print(f"{order.count} of {order.item}")?,
      Err(problem) => io.console.print(problem)?,
    }
  }
  return Ok(())
}
```

```text title="agl run"
4 of tea
milk: no count
sugar: `two` is not a count
```

## Notes

- The pattern is `Some(…)` or `Ok(…)` and nothing else. A value with more
  cases is read with `match`.
- The `else` block cannot fall through to the code below. It ends in
  `return`, `break`, `continue` or a trap; anything else is
  `match-guard-not-diverging`.
- There is no `if let`. Writing one is `foreign-if-let`.
- In Go the same shape is `v, ok := m[key]` or `n, err := f()` followed by
  an `if` that returns. Go leaves `v` in scope when the check is left out;
  in AGL the name exists only after the `guard let` has bound it.

More: [Errors and traps](../language/errors.md).

Next: [Traps](traps.md)
