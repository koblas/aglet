# Concurrency

Concurrency is structured: every task belongs to a group, and a group does
not return until all of its tasks have finished. Deadlines and cancellation
travel with the `Io` that every blocking call takes, so any wait can be
stopped. In a test, tasks run on a seeded scheduler and a virtual clock, so a
concurrent test gives the same result on every run.

## The problem

A Go `go` statement starts work that nothing owns: the function that started
it can return while it runs, and a goroutine blocked on a channel no one
reads stays for the life of the process. A Rust `tokio::spawn` detaches in
the same way unless the handle is kept and awaited. Stopping work early is by
convention in both: a `context.Context` each function must remember to check,
or a future that is dropped at whichever `.await` it had reached. A test of
two threads depends on the machine's scheduler, so a failing interleaving may
not come back.

AGL makes the owner a matter of syntax: a task is started inside a group's
body and cannot outlive it. The cost is that there is no way to start work
and walk away. A task that must outlive a request belongs to a group opened
higher up, and its handle cannot be stored in a list or a field.

## A blocking call is a plain call

AGL has one kind of function. A function that waits is declared with `fn`
and called with an ordinary call. What marks it is a parameter: an `Io`, or
a capability narrowed from it, such as a `Clock`. The same function runs in
the caller's task or in a new one, and nothing in it changes.

```rust title="AGL"
module app

import std.time

fn load(io: Io, name: String) -> Result<String, Cancelled> {
  io.clock.sleep(time.ms(20))?
  return Ok(f"{name}: loaded")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(load(io, "called directly")?)?
  let in_task = io.group(fn(g) {
    let job = g.spawn(fn(t) { load(t, "called in a task") })
    return job.join()
  })
  io.console.print(in_task?)?
  return Ok(())
}
```

```text title="agl run"
called directly: loaded
called in a task: loaded
```

In JavaScript, Python, C# and Rust an `async` function is a second kind of
function: only another `async` function can `await` it. In Go any function
can block, and no signature says which do. AGL has one kind, and the parameter list says
whether it can wait: a function with no capability, task or resource
parameter cannot block, because every operation that blocks is a method of
one of those or takes one.

Tasks, groups, channels and `select` are part of the language and `std`, so
a program does not choose a runtime, and two libraries cannot disagree about
one. A timer is a channel, and deadlines and cancellation travel with the
`Io`, so every wait made through it can be stopped.

The cost is the parameter. Every function that waits carries an `Io` or a
narrower capability, and so does each of its callers up to `main`. Making a
pure function wait changes its signature and every call on the path to it,
as adding `async` does in Rust: what AGL saves is the second kind of
function, not the edit. A function that only uses channels, locks or groups
takes a `TaskScope`, and its caller passes `io.scope`: it can wait, and it
reaches nothing outside the program.
[Capabilities](capabilities.md) covers how a capability is passed and
narrowed.

The keywords are rejected by name:

```rust title="AGL, rejected"
module app

async fn load(n: Int) -> Int {
  n
}

async fn twice(n: Int) -> Int {
  let got = await load(n)
  return got * 2
}
```

```text title="agl check"
src/main.agl:3:1-3:6: error[foreign-async-await] there is no `async` or `await`: call the function and pass it `Io`
  docs: agl explain foreign-async-await
```

Remove each `async` and `await`, and give a function that waits an `Io`
parameter. `agl check` reports the first one only: the `async` on line 7 and
the `await` on line 8 are reported in turn as each one before is removed.
Two spellings get another diagnostic: the table under
[Coming from another language](#coming-from-another-language) lists them.

## The form

```rust title="AGL"
module app

import std.time

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(n))?
  return Ok(n)
}

pub fn both(io: Io) -> Result<Int, Cancelled> {
  io.group(fn(g) -> Result<Int, Cancelled> {
    let a = g.spawn(fn(t) { pause(t, 30) })
    let b = g.spawn(fn(t) { pause(t, 40) })
    return Ok(a.join()? + b.join()?)
  })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{both(io)?}")?
  return Ok(())
}
```

```text title="agl run"
70
```

`io.group` opens a group and runs its body in the current task. `g.spawn`
starts a task and passes it its own `Io`, here named `t`. `join` waits for a
task and returns its function's result. There is no `async` and no `await`: a
call that waits is an ordinary call that takes an `Io`.

The two pauses overlap. A test shows it exactly, because the clock in a test
is virtual:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.time

fn test_both_pauses_overlap(t: Test) -> Result<(), Cancelled> {
  t.equal(both(t.io)?, want: 70)
  t.equal(t.io.elapsed(), want: time.ms(40))
  return Ok(())
}
```

```text title="agl test"
ok    app.test_both_pauses_overlap

1 test: 1 passed, 0 failed
```

## Groups and tasks

1. `io.group(body)` runs `body(g)` in the current task and returns its
   value.
2. `g.spawn(f)` starts a task that runs `f(t)`, where `t` is an `Io` inside
   the group's scope. `g.io` is the group's own `Io`, for the body to use.
   A function that takes the group names its type `Group<Io>`. A group
   opened through a [capability type](capabilities.md#capability-types) hands
   on that type instead, as in `Group<ImportIo>`.
3. `task.join()` waits and returns the function's result. It never fails
   itself: a cancellation arrives inside the result, from the operation that
   was interrupted.
4. `task.cancel()` asks the task to stop and returns at once.
5. When the body returns, every task not yet joined is cancelled. The group
   waits for all of them, then returns.
6. When a task traps, the group is cancelled and waits, and the trap
   continues in the task that opened the group.

A `Task` is second-class, as a capability is: it may be a `let` binding or
an argument, and not an element of a list, a field or a `var`. A fan-out
whose size is known only at run time uses `task.each`, which runs one task
per item with at most `limit` at once and returns the results in input
order.

```rust title="AGL"
module app

import std.task
import std.time

fn measure(io: Io, word: String) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(word.len()))?
  return Ok(word.len())
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let words = ["structured", "tasks", "end"]
  let sizes = task.each(io, words, fn(t, word) { measure(t, word) }, limit: 2)
  for size in sizes {
    io.console.print(f"{size?}")?
  }
  return Ok(())
}
```

```text title="agl run"
10
5
3
```

## Cancellation and deadlines

Scopes form a tree. `main` holds the root, and `group`, `spawn`, `within`,
`isolate` and `shielded` each open a child. Cancelling a scope cancels its
descendants. A deadline is a cancellation scheduled on the clock.

Cancellation is cooperative. It sets a flag, and from then on every blocking
operation in the scope returns `Err(Cancelled)`. Pure code is not
interrupted: a long computation calls `io.checkpoint()?`.

| Call | Runs the body | Result |
| --- | --- | --- |
| `io.within(limit, fn(inner) { … })` | With a deadline `limit` from now | `Finished(value)`, or `TimedOut` after the body has been cancelled and has returned |
| `io.shielded(limit, fn(inner) { … })` | In a scope the surrounding cancellation does not reach, with its own deadline | `Finished(value)` or `TimedOut` |
| `io.isolate(fn(inner) { … })` | In a scope that stops a trap | `Ok(value)` or `Err(trap)` |

```rust title="AGL"
module app

import std.time

fn nap(io: Io, span: time.Duration) -> String {
  match io.clock.sleep(span) {
    Ok(_) => "slept",
    Err(Cancelled) => "cancelled",
  }
}

fn give_up_early(io: Io) -> String {
  match io.within(time.ms(10), fn(inner) { nap(inner, time.hours(1)) }) {
    Finished(how) => how,
    TimedOut => "timed out",
  }
}

fn leave_one_behind(io: Io) -> String {
  io.group(fn(g) {
    let slow = g.spawn(fn(t) { nap(t, time.hours(1)) })
    let fast = g.spawn(fn(t) { nap(t, time.ms(5)) })
    let first = fast.join()
    slow.cancel()
    return first
  })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(give_up_early(io))?
  io.console.print(leave_one_behind(io))?
  io.console.print(f"under a second: {io.elapsed() < time.seconds(1)}")?
  return Ok(())
}
```

```text title="agl run"
timed out
slept
under a second: true
```

`give_up_early` cancels a one-hour sleep after 10 ms. The body returns
`"cancelled"`, and `within` discards that value and yields `TimedOut`. In
`leave_one_behind` the fast task finishes, `slow.cancel()` ends the slow
task's sleep, and the group returns once both have ended. The last line
shows that no hour passed.

`io.shielded` is for cleanup that must do I/O although its scope is already
cancelled: see [Values and resources](resources.md).

## Channels

A channel is bounded and first-in, first-out. `task.channel<T>(io, capacity:
n)` returns a `Sender<T>` and a `Receiver<T>`. Both are handles: they copy
freely, and copies name the same channel, so a channel can have many senders
and many receivers.

```rust title="AGL"
module app

import std.task

fn count_letters(io: Io, inbox: Receiver<String>) -> Result<Int, Cancelled> {
  var n = 0
  while let Some(word) = inbox.recv(io)? {
    n = n + word.len()
  }
  return Ok(n)
}

fn letters(io: Io, words: List<String>) -> Result<Int, task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 2)
  return io.group(fn(g) -> Result<Int, task.Closed | Cancelled> {
    let counter = g.spawn(fn(t) { count_letters(t, rx) })
    for word in words {
      tx.send(g.io, word)?
    }
    tx.close(g.io)
    return Ok(counter.join()?)
  })
}

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let total = letters(io, ["bounded", "first", "in", "first", "out"])?
  io.console.print(f"{total}")?
  return Ok(())
}
```

```text title="agl run"
22
```

- `send` waits while the buffer is full, and `recv` waits while it is empty.
  Each takes the `Io` of the scope it runs in, or its `TaskScope`, so each
  wait follows that scope's deadline and cancellation.
- A channel closes when `close` is called or its last `Sender` is released.
  `recv` then drains the buffer and after that returns `Ok(None)`, which ends
  a `while let` loop.
- `send` returns `Err(Closed)` on a closed channel, or when the last
  `Receiver` is gone.
- There are no unbounded channels.

## `select`

`select` waits on several channel operations and makes exactly one of them:
the first that can complete. The others are not made.

```rust title="AGL"
module app

import std.task
import std.time

fn next_or_idle(io: Io, inbox: Receiver<String>) -> Result<String, Cancelled> {
  select {
    word = inbox.recv(io) => word.or("closed"),
    _ = io.clock.after(time.ms(20)).recv(io) => "idle",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 1)
  io.console.print(next_or_idle(io, rx)?)?
  tx.send(io, "ready")?
  io.console.print(next_or_idle(io, rx)?)?
  tx.close(io)
  io.console.print(next_or_idle(io, rx)?)?
  return Ok(())
}
```

```text title="agl run"
idle
ready
closed
```

| Part | Rule |
| --- | --- |
| An arm | Ends in a direct call to `recv` on a `Receiver` or `send` on a `Sender` |
| The binding | A `recv` arm binds an `Option<T>`, `None` when the channel is closed and drained. A `send` arm binds a `Result<(), Closed>` |
| A guard, `if cond` | A false guard skips the whole arm. A guard is pure |
| `else` | Runs when every guard is false. It is required when every arm has a guard, and an error otherwise |
| Several arms ready | One is chosen at random; in a test, from the test's seed |
| The type | `Result<T, Cancelled>`, where `T` is the one type of every arm's body |

A timer is a channel: `io.clock.after(span)` returns a `Receiver` that gets
one message when the span has passed, so a timeout is an ordinary arm. Made
in the arm, as above, the timer is new each time the `select` runs, which
gives an idle timeout. Made once before a loop, it gives an overall
deadline.

There is no `default` arm, because it would make `select` a poll. A closed
channel is always ready, so a loop uses a guard to stop listening to a source
that has ended.

## Shared state

`task.locked(io, value)` returns a `Locked<T>`, a handle to one shared
value. `cell.with(io, fn(mut state) { … })` runs the body with exclusive
access, and `cell.read(io)` returns a copy.

```rust title="AGL"
module app

import std.task

fn count_up(io: Io) -> Result<Int, Cancelled> {
  let hits = task.locked(io, 0)
  io.group(fn(g) -> Result<(), Cancelled> {
    let a = g.spawn(fn(t) {
      hits.with(t, fn(mut n) { n = n + 1 })
    })
    let b = g.spawn(fn(t) {
      hits.with(t, fn(mut n) { n = n + 1 })
    })
    a.join()?
    b.join()?
    return Ok(())
  })?
  return hits.read(io)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{count_up(io)?}")?
  return Ok(())
}
```

```text title="agl run"
2
```

The body of `with` receives no capability, so it cannot block and cannot
take a second lock: a deadlock from lock order cannot be written.

A trap in the body releases the lock and leaves the value as the body left it:
later calls succeed, and a change made before the trap stays. A caller that
must not leave a half-made change catches the trap with `io.isolate`, repairs
the value and calls `trap.raise()`, which continues the trap with the kind,
message, location and trace it had:

```rust title="AGL"
module app

import std.task

fn append(io: Io, log: task.Locked<List<Int>>, entry: Int) -> Result<(), Cancelled> {
  let outcome = io.isolate(fn(inner) {
    log.with(inner, fn(mut entries) {
      entries.push(entry)
      assert entry > 0, "an entry is positive"
    })
  })
  return match outcome {
    Ok(done) => done,
    Err(trap) => {
      log.with(io, fn(mut entries) { let _ = entries.pop() })?
      trap.raise()
    },
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let log = task.locked(io, [7])
  append(io, log, 8)?
  match io.isolate(fn(inner) { append(inner, log, -1) }) {
    Ok(done) => done?,
    Err(trap) => io.console.print(f"{trap.location}: {trap.message}")?,
  }
  io.console.print(f"{log.read(io)?.len()} entries")?
  return Ok(())
}
```

```text title="agl run"
src/main.agl:9:7: an entry is positive
2 entries
```

A body that builds the new value first and assigns it last needs no repair:
a trap before the assignment leaves the old value.

## The seeded scheduler in tests

A task runs until it reaches a blocking operation. Those are the only switch
points. In a test there is one thread, and at each switch point the next
ready task is picked by a generator seeded from the test's seed. The virtual
clock moves only when no task is ready, and then jumps to the earliest
timer. The same program and seed give the same schedule and the same result.

```rust title="AGL"
module app

import std.task

fn announce(io: Io, out: Sender<String>, name: String) -> Result<(), task.Closed | Cancelled> {
  out.send(io, name)
}

pub fn arrivals(io: Io) -> Result<List<String>, task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 2)
  return io.group(fn(g) -> Result<List<String>, task.Closed | Cancelled> {
    let ada = g.spawn(fn(t) { announce(t, tx, "Ada") })
    let bea = g.spawn(fn(t) { announce(t, tx, "Bea") })
    ada.join()?
    bea.join()?
    tx.close(g.io)
    var names: List<String> = []
    while let Some(name) = rx.recv(g.io)? {
      names.push(name)
    }
    return Ok(names)
  })
}
```

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

import std.task

fn test_ada_arrives_first(t: Test) -> Result<(), task.Closed | Cancelled> {
  t.equal(arrivals(t.io)?, want: ["Ada", "Bea"])
  return Ok(())
}
```

```text title="agl test"
ok    app.test_ada_arrives_first

1 test: 1 passed, 0 failed
```

The test passes, and it is wrong: nothing orders the two sends.
`agl test --explore n` reruns each test under `n` further seeds, and finds
the other schedule:

```text title="agl test --explore 4"
FAIL  app.test_ada_arrives_first
      seed 1: replay with `agl test --seed 1`
      src/main_test.agl:6:3: t.equal: the values differ
          got:  ["Bea", "Ada"]
          want: ["Ada", "Bea"]

1 test: 0 passed, 1 failed
```

`agl test --seed 1` replays that schedule on any machine, as often as it
takes to fix the code.

When no task is ready and no timer is pending, the test fails with a
deadlock report that lists what each task waits for. Here the body joins a
reader before it closes the channel the reader waits on:

```rust title="AGL"
module app

import std.task

pub fn first_number(io: Io) -> Result<Int, Cancelled> {
  let (tx, rx) = task.channel<Int>(io, capacity: 1)
  return io.group(fn(g) -> Result<Int, Cancelled> {
    let reader = g.spawn(fn(t) { rx.recv(t) })
    let got = reader.join()?
    tx.close(g.io)
    return Ok(got.or(0))
  })
}
```

`src/main_test.agl`:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_first_number(t: Test) -> Result<(), Cancelled> {
  t.equal(first_number(t.io)?, want: 0)
  return Ok(())
}
```

```text title="agl test"
FAIL  app.test_first_number
      src/main.agl:9:15: deadlock: no task can run
        the test waits at src/main.agl:9:15 for task 1 to end
        task 1 (spawned at src/main.agl:8:18) waits at src/main.agl:8:34 to receive on channel 0

1 test: 0 passed, 1 failed
```

## Cores

A program built with [`agl build`](../toolchain/build.md) runs its tasks on
every core it may use: it has one thread per core, 256 at most. On Linux that
is the cores the process is allowed, or what a control group's CPU limit pays
for when that is less, rounded up. `AGL_WORKERS=4` in the program's environment
gives it four threads instead. The value is a number from 1 to 256; anything
else is ignored. A program that starts no task and calls no `par_map` runs its
code on one thread, and `agl run` and `agl test` run one task at a time.

In a built program two tasks run at the same time, so nothing orders what they
do but a `join`, a channel, a `Locked` or the end of a group. On one thread
such a program often prints in the same order each time, and on several it does
not. A program that needs an order states it: it joins the tasks and prints the
results itself, or sends the lines to one task that prints them.

A change that rests on what was read belongs inside one `with`. After
`let n = cell.read(io)?` another task may change the cell before your
`cell.with(io, fn(mut v) { v = n + 1 })?` begins, and its change is lost. Two
tasks that each did this 20,000 times counted to 40,000 on one thread and to
about 25,000 on four. `cell.with(io, fn(mut v) { v = v + 1 })?` loses none.

`agl check` reports the first form as `task-locked-value-stale` when both calls
are in one function body. It also reports a `with` in a branch that the value
read chose, or after an early exit on it, such as
`if ids.read(io)?.has(id) { return Ok(false) }`. A `cell.read(io)?` right after
a `with` that changed the cell is `task-locked-read-split`: it may give another
task's value, so the `with` returns the value instead. A cell made in the same
body is not reported. A look in one function and a change in another is not
found.

`xs.par_map(f)` returns the list that `xs.map(f)` returns, in the same order,
and shares the items out over the cores. `f` is pure, so no program can tell
which item ran first. When items trap, the trap is that of the first of them in
the list.

```rust title="AGL"
module app

import std.string

fn steps_to_one(start: Int) -> Int {
  var n = start
  var steps = 0
  while n != 1 {
    n = if n % 2 == 0 { n / 2 } else { 3 * n + 1 }
    steps = steps + 1
  }
  return steps
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let steps = Seq.range(from: 1, to: 200001).to_list().par_map(steps_to_one)
  io.console.print(f"{steps.len()} numbers")?
  io.console.print(string.debug(steps.slice(from: 0, to: 8)))?
  return Ok(())
}
```

<!-- agl: exit 0 -->
```text title="agl build"
```

```text title="./target/app"
200000 numbers
[0, 1, 7, 2, 5, 8, 16, 3]
```

`par_map` costs memory: the items that run at once all hold what they build, so
it can use more than `map`, and run out where `map` would not. Eight items that
each build a list of 20,000,000 numbers peak at 431 MB on one thread and 3.0 GB
on eight. `AGL_WORKERS` bounds how many run at once.

The first item always runs on the calling task alone, which tells `par_map` how
long one takes. A call that is over in 20 µs wakes no other thread. Two items of
50 ms take 100 ms, and ten take 100 ms on ten cores.

## What runs today

| Feature | `agl check` | `agl test` | `agl run` |
| --- | --- | --- | --- |
| `io.group`, `g.spawn`, `join`, `cancel`, `task.each` | Checked | Runs, seeded | Runs |
| `io.within`, `io.shielded`, `io.isolate`, `io.checkpoint` | Checked | Runs | Runs |
| `task.channel`, `send`, `recv`, `close` | Checked | Runs | Runs |
| `select`, `io.clock.after` | Checked | Runs, seeded | Runs |
| `task.locked`, `with`, `read` | Checked | Runs | Runs |
| `xs.par_map(f)` | Checked | Runs | Runs |
| `g.lines(reader)`, `g.chunks(reader, max: n)` | Checked | Runs, on the simulated file system | Not built yet: no reader can be opened |

The order between tasks is not defined, and `agl run` and a program built
with [`agl build`](../toolchain/build.md) may run them in different orders.
A program whose output depends on that order may print differently from one
run to the next, or from one command to the other. It may also print less:
a group cancels the tasks still running when its body returns. The test
runner is what makes an order repeatable.

## What the compiler rejects

### A task stored in a collection

```rust title="AGL, rejected"
module app

import std.time

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(n))?
  return Ok(n)
}

pub fn pause_all(io: Io, spans: List<Int>) -> Int {
  io.group(fn(g) {
    var tasks: List<Task<Result<Int, Cancelled>>> = []
    for span in spans {
      tasks.push(g.spawn(fn(t) { pause(t, span) }))
    }
    return tasks.len()
  })
}
```

```text title="agl check"
src/main.agl:12:21-12:49: error[capability-storage-forbidden] `Task` is a task, a second-class type: it may be a parameter, a `let` binding or a function's result, but not stored in a type argument, a tuple or a field
  docs: agl explain capability-storage-forbidden
```

Use `task.each(io, spans, fn(t, span) { pause(t, span) }, limit: n)`.

### A spawned task that is not bound

```rust title="AGL, rejected"
module app

import std.time

fn pause(io: Io, n: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(n))?
  return Ok(n)
}

pub fn start(io: Io) {
  io.group(fn(g) {
    g.spawn(fn(t) { pause(t, 5) })
  })
}
```

```text title="agl check"
src/main.agl:11:3-13:5: error[call-value-unused] this `Task<Result<Int, Cancelled>>` is never used; finish it with `join` or `cancel`, or return it
  docs: agl explain call-value-unused
src/main.agl:11:12-11:14: error[capability-storage-forbidden] this closure returns `Task<Result<Int, Cancelled>>`, a task, a second-class value: a closure outlives the call that made it, so it cannot return one; pass it where it is needed
  docs: agl explain capability-storage-forbidden
```

Bind the task with `let` and `join` or `cancel` it. The second diagnostic is
the same mistake seen from outside: the `spawn` was the closure's last
expression, so the closure returned the task.

### A `select` arm that is not a channel operation

```rust title="AGL, rejected"
module app

import std.time

fn next_word(io: Io, inbox: Receiver<String>) -> Result<Option<String>, Cancelled> {
  inbox.recv(io)
}

pub fn first_of(io: Io, words: Receiver<String>) -> Result<String, Cancelled> {
  select {
    word = next_word(io, words) => word.or("closed"),
    _ = io.clock.after(time.seconds(1)).recv(io) => "idle",
  }
}
```

```text title="agl check"
src/main.agl:11:12-11:32: error[select-arm-invalid] a `select` arm must be a direct call to `recv` on a `Receiver` or `send` on a `Sender`
  docs: agl explain select-arm-invalid
```

Write `words.recv(io)` in the arm itself. A helper that calls `recv` inside
it does not qualify, because the runtime must hold the operation back until
it knows which arm is chosen.

### Every arm guarded and no `else`

```rust title="AGL, rejected"
module app

pub fn first_of(io: Io, words: Receiver<String>; listening: Bool) -> Result<String, Cancelled> {
  select {
    word = words.recv(io) if listening => word.or("closed"),
  }
}
```

```text title="agl check"
src/main.agl:4:3-4:9: error[select-else-missing] every arm of this `select` has a guard, so it needs an `else` arm for when every guard is false
  docs: agl explain select-else-missing
```

Add `else => "not listening",` for the case where every guard is false.

### A message that holds a function

```rust title="AGL, rejected"
module app

import std.task

pub fn callbacks(io: Io) -> Receiver<fn(Int) -> Int> {
  let (_, rx) = task.channel<fn(Int) -> Int>(io, capacity: 1)
  return rx
}
```

```text title="agl check"
src/main.agl:6:17-6:29: error[task-message-type-invalid] the message type would be `fn(Int) -> Int`, which is or holds a function or a `Receiver`: a message is plain data or a `Sender`, so that handles cannot form a cycle
  docs: agl explain task-message-type-invalid
```

Send plain data that says what to do, and let the receiver choose the
function. A message type holds no function and no `Receiver`, so handles
cannot form a cycle and reference counting frees every channel.

## Coming from another language

| | AGL | Go | Rust with Tokio |
| --- | --- | --- | --- |
| Start a task | `g.spawn(fn(t) { … })` inside `io.group` | `go f()` | `tokio::spawn(f())` |
| Wait for it | `task.join()`; the group waits for the rest | `sync.WaitGroup`, or a channel | `handle.await` |
| A deadline | `io.within(limit, fn(inner) { … })` | `context.WithTimeout`, checked by each callee | `tokio::time::timeout(limit, fut)` |
| Wait on several | `select { x = a.recv(io) => …, }` | `select { case x := <-a: … }` | `tokio::select! { x = a.recv() => … }` |
| Shared state | `cell.with(io, fn(mut state) { … })` | `sync.Mutex` | `Arc<Mutex<T>>` |
| A repeatable test | `agl test --seed n` | `testing/synctest` fakes time; the scheduler is real | `loom`, or `tokio::time::pause` for time |

[Concurrency compared](compare/concurrency.md) shows a bounded worker pool
and a timeout as whole programs in all three languages, and what AGL gives
up. A function that waits is a plain function that takes an `Io`, so there
is no `async` and no `await`.

| Written | `agl check` reports |
| --- | --- |
| `async fn load(n: Int) -> Int` | `foreign-async-await` |
| `let got = await load(n)` | `foreign-async-await` |
| `pub async fn load(n: Int) -> Int` | `syntax-token-unexpected`, at `pub`: the message does not name `async` |
| `let got = load(n).await`, as Rust writes it | `name-member-unknown`: `await` is read as a field of the result |

## Not built yet

- `g.lines` and `g.chunks` cannot run under `agl run`, because `Fs` and `Net`
  are not built there and no reader can be opened. Both run under `agl test`.

## Look it up

- `agl explain select-arm-invalid`, `select-else-missing`,
  `task-message-type-invalid` and `capability-storage-forbidden` print each
  rule shown above. The rest: `select-else-unreachable`,
  `select-channel-arm-missing`, `select-guard-not-pure`,
  `task-locked-contents-invalid`, `task-locked-value-stale` and
  `task-locked-read-split`.
  [`select` diagnostics](../toolchain/diagnostics/select.md) and
  [`task` diagnostics](../toolchain/diagnostics/task.md) list each area.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 11, defines groups, scopes, channels, the eight rules of `select`
  and the scheduler. Section 9 defines what a trap does to a group.
- [Capabilities](capabilities.md) explains why a channel operation takes an
  `Io`. [Tests](tests.md) covers seeds and the simulated world.
- Tour lessons: [Tasks](../tour/11-tasks.md) and
  [Select](../tour/12-select.md).
