# Resources and defer

A `resource type` owns something outside the program, such as an open
file. Its values are linear: each one has one owner, is never copied, and
is finished, given away or lent. `defer` states the finishing call on the
line after the value is acquired.

```rust title="AGL"
module app

import std.fs
import std.stream

// A resource owns something outside the program, here an open file.
// `requires close`: every `Journal` must be finished with `close`.
resource type Journal requires close = { out: stream.Writer<fs.File> }

impl Journal {
  fn add(self, line: String) -> Result<(), stream.Error | Cancelled> {
    self.out.write_string(f"{line}\n")
  }

  // `take self` marks a finishing method. The value is gone after it.
  fn close(take self) -> Result<(), stream.Error | Cancelled> {
    self.out.finish()
  }
}

// `take` at the parameter: the caller gives the journal away, and this
// function is now the one that must finish it.
fn seal(journal: take Journal) -> Result<(), stream.Error | Cancelled> {
  journal.add("sealed")?
  return journal.close()
}

pub fn main(io: Io, args: List<String>) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let today = Journal(io.fs.create("today.txt")?)
  // `defer` states the finishing call beside the line that acquires. It
  // runs when the block exits by reaching its end or by `return`.
  defer today.close()?
  // Passing a resource without `take` lends it: `today` is still owned.
  today.add("opened the shop")?

  let last_week = Journal(io.fs.create("last-week.txt")?)
  last_week.add("stock counted")?
  // `take` at the call too. The name `last_week` is dead after this line.
  seal(take last_week)?
  io.console.print(io.fs.read_string("last-week.txt")?.trim())?
  return Ok(())
}
```

```text title="agl run"
stock counted
sealed
```

## Notes

- A value whose type declares `requires` must be finished on every path
  that leaves normally. Leaving out the `defer` is
  `resource-value-not-finished`, from `agl check`.
- A name is dead once its value is finished or given away. Using
  `last_week` after `seal(take last_week)` is `resource-value-consumed`.
- A deferred call runs when its block exits normally: at its end, or by
  `return`, `break` or `continue`. It does not run when the block is left
  through `?` or a trap. The resource is then abandoned, and an abandoned
  writer closes without committing what it wrote.
- A resource cannot go in a `var`, a list or an ordinary record
  (`resource-storage-forbidden`). It lives in a `let` binding or in a
  field of another resource type, as `out` does in `Journal`.
- In Go this is `defer f.Close()`, which runs on every exit, a panic
  included, and whose returned error is dropped unless a closure keeps
  it. Go does not report a missing `Close`. In AGL the trailing `?` makes
  an `Err` from the deferred call the function's result.

More: [Values and resources](../language/resources.md).

Next: [Refinement types](refinement-types.md)
