# Select

`select` waits on several channel operations and makes exactly one of
them: the first that can complete.

```rust title="AGL"
module app

import std.task
import std.time

// Sends one message after a pause.
fn reply(io: Io, out: Sender<String>; after: Int) -> Result<(), task.Closed | Cancelled> {
  io.clock.sleep(time.ms(after))?
  return out.send(io, f"reply after {after} ms")
}

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let (fast_tx, fast) = task.channel<String>(io, capacity: 1)
  let (slow_tx, slow) = task.channel<String>(io, capacity: 1)
  return io.group(fn(g) -> Result<(), task.Closed | Cancelled> {
    let quick = g.spawn(fn(t) { reply(t, fast_tx, after: 50) })
    let late = g.spawn(fn(t) { reply(t, slow_tx, after: 150) })
    // Each pass waits on both channels and takes whichever message
    // arrives first. Only the chosen arm's `recv` is made.
    for _ in 0..<2 {
      // A `recv` arm binds an `Option`: `None` means the channel closed.
      let heard = select {
        word = fast.recv(g.io) => word.or("fast is closed"),
        word = slow.recv(g.io) => word.or("slow is closed"),
      }?
      g.io.console.print(f"received {heard}")?
    }
    quick.join()?
    late.join()?
    return Ok(())
  })
}
```

```text title="agl run"
received reply after 50 ms
received reply after 150 ms
```

A Go `select` with a `default` case does not wait. AGL has no such arm, and
the nearest spelling is rejected:

```rust title="AGL, rejected"
module app

pub fn poll(io: Io, inbox: Receiver<String>) -> Result<String, Cancelled> {
  select {
    word = inbox.recv(io) => word.or("closed"),
    else => "nothing yet",
  }
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:6:5-6:9: error[select-else-unreachable] this `else` arm can never run: an arm without a guard is always on
  docs: agl explain select-else-unreachable
```

An `else` arm runs only when every other arm is switched off by a guard,
`if cond`. To stop waiting after a time, add a timer arm:
[Timeouts](timeouts.md) shows one.

## Notes

- An arm is a direct call to `recv` on a `Receiver` or `send` on a
  `Sender`. Anything else, a helper function or a `sleep`, is
  `select-arm-invalid`.
- Every arm's body has the same type. The whole `select` is a
  `Result<T, Cancelled>`, so it takes `?`.
- When several arms are ready, one is chosen at random. A closed channel
  is always ready, with `None`.
- In Go the form is `select { case msg := <-fast: … }`, and a `default`
  case turns it into a poll. AGL writes each arm as `name = call => body`,
  uses `select` as a value, and leaves the poll out: a `select` always
  waits for an arm.

More: [Concurrency](../language/concurrency.md).

Next: [Timeouts](timeouts.md)
