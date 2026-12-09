# Select

A channel carries messages from one task to another: `send` waits while it
is full and `recv` waits while it is empty. `select` waits on several
channel operations and makes exactly one of them, the first that can
complete.

A timer is a channel too. `clock.after(span)` returns a `Receiver` that gets
one message when the span has passed, so a timeout is one more arm and needs
no syntax of its own. Here `count_down` sends three words and then sleeps
for an hour. The loop in `main` prints each word, and stops when 200 ms pass
with none. `counter.cancel()` then ends the hour's sleep, and the group
returns.

```rust title="AGL"
module app

import std.task
import std.time

fn count_down(io: Io, out: Sender<String>) -> Result<(), task.Closed | Cancelled> {
  for word in ["three", "two", "one"] {
    io.clock.sleep(time.ms(20))?
    out.send(io, word)?
  }
  return io.clock.sleep(time.hours(1))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 1)
  return io.group(fn(g) -> Result<(), Cancelled> {
    let counter = g.spawn(fn(t) { count_down(t, tx) })
    var heard = "listening"
    while heard != "quiet" {
      g.io.console.print(heard)?
      heard = select {
        word = rx.recv(g.io) => word.or("closed"),
        _ = g.io.clock.after(time.ms(200)).recv(g.io) => "quiet",
      }?
    }
    counter.cancel()
    return g.io.console.print("quiet for 200 ms, stopping")
  })
}
```

```text title="agl run"
listening
three
two
one
quiet for 200 ms, stopping
```

`g.io` is the group's own `Io`, for the body to use. The timer is made in
the arm, so it is new each time round the loop: it measures the silence
since the last word. A `recv` arm binds an `Option`, which is `None` once
the channel is closed: `word.or("closed")` covers that.

## Change it

Change the second arm on line 23 to sleep instead of reading a timer,
`_ = g.io.clock.sleep(time.ms(200)) => "quiet",`, and run `agl check`:

<!-- agl: replace src/main.agl:23 `g.io.clock.after(time.ms(200)).recv(g.io)` with `g.io.clock.sleep(time.ms(200))` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:23:13-23:43: error[select-arm-invalid] a `select` arm must be a direct call to `recv` on a `Receiver` or `send` on a `Sender`
  docs: agl explain select-arm-invalid
```

An arm is a direct call to `recv` or `send` and nothing else: `select`
holds each of them back until it knows which one to make, and it cannot hold
back a sleep. You change line 23 back.

The full rules are in [Concurrency](../language/concurrency.md).

Next: [Where to go next](13-next.md)
