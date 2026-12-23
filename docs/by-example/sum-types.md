# Sum types

A sum type is a closed set of variants. A value is exactly one of them,
and each variant can carry its own data. A `match` reads the value, and
the checker rejects a `match` that leaves a variant out.

```rust title="AGL"
module app

// A sum type is a closed set of variants. A variant with no fields does
// the work of a Go enum constant. A variant can also carry data.
type ServerState =
  | Idle
  | Connected
  | Retrying(attempt: Int)
  | Failed(reason: String)

// A sum type is read with `match`. Every variant needs an arm, and an arm
// binds the fields of its variant.
fn transition(state: ServerState) -> ServerState {
  match state {
    Idle => Connected,
    Connected => Retrying(1),
    Retrying(attempt) => Failed(f"no answer to attempt {attempt}"),
    Failed(reason) => Failed(reason),
  }
}

// A variant has no number and no text form. A `show` method and the line
// `impl Show for ServerState` give it one.
fn ServerState.show(self) -> String {
  match self {
    Idle => "idle",
    Connected => "connected",
    Retrying(attempt) => f"retrying, attempt {attempt}",
    Failed(reason) => f"failed: {reason}",
  }
}

impl Show for ServerState

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A variant is named alone, never as `ServerState.Idle`.
  var state = Idle
  for _ in 0..<4 {
    io.console.print(f"{state}")?
    state = transition(state)
  }
  return Ok(())
}
```

```text title="agl run"
idle
connected
retrying, attempt 1
failed: no answer to attempt 1
```

A `match` that misses a variant does not pass `agl check`.

```rust title="AGL, rejected"
module app

type ServerState =
  | Idle
  | Connected
  | Retrying(attempt: Int)

fn is_up(state: ServerState) -> Bool {
  match state {
    Idle => false,
    Connected => true,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{is_up(Retrying(1))}")
}
```

```text title="agl check"
src/main.agl:9:3-12:4: error[match-arms-not-exhaustive] match does not cover `Retrying(_)`
  related 6:5-6:27: variant declared here
  fix (safe): add arm Retrying(_) => todo
    12:1-12:1 -> "    Retrying(_) => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

Add the arm, or run `agl fix`, which adds it with `todo` as its body.

## Notes

- A variant is named alone: `Idle`, never `ServerState.Idle`, which is
  `name-member-unknown`.
- A variant with one field takes its value without a label, as in
  `Retrying(1)`. With two or more fields every call is labelled.
- Adding a variant to the type makes every `match` without an arm for it
  `match-arms-not-exhaustive`. An arm of `_` covers the rest, and gives
  that check up.
- A variant has no integer value, and a sum type has no list of its
  variants.
- In Go an enum is a set of `iota` constants of an integer type, with a
  `String` method for the names. Any integer converts to that type, and a
  `switch` may leave a constant out. A Go constant carries no data: a
  state with an attempt count is a struct or an interface there.

More: [Types](../language/types.md).

Next: [Newtypes](newtypes.md)
