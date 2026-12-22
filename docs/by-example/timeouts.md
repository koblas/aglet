# Timeouts

A timeout bounds how long a program waits. `io.within` puts a deadline on
any block of code, and a timer arm puts one on a single `select`.

```rust title="AGL"
module app

import std.task
import std.time

// Stands for a slow call to another service.
fn fetch(io: Io, ms: Int) -> Result<String, Cancelled> {
  io.clock.sleep(time.ms(ms))?
  return Ok(f"result after {ms} ms")
}

// `io.within` runs its body with a deadline. The body gets `inner`, an
// `Io` that carries the deadline, so every wait made through it can stop.
fn bounded(io: Io, ms: Int) -> Result<String, Cancelled> {
  match io.within(time.ms(100), fn(inner) { fetch(inner, ms) }) {
    Finished(result) => result,
    // At the deadline the body's sleep returns `Err(Cancelled)`, the
    // body ends, and `within` gives `TimedOut`.
    TimedOut => Ok("timed out"),
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(bounded(io, 20)?)?
  io.console.print(bounded(io, 2000)?)?

  // A timer is a channel: `clock.after` gives a `Receiver` that gets one
  // message when the span has passed. A timeout on a `recv` is one more
  // `select` arm. Nothing is sent on `inbox`, so the timer arm is taken.
  let (outbox, inbox) = task.channel<String>(io, capacity: 1)
  let heard = select {
    word = inbox.recv(io) => word.or("closed"),
    _ = io.clock.after(time.ms(50)).recv(io) => "nothing in 50 ms",
  }?
  outbox.close(io)
  io.console.print(heard)?
  return Ok(())
}
```

```text title="agl run"
result after 20 ms
timed out
nothing in 50 ms
```

## Notes

- `io.within` returns a `Timed<T>`: `Finished(value)` or `TimedOut`. A
  `match` on it must cover both.
- The deadline travels with `inner`. The body cannot use the outer `io`:
  capturing it is `closure-capability-capture-forbidden`.
- Cancellation is cooperative. At the deadline each blocking call in the
  body returns `Err(Cancelled)`, and `within` waits for the body to
  return. The 2000 ms sleep above ends at 100 ms.
- A timer made inside the arm is new each time the `select` runs. Made
  once before a loop, it is a deadline for the whole loop.
- In Go a timeout on one receive is `case <-time.After(d):`, and a
  deadline for a whole call is a `context.WithTimeout` that each callee
  checks by convention. AGL's timer arm is the same idea as `time.After`.
  The deadline needs no extra parameter: it rides on the `Io` that every
  blocking call already takes.

More: [Concurrency](../language/concurrency.md).

Next: [Worker pools](worker-pools.md)
