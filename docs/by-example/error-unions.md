# Error unions

A function that fails in several unrelated ways lists each error type in
its `Result`, joined with `|`. The caller's `match` must cover every one.

```rust title="AGL"
module app

// Two error types, each declared on its own. Neither knows the other.
type ParseError =
  | Blank
  | NotANumber(text: String)

type TooLarge = { limit: Int }

fn quantity(text: String) -> Result<Int, ParseError> {
  if text.is_empty() {
    return Err(Blank)
  }
  return Int.parse(text).ok_or(NotANumber(text))
}

// This function fails in either way, so its error type is a union.
// `?` passes a `ParseError` up because the union includes it.
fn order_size(text: String) -> Result<Int, ParseError | TooLarge> {
  let n = quantity(text)?
  if n > 100 {
    return Err(TooLarge(100))
  }
  return Ok(n)
}

// A variant of a union member is matched by name. A record member is
// matched by its type, with `is`, which also binds it.
fn describe(text: String) -> String {
  match order_size(text) {
    Ok(n) => f"order {n}",
    Err(Blank) => "nothing entered",
    Err(NotANumber(bad)) => f"`{bad}` is not a number",
    Err(e is TooLarge) => f"over the limit of {e.limit}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for text in ["12", "", "a dozen", "500"] {
    io.console.print(describe(text))?
  }
  return Ok(())
}
```

```text title="agl run"
order 12
nothing entered
`a dozen` is not a number
over the limit of 100
```

## Notes

- A union is written only as the error type of a `Result`. It needs no
  declaration and no wrapper type: `ParseError | TooLarge` is the whole of
  it.
- `?` passes an error up only when the function's own error type includes
  it. Leaving `ParseError` out of `order_size` is
  `call-propagate-error-mismatch`.
- A `match` on the union is checked like any other: an arm is needed for
  each variant of `ParseError` and for `TooLarge`.
- In Go each failure is a value behind the one `error` interface, and the
  caller asks about it with `errors.Is` or `errors.As`. Go's function
  signature does not say which errors can come back; AGL's does, so the
  checker finds a case the caller left out. The cost is that adding an
  error type to a function changes its signature and its callers.

More: [Errors and traps](../language/errors.md).

Next: [Guard let](guard-let.md)
