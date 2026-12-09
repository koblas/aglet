# Tasks

A task is a function that runs while its caller carries on. You start one
with `g.spawn` inside the body of `io.group`, and `join` waits for it and
returns its result. The group does not return until every task in it has
finished, so a task cannot outlive the function that started it.

There is no `async` and no `await`. A function that waits is a plain
function that takes a capability: `brew` takes a `Clock` and sleeps. `main`
calls it directly, and the two tasks call it the same way, each with the
clock of the `Io` it was given, here named `t`. The two tasks overlap: the
300 ms wait and the 200 ms wait run at the same time.

```rust title="AGL"
module app

import std.time

fn brew(clock: Clock, drink: String; ms: Int) -> Result<String, Cancelled> {
  clock.sleep(time.ms(ms))?
  return Ok(f"{drink}, {ms} ms")
}

fn order(io: Io) -> Result<List<String>, Cancelled> {
  io.group(fn(g) -> Result<List<String>, Cancelled> {
    let tea = g.spawn(fn(t) { brew(t.clock, "tea", ms: 300) })
    let coffee = g.spawn(fn(t) { brew(t.clock, "coffee", ms: 200) })
    return Ok([tea.join()?, coffee.join()?])
  })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(brew(io.clock, "water", ms: 10)?)?
  for line in order(io)? {
    io.console.print(line)?
  }
  return Ok(())
}
```

```text title="agl run"
water, 10 ms
tea, 300 ms
coffee, 200 ms
```

The results come back in the order of the `join` calls, not the order the
tasks finished in: `coffee` was ready 100 ms before `tea`.

## Change it

Change line 12 to call `brew(io.clock, "tea", ms: 300)`, with the `io` of
`order` in place of the task's own `t`, and run `agl check`:

<!-- agl: replace src/main.agl:12 `t.clock` with `io.clock` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:12:36-12:38: error[closure-capability-capture-forbidden] this closure captures `io`, a capability (`Io`): a closure that needs it takes it as a parameter
  related 11:12-11:14: the closure
  docs: agl explain closure-capability-capture-forbidden
```

A closure cannot capture a capability, so a task reaches the world only
through the `Io` that `spawn` hands it. That `Io` belongs to the group:
when the group is cancelled, every wait made through it ends. You change
line 12 back.

The full rules are in [Concurrency](../language/concurrency.md).

Next: [Select](12-select.md)
