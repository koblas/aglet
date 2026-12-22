# Capabilities

A function reaches the world only through a capability passed to it. `main`
receives `Io`, which holds them all, and hands each function the part it
needs. A function with no capability parameter is pure.

```rust title="AGL"
module app

import std.time

// A pure function: no capability parameter, so it cannot print, sleep or
// read a file. The same arguments always give the same result.
fn receipt(item: String, pence: Int) -> String { f"{item}: {pence} pence" }

// `Console` is one part of `Io`. This function can print and read standard
// input, and nothing else.
fn show(console: Console, line: String) -> Result<(), Cancelled> {
  console.print(line)
}

// `Clock` is another part. This function can sleep and read the time.
fn settle(clock: Clock) -> Result<(), Cancelled> {
  clock.sleep(time.ms(5))
}

// Only `main` holds the whole `Io`. It hands each function the narrowest
// part that function needs.
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let line = receipt("tea", 250)
  show(io.console, line)?
  settle(io.clock)?
  // A capability may be bound with `let` and passed on.
  let out = io.console
  show(out, "paid")?
  return Ok(())
}
```

```text title="agl run"
tea: 250 pence
paid
```

A capability is passed, never kept. A record that holds its own console, a
common shape in Go, is rejected:

```rust title="AGL, rejected"
module app

// A record that keeps its own console, as a Go struct keeps a logger.
type Till = { name: String, console: Console }

fn open(till: Till) -> Result<(), Cancelled> {
  till.console.print(f"{till.name} is open")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  open(Till(name: "till 1", console: io.console))
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:4:38-4:45: error[capability-storage-forbidden] `Console` is a capability, a second-class type: it may be a parameter, a `let` binding or a function's result, but not stored in a type argument, a tuple or a field
  docs: agl explain capability-storage-forbidden
```

The fix is to drop the field and give `open` a `console: Console`
parameter.

## Notes

- The parameter list says what a function can touch. `receipt` takes no
  capability, so no call to it can print, sleep or open a file.
- A capability may be a parameter, a `let` binding or an argument. In a
  field, a `var`, a list or a tuple it is `capability-storage-forbidden`.
- A closure does not capture a capability
  (`closure-capability-capture-forbidden`): it takes one as a parameter.
  The functions given to `map`, `filter` and `fold` must be pure.
- The parts of `Io` include `io.console`, `io.clock`, `io.fs`, `io.net`
  and `io.log`. No program can make an `Io` of its own.
- In Go any function may call `fmt.Println`, `time.Now` or `os.Open`, and
  its signature does not show it. Go passes a `context.Context` down the
  call chain by convention; AGL passes `Io` the same way, and the checker
  requires it. The cost is one more parameter on each function that has an
  effect.

More: [Capabilities](../language/capabilities.md).

Next: [Tasks](tasks.md)
