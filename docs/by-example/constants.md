# Constants

A `let` at module level is a constant. There is no `const` keyword: a `let`
never changes, wherever it stands.

```rust title="AGL"
module app

// A `let` at module level is a constant. It states its type.
let seconds_per_minute: Int = 60

let site: String = "example.org"

// A constant can be computed from other constants.
let seconds_per_hour: Int = seconds_per_minute * 60

let half: Float = 0.5

fn minutes(seconds: Int) -> Int {
  seconds / seconds_per_minute
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(site)?
  io.console.print(f"{seconds_per_hour}")?
  io.console.print(f"{minutes(600)}")?

  // A constant has one type. Using it as a `Float` takes a conversion.
  io.console.print(f"{seconds_per_minute.to_float() * half}")?

  // A `let` inside a function is a constant of that function.
  let limit = 3 * seconds_per_hour
  io.console.print(f"{limit}")?
  return Ok(())
}
```

```text title="agl run"
example.org
3600
10
30.0
10800
```

## Notes

- A module-level `let` states its type. Leaving it out is
  `syntax-token-unexpected`, which asks for the `:`.
- Assigning to a constant is `name-binding-immutable`, the same diagnostic
  as for a local `let`.
- There is no `var` at module level, so a module has no global state.
- In Go `const n = 500000000` is untyped until it is used, so the same `n`
  serves as an `int` or a `float64`. An AGL constant has the one type it
  states, and a use at another type is a written conversion such as
  `to_float()`.

More: [Bindings](../language/bindings.md).

Next: [For](for.md)
