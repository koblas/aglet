# Option and Result

AGL has no `null` and no exceptions. A value that may be absent is an
`Option<T>`: `Some(value)` or `None`. An operation that may fail returns a
`Result<T, E>`: `Ok(value)` or `Err(error)`. Both are sum types, so `match`
reads them.

Two forms shorten the common cases. `guard let Some(n) = … else { … }` binds
`n` for the rest of the function, or runs the `else` block, which must leave.
`?` after a `Result` gives the `Ok` value, or returns the `Err` from the
enclosing function.

```rust title="AGL"
module app

fn quantity(text: String) -> Result<Int, String> {
  guard let Some(n) = Int.parse(text) else {
    return Err(f"{text} is not a number")
  }
  return Ok(n)
}

fn reserve(text: String; stock: Int) -> Result<Int, String> {
  let wanted = quantity(text)?
  if wanted > stock {
    return Err(f"{wanted} is more than the {stock} in stock")
  }
  return Ok(stock - wanted)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for text in ["2", "two", "9"] {
    let line = match reserve(text, stock: 5) {
      Ok(left) => f"reserved {text}, {left} left",
      Err(reason) => reason,
    }
    io.console.print(line)?
  }
  return Ok(())
}
```

```text title="agl run"
reserved 2, 3 left
two is not a number
9 is more than the 5 in stock
```

`Int.parse` returns an `Option<Int>`. `quantity` turns its `None` into an
`Err` that says what was wrong, and `reserve` passes that `Err` on with `?`.

## Change it

Change line 11 to `let wanted = quantity(text).unwrap()`, as you would in
Rust, and run `agl check`:

<!-- agl: replace src/main.agl:11 `quantity(text)?` with `quantity(text).unwrap()` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:11:31-11:37: error[foreign-unwrap-call] there is no `.unwrap()`: use `match` or `?`, or `.or(…)` on an `Option`
  docs: agl explain foreign-unwrap-call
```

Nothing in AGL takes the value out of a `Result` and stops the program when
there is none: you put the `?` back.

The full rules are in [Errors and traps](../language/errors.md).

Next: [Loops](07-loops.md)
