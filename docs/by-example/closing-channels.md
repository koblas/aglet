# Closing channels

Closing a channel says that no more messages are coming. The receiver gets
what is left, then `None`, which ends a `while let` loop.

```rust title="AGL"
module app

import std.task

// The worker receives until the channel is closed and empty. `recv` then
// gives `None`, which ends the `while let` loop.
fn work(io: Io, jobs: Receiver<Int>) -> Result<List<String>, Cancelled> {
  var done: List<String> = []
  while let Some(job) = jobs.recv(io)? {
    done.push(f"received job {job}")
  }
  done.push("received all jobs")
  return Ok(done)
}

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let (tx, rx) = task.channel<Int>(io, capacity: 2)
  let report = io.group(fn(g) -> Result<List<String>, task.Closed | Cancelled> {
    let worker = g.spawn(fn(t) { work(t, rx) })
    for job in 1..=3 {
      tx.send(g.io, job)?
    }
    // Closing says that no more values are coming. Without it the worker
    // waits for a fourth job and never ends.
    tx.close(g.io)
    return Ok(worker.join()?)
  })?
  for line in report {
    io.console.print(line)?
  }

  // A closed channel stays closed: `recv` gives `None` at once, and
  // `send` gives `Err(Closed)`.
  let more = rx.recv(io)?
  io.console.print(f"more jobs: {more.is_some()}")?
  match tx.send(io, 4) {
    Ok(_) => io.console.print("sent job 4")?,
    Err(task.Closed) => io.console.print("job 4 refused")?,
    Err(Cancelled) => return Err(Cancelled),
  }
  return Ok(())
}
```

```text title="agl run"
received job 1
received job 2
received job 3
received all jobs
more jobs: false
job 4 refused
```

## Notes

- `while let Some(job) = jobs.recv(io)?` is the loop over a channel. The
  `?` handles cancellation, and `None` ends the loop.
- A channel also closes when its last `Sender` is gone. A `Sender` still
  bound anywhere, such as `tx` in `main`, keeps the channel open, so
  `close` is called when the sending is done.
- Messages sent before the close are not lost: `recv` drains them first.
- `send` on a closed channel returns `Err(Closed)`, a value of type
  `task.Closed`. That is why `main` names it in its error type.
- In Go `close(jobs)` closes a channel, `for j := range jobs` loops until
  it is closed, and `j, more := <-jobs` tests for it. A send on a closed
  Go channel panics; in AGL it is an `Err` the caller must handle.

More: [Concurrency](../language/concurrency.md).

Next: [Select](select.md)
