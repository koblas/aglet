# Errors

A function that can fail returns a `Result`: `Ok(value)` or `Err(error)`.
The error is an ordinary value of an ordinary type, and the caller cannot
reach the value without saying what happens to the error.

```rust title="AGL"
module app

// The ways reading a port can fail. An error is an ordinary type.
type PortError =
  | NotANumber(text: String)
  | OutOfRange(port: Int)

// A function that can fail says so in its result type.
fn port(text: String) -> Result<Int, PortError> {
  // `ok_or` turns the `Option` from `Int.parse` into a `Result`.
  // `?` returns the `Err` to the caller, or gives the value.
  let n = Int.parse(text).ok_or(NotANumber(text))?
  if n < 1 || n > 65535 {
    return Err(OutOfRange(n))
  }
  return Ok(n)
}

// The caller reads a `Result` with `match`. Every variant needs an arm.
fn describe(text: String) -> String {
  match port(text) {
    Ok(n) => f"listen on {n}",
    Err(NotANumber(bad)) => f"`{bad}` is not a number",
    Err(OutOfRange(n)) => f"{n} is not a port",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for text in ["8080", "http", "70000"] {
    io.console.print(describe(text))?
  }
  return Ok(())
}
```

```text title="agl run"
listen on 8080
`http` is not a number
70000 is not a port
```

## Notes

- `?` is the whole of error passing. It works only in a function whose own
  error type includes the error being passed.
- A `Result` cannot be dropped. Calling `port("80")` and ignoring what it
  returns is `call-value-unused`.
- There is no `try`, `catch` or `throw`, and no `.unwrap()`. Each is a
  diagnostic that names the AGL form.
- In Go a function returns `(int, error)` and the caller writes
  `if err != nil`. Go lets the caller skip that check; AGL does not. Go's
  `error` is one open interface; an AGL error type lists its cases, so the
  `match` in `describe` is checked for a missing one.

More: [Errors and traps](../language/errors.md).

Next: [Error unions](error-unions.md)
