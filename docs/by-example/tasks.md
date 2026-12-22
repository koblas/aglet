# Tasks

A task is a function running at the same time as its caller. Every task
belongs to a group, and the group does not return until all of its tasks
have ended.

```rust title="AGL"
module app

import std.time

// A function that waits is a plain function that takes an `Io`. Nothing
// in it says whether it runs in a task.
fn brew(io: Io, drink: String, ms: Int) -> Result<String, Cancelled> {
  io.clock.sleep(time.ms(ms))?
  io.console.print(f"{drink} ready")?
  return Ok(drink)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // Called directly, `brew` runs in the current task.
  let first = brew(io, "water", 10)?

  // A group owns its tasks: `io.group` returns only when all have ended.
  let drinks = io.group(fn(g) -> Result<List<String>, Cancelled> {
    // `g.spawn` starts a task and hands it an `Io` of its own, here `t`.
    let tea = g.spawn(fn(t) { brew(t, "tea", 300) })
    let coffee = g.spawn(fn(t) { brew(t, "coffee", 50) })
    // `join` waits for one task and gives its function's result. The
    // order of the joins, not of the finishes, orders the list.
    return Ok([tea.join()?, coffee.join()?])
  })?

  // Both tasks waited at the same time, so coffee was ready first.
  io.console.print(f"served: {first}")?
  for drink in drinks {
    io.console.print(f"served: {drink}")?
  }
  return Ok(())
}
```

```text title="agl run"
water ready
coffee ready
tea ready
served: water
served: tea
served: coffee
```

## Notes

- A task starts only inside a group, so it cannot outlive the function
  that started it. When the group's body returns, tasks not yet joined are
  cancelled, and the group waits for them.
- A spawned task must be bound with `let` and then joined or cancelled.
  `g.spawn(…)` as a statement is `call-value-unused`.
- A task cannot go in a list, a field or a `var`
  (`capability-storage-forbidden`). For a number of tasks known only at
  run time, see [Worker pools](worker-pools.md).
- There is no `async` and no `await` (`foreign-async-await`). A call that
  waits is an ordinary call that passes an `Io`.
- In Go `go brew(...)` starts a goroutine that nothing owns, and a
  `sync.WaitGroup` or a channel is added by hand to wait for it. AGL has no
  `go` statement: the group does the waiting, and `join` carries the
  result back. The cost is that work cannot be started and left running
  past its group.

More: [Concurrency](../language/concurrency.md).

Next: [Channels](channels.md)
