# 11. Concurrency

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Concurrency is structured. Every task belongs to a group, and a group does not return until all of its tasks have finished.

```text
// Io, TaskScope and every capability type. C is the type of self
fn group<T>(self, body: fn(Group<C>) -> T) -> T
fn within<T>(self, limit: time.Duration, body: fn(C) -> T) -> Timed<T>
fn shielded<T>(self, limit: time.Duration, body: fn(C) -> T) -> Timed<T>
fn isolate<T>(self, body: fn(C) -> T) -> Result<T, Trap>
fn checkpoint(self) -> Result<(), Cancelled>

// Io
fn now(self) -> time.Instant
fn elapsed(self) -> time.Duration            // since the program or test began

pub type Timed<T> =
  | Finished(value: T)
  | TimedOut

// Group<C>
fn spawn<T>(self, body: fn(C) -> T) -> Task<T>
fn lines<S: stream.Source>(self, source: take stream.Reader<S>) -> Receiver<Result<String, stream.Error>>
fn chunks<S: stream.Source>(self, source: take stream.Reader<S>; max: Positive)
  -> Receiver<Result<Bytes, stream.Error>>

// Task<T>
fn join(take self) -> T
fn cancel(take self)

// std.task
pub fn channel<T>(io: C; capacity: Positive) -> (Sender<T>, Receiver<T>)
pub fn locked<T>(io: C, value: T) -> Locked<T>
pub fn each<A, T>(io: C, items: List<A>, body: fn(C, A) -> T; limit: Positive) -> List<T>
pub type Closed = | Closed

// Sender<T>
fn send(self, io: C, message: T) -> Result<(), Closed | Cancelled>
fn close(self, io: C)

// Receiver<T>
fn recv(self, io: C) -> Result<Option<T>, Cancelled>   // None once closed and drained

// Locked<T>
fn with<R>(self, io: C, body: fn(mut T) -> R) -> Result<R, Cancelled>
fn read(self, io: C) -> Result<T, Cancelled>
```

In these listings and in section 13, `C` stands for the type of the capability the caller passes: `Io`, `TaskScope` or a capability type (section 8). It is read from that argument. It is not a type parameter, so a call never writes it, as in `task.channel<Int>(io, capacity: 4)`. Only the standard library can declare such a function. A function that takes a group names its type, as in `g: Group<Io>`; this is the one place a capability type is a type argument.

**Groups.**

1. `io.group(body)` opens a group and runs `body(g)` in the current task.
2. `g.spawn(f)` starts a task that runs `f(t)`. `t` `has the type of the capability that opened the group, and is` inside the group's scope.
3. `task.join()` waits for the task and returns its function's result. It never fails: a task's function always runs to its end, so there is always a result. If the waiting scope is cancelled first, `join` sets the task's cancellation flag and keeps waiting. The task's own blocking operations then return `Err(Cancelled)`, and that arrives inside the result. Cancellation is reported only by the operation that was interrupted, so no second `Cancelled` is wrapped around a task's result. To wait for a limited time, join inside `io.within`, whose literal may capture the task: `io.within(limit, fn(w) { t.join() })`. At the deadline the task is cancelled, `join` keeps waiting until it stops, and `within` yields `TimedOut`. `task.cancel()` asks the task to stop and returns at once: it sets the task's cancellation flag and does not wait. The task's group still waits for it before the group returns.
4. When `body` returns, every task not yet joined is cancelled. The group waits for all tasks, then returns the body's value.
5. When a task traps, the group is cancelled and waits, and the trap continues in the opener (section 9).

`task.each` is the form for a fan-out whose size is known only at run time. It runs `body` once per item with at most `limit` in flight, and returns the results in input order.

**Cancellation and deadlines.**

- Scopes form a tree. `main` holds the root. `group`, `spawn`, `within` and `isolate` each open a child scope, and so does shielded.
- Cancelling a scope cancels its descendants. A deadline is a cancellation scheduled on the clock, and a child's deadline is never later than its parent's.
- Cancellation is cooperative. It sets a flag, and from then on every blocking operation in the scope except join, which keeps waiting, returns `Err(Cancelled)`. Pure code is not interrupted; a long computation calls `io.checkpoint()?`.
- `io.within(limit, body)` runs `body(inner)` in the current task with a deadline `limit` from now. If `body` returns first, the result is `Finished(value)`. If the deadline passes first, the scope is cancelled, `within` waits for `body` to return, discards its value and yields `TimedOut`.
- `io.shielded(limit, body)` runs `body(inner)` in a scope that the surrounding cancellation does not reach, with a deadline `limit` from now so that it cannot hang. It is for cleanup that must do I/O after a failure (section 10), and it yields `TimedOut` if the deadline passes. Its deadline is its own: a shielded scope is the one exception to the rules that cancelling a scope cancels its descendants and that a child's deadline is never later than its parent's.

**Channels.** A channel is bounded and first-in, first-out. Copies of a handle name the same channel, so it can have many senders and many receivers.

- `send` waits while the buffer is full. `recv` waits while it is empty.
- A channel closes when `close` is called or the last `Sender` is released. `recv` then drains the buffer, and after that returns `Ok(None)`.
- `send` returns `Err(Closed)` on a closed channel, or when the last `Receiver` is gone.
- Loop over a channel with `while let Some(message) = inbox.recv(io)? { ... }` (section 7).
- There are no unbounded channels. To wait on several channels at once, use `select`.

**Select.** Channels are part of the language: `Sender` and `Receiver` are prelude types that the compiler knows, and `select` waits on several channel operations and makes exactly one of them.

```text
pub fn main(io: Io, args: List<String>) -> Result<(), net.Error | stream.Error | Cancelled> {
  io.group(fn(g) -> Result<(), net.Error | stream.Error | Cancelled> {
    let alpha_conn = g.io.net.connect(host: "alpha.example.com", port: 7000)?
    let beta_conn = g.io.net.connect(host: "beta.example.com", port: 7000)?
    let alpha = g.lines(take alpha_conn.reader())
    let beta = g.lines(take beta_conn.reader())
    var alpha_open = true
    var beta_open = true

    while alpha_open || beta_open {
      select {
        line = alpha.recv(g.io) if alpha_open => { alpha_open = show(g.io.console, "alpha", line)? },
        line = beta.recv(g.io) if beta_open => { beta_open = show(g.io.console, "beta", line)? },
        _ = g.io.clock.after(time.seconds(30)).recv(g.io) => { return gave_up(g.io.console) },
      }?
    }
    return Ok(())
  })
}

fn show(out: Console, name: String, item: Option<Result<String, stream.Error>>)
  -> Result<Bool, stream.Error | Cancelled> {
  guard let Some(line) = item else { return Ok(false) }   // that server closed
  let text = line?
  out.print(f"{name}: {text}")?
  return Ok(true)
}

fn gave_up(out: Console) -> Result<(), Cancelled> {
  out.print("idle for 30s, giving up")
}
```

The program prints lines from two servers, carries on with one when the other closes, and gives up after 30 seconds of silence. When the timer arm returns, the group cancels both reading tasks and waits for them.

1. **One rule.** A `select` makes exactly one of the calls written in its arms: the first that can complete. That call behaves exactly as it would on its own, and the others are not made. This holds because a channel operation is atomic: a message moves whole or not at all.
2. **An arm is a channel operation.** The expression of an arm must end in a direct call to `recv` on a `Receiver` or `send` on a `Sender` (select-arm-invalid). A helper function that calls `recv` inside it does not qualify. No function carries a property saying it may be selected on; the rule is about two operations on two built-in types.
3. **What runs on entry.** For each arm the guard is evaluated first. If it is true, the rest of the arm's expression is evaluated, top to bottom: the channel, the capability, and the message of a `send`. Only the final `recv` or `send` is held back as the candidate.
4. **A false guard skips the whole arm**, including its channel expression. A closed channel is always ready, so a loop uses a guard to stop listening to a source that has ended. A guard must be pure: it names no second-class value and no resource (select-guard-not-pure).
5. **Binding.** A `recv` arm binds an `Option<T>`, which is `None` when the channel is closed and drained. A `send` arm binds a `Result<(), Closed>`, which is `Err(Closed)` when the channel is closed or its last `Receiver` is gone. The message of a `send` arm must not hold a resource, because an arm that is not chosen would have to give it back. This is the rule for any message (resource-storage-forbidden).
6. **Several ready.** One is chosen at random. Under simulation the choice is drawn from the test's seed, so a run is repeatable and `agl test --explore` covers the orderings.
7. **`else`.** An `else` arm runs when every other arm is off. It is required when every arm has a guard, and it is an error otherwise, because it could never run (select-else-missing, select-else-unreachable). A `select` must have at least one arm that is a channel operation (select-channel-arm-missing).
8. **Type.** All bodies have one type `T`. The expression has type `Result<T, Cancelled>`, and it is `Err(Cancelled)` when the scope is cancelled during the wait; no arm runs.

An arm is not compiled as a call. The whole `select` becomes one request to the runtime: these channels, and what is wanted from each; do exactly one. If none is ready, the task is registered as a waiter on all of them, and the first that can proceed wakes it and withdraws the other registrations.

**Timers are channels.** `io.clock.after(span)` returns a `Receiver<time.Instant>` that gets one message when the span has passed, so a timeout is an ordinary arm. Where the timer is made decides its meaning. Made in the arm, it is new each time the `select` runs, which gives an idle timeout. Made once before a loop, it gives an overall deadline.

**Blocking I/O goes behind a channel.** A read is not an arm. `g.lines(reader)` and `g.chunks(reader, max: n)` take a reader and start a task in the group that reads from it and sends each item. The channel closes at the end of input, or after an `Err` has been sent, and it holds one item, as the channel of `clock.after` does, so a slow consumer slows the reader. The group cancels the task and waits for it when the group ends. An item the task holds at that moment is lost.

There is no `default` arm, because it would make `select` a poll. There is no timeout syntax and there are no arrow operators. The arms are the ones written, so waiting on a list of connections stays with one task for each.

A `break` or `continue` in an arm must name its loop (section 7).

**Shared state.** `cell.with(io, fn(mut state) { ... })` runs the body with exclusive access. The body receives no capability, so it cannot block and cannot take a second lock; lock-order deadlock is impossible. `read` returns a copy. The runtime never locks user data: values are copied on write, storage shared between tasks is counted atomically, and the only lock on user data is a `Locked` cell's `with`, written as an explicit call. The runtime's own structures (run queues, channels, timers, the allocator) may lock internally, always in one fixed order.

**One look, one change.** Each `with` and each `read` is atomic; two of them are not. These rules look at one function or closure body at a time, and only at a cell that other tasks may hold. A cell made in the same body, or bound there to a call’s result, is not judged.

- A change must not rest on an earlier look at the same cell (task-locked-value-stale). A look is a `read`, or a `with` that changes nothing. A later `with` that changes the cell rests on it when it writes a value made from the look and not from what the cell holds now, or when a branch or an early exit that the look decided leads to it. It does not rest on the look when it tests the cell again before it changes it, when its result is used and is made from the cell, as with `q.pop()`, or when the look was at another part of the value. Work that follows such a `with` rests on that `with`, not on the earlier look, so a claim can be released after its work.
- A `read` must not follow a `with` that changed the same part of the same cell when nothing between them can wait (task-locked-read-split). The `with` returns the value instead. Any call that takes a capability, a task or a resource can wait, except `with`, `read`, the methods of `Log` and `Clock.now`.

**A trap inside `with`.** The lock is released, and the cell keeps the value as the body left it. Later calls succeed and see that value. There is no poisoned state and no error for it: `with` and `read` fail only with `Cancelled`. An earlier draft marked the cell poisoned for good, so that every later call returned an error. The user removed that on 17 December 2026 as an undue burden on every caller: one that needs to deal with a failed change handles it at an `isolate` and raises the trap again (section 9).

A body that must not leave a change half made builds the new value and assigns it last. Values have no second name, so a trap before the assignment leaves the cell untouched:

```text
accounts.with(io, fn(mut book) {
  let next = transfer(book, order)     // a trap here leaves book as it was
  book = next
})?
```

A body cannot call `isolate`, because it has no capability. A caller that wants to repair a cell after a trap puts the `isolate` around the `with`, repairs with a second `with`, and then calls `trap.raise()`.

**Scheduling.** A task runs until it reaches a blocking operation: a channel operation other than `close`, `join`, a contended `with`, a sleep, a select, any I/O, or `checkpoint`. These are the only switch points. In a compiled build under the real `Io`, a loop in code that cannot block also checks, once per strip of iterations, whether another task is waiting for its worker, and if so yields the thread. The runtime decides this once a task, or a chain of channel hand-offs, has held its worker for a whole time slice while another task is ready for that worker. Code that cannot block touches no shared state, so the yield is not observable and is not a switch point; under simulation it does nothing, and cancellation still does not interrupt it.

| Runtime | Behavior |
| --- | --- |
| Real | May run tasks on several threads. Order between tasks is not defined |
| Simulated | One thread. At each switch point the next ready task is picked by a generator seeded from `seed`. The virtual clock moves on its own only when no task is ready, and then jumps to the earliest timer. `testing.advance` also moves it, forward only: a negative span traps with `Contract` |

Under simulation the same program and seed give the same schedule and the same result. If no task is ready and no timer is pending, the test fails with a deadlock report that lists what each task is waiting for. `agl test --explore n` reruns each test under `n` further seeds. A second world from `t.simulated(seed: n)` has its own file system, hosts, environment, console, log, stand-ins and `Rand`, seeded from `n`, and shares the test's clock. No task runs in it, so nothing it does depends on the scheduler or on `--seed`.

**Data parallelism.** `xs.par_map(f)` takes a pure function, so the runtime may evaluate it in parallel. Its result equals `xs.map(f)`.

**Services.** The service and supervisor forms in the brief's section 10 are library code over these primitives, in `std.service`. Their interface is provisional until Phase 4.
