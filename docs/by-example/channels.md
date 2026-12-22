# Channels

A channel carries messages from one task to another. It has two ends, a
`Sender` and a `Receiver`, and a fixed capacity.

```rust title="AGL"
module app

import std.task

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  // A channel carries values of one type. `task.channel` gives its two
  // ends: a `Sender` and a `Receiver`.
  let (tx, rx) = task.channel<String>(io, capacity: 2)

  // Every channel has a capacity. With room for two, two sends finish
  // with no receiver waiting. A third would wait for a `recv`.
  tx.send(io, "buffered")?
  tx.send(io, "channel")?

  // `recv` gives the oldest message first, inside an `Option`.
  let first = rx.recv(io)?.or("nothing")
  let second = rx.recv(io)?.or("nothing")
  io.console.print(f"{first} {second}")?

  // The usual use is between tasks. A closure may capture `pings`: a
  // channel end is a handle, not a capability.
  let (pings, inbox) = task.channel<String>(io, capacity: 1)
  let heard = io.group(fn(g) -> Result<String, task.Closed | Cancelled> {
    let pinger = g.spawn(fn(t) { pings.send(t, "ping") })
    // `recv` waits here until the task has sent. Each call takes the
    // `Io` of the scope it runs in; `g.io` is the group's own.
    let message = inbox.recv(g.io)?.or("nothing")
    pinger.join()?
    return Ok(message)
  })?
  io.console.print(heard)?
  return Ok(())
}
```

```text title="agl run"
buffered channel
ping
```

## Notes

- `send` waits while the channel is full, and `recv` waits while it is
  empty. Both can be cancelled, so both return a `Result` and take `?`.
- `send` and `recv` take an `Io` as their first argument. That is how a
  wait on a channel follows the deadline and cancellation of its scope.
- `recv` returns an `Option`: `None` means the channel is closed and
  empty. [Closing channels](closing-channels.md) shows this.
- A message is plain data or a `Sender`. A message type that holds a
  function or a `Receiver` is `task-message-type-invalid`.
- In Go `make(chan string)` has no buffer, and a send waits until a
  receiver takes the value. AGL has no unbuffered channel: `capacity` is a
  `Positive`, so the smallest is 1. Go writes `ch <- v` and `<-ch`; AGL
  has no channel operators, only the two methods.

More: [Concurrency](../language/concurrency.md).

Next: [Closing channels](closing-channels.md)
