# 926: A ready list, and sockets registered once

**Implements:** DOC-SPEC 11 (Scheduling), and 10 rule 1 for a result nobody can take (AR-84). **Amends:** designs 844
and 848, `agl-rt` only. **Decisions:** TK-2, TK-4, TK-18, BK-48, AR-11, AR-22, AR-82. **Status:** built

## Scope
Built programs: a decision, and a request on a socket, cost the same however many connections are
idle, timeouts written with `clock.after` included; and no task leaves memory behind that nothing can
reach. The last also holds for `agl-interp`, otherwise unchanged. Out: accept batching, stack reuse,
and the cost of cancelling a live task, which still judges every live task once.

Measured at `626ac44f` (macOS, load average 18, `redis-benchmark` PING, requests/s):

| Clients | AGL | Go twin | AGL CPU µs/request |
| --- | --- | --- | --- |
| 50 | 59,701 | 77,670 | 16.5 |
| 400 | 15,892 | 75,901 | 63.7 |
| 50, with 400 idle | 6,876 | 78,125 | 143.8 |

Host calls per request at 50 and at 400 clients: 0.8 filter changes, 1.8 `recv`, 1.0 `send`. They do
not grow with clients, so the fall is all scheduler; the 0.8 changes are waste.

## What Go and Tokio do
Read from their sources (`runtime/netpoll*.go`, `runtime/proc.go`, `internal/poll/fd_unix.go`;
`tokio/src/io/poll_evented.rs`, `runtime/scheduler/current_thread`):

| Technique | Go | Tokio | Here |
| --- | --- | --- | --- |
| Parked tasks are in no queue; an event names its waiter | `pollDesc.rg/wg` | wakers | Part A |
| A descriptor is registered once, edge-triggered; parking makes no host call | yes | yes | Part B |
| The host call is tried first; wait only on `EAGAIN` | yes | yes | already |
| A short read marks the socket drained, so the next read parks without an `EAGAIN` | no | yes | no: see Part B |
| The poller is looked at every so many switches | run queue empty | every 61 | AR-82, 32 |

## Design
**Part A: `sched.rs`, new `wake.rs`.** A decision keeps its rule: whether a task can go on is judged
*at the decision*, by the same predicate as today. What changes is which tasks are judged.

- **Candidates.** An event never makes a task ready; it queues it as a candidate (once: a flag in the
  task). `settle(now)` drains the queue at each decision, running the predicate on each; a false one
  stays blocked. A task that parks queues itself, so a condition already true is never missed.
- **Wait lists.** `wake.rs`: `Waiters`, an intrusive doubly linked list, and `Link`, a node naming a
  task. A blocked task links itself to what it waits for and unlinks when made ready. Links live in
  the task (one for all but `select`, which has one per arm). `Waiters::wake` queues *every* linked
  task, not one as Go does: today every waiter becomes ready, and TK-2 draws among them.
- **Who wakes.** `Chan` (two lists): `push`, `fire` and no sender left wake receivers; `pop`,
  `drop_queued` and no receiver left wake senders; a new `close()`, used by all three sites that set
  `closed`, wakes both. The fields become private to `chan.rs`, so a new site cannot forget. `finish`
  wakes the task's joiner and its group's waiter. The poller wakes a socket's list for the direction
  reported, one shared list for one-shot tokens and jobs, and everything when it breaks.
- **Time.** An indexed binary heap holds each blocked task whose earliest wake is after `now`: the
  earliest of its sleep, the deadline over `waits_in`, and those over its `select` arms' scopes.
  Deadlines are fixed when a scope opens, so an entry never goes stale. A decision takes out every
  entry at or before `now` and queues its task, *whatever the predicate then says*: a `join`, a
  group's end and `each` keep waiting past a deadline, with no entry left (TK-4, "strictly after
  now"). Making a task ready takes its entry out too. The idle step waits to the earlier of the
  heap's top and the earliest listed timer, which after `fire_timers` are exactly what `next_timer`
  finds today; "no timer" is an empty list, not `i64::MAX`, which is an instant one can fire at.
- **Cancellation.** Setting `cancelled` on a group's or a live task's scope sets `rescan`; the next
  `settle` queues every live task. Rare (a task already ended sets nothing), and no worse than today.
  A `join` that forwards (BK-48) sets it inside `settle`, which loops until nothing is queued.
- **Ready set.** `(id, task)` pairs sorted by id: insert by binary search, count and k-th direct. One
  `index(n)` draw when n ≥ 2 (TK-2). `trace_decision` prints from it.
- **Live tasks** become an intrusive list in id order plus a count, so a task's end is O(1).
  `all_done` is `ended == tasks.len`; `host_waits` is a counter.
- **`blocked`** reads the clock only when a scope on its walk has a deadline.
- **Audit.** `agl-llvm`'s `build.rs` passes `--cfg agl_audit` to the runtime in debug builds. After
  `settle`, the audit judges every blocked live task by the same predicate, at `settle`'s `now` (not a
  fresh clock) and without forwarding a `join`'s cancellation, and compares the idle instant with
  today's full `next_timer` scan. A difference stops the run with an internal error. The whole
  conformance suite so checks the candidate queue and the heap; it cannot see a socket's readiness
  wrongly forgotten, which the net cases cover. Release builds do not contain it.

**Part B: `poll.rs`, `net.rs`.**
- **Watch.** One heap record per socket: readiness bits, which directions are registered, and a wait
  list per direction. The event's token is its address, tagged; `HostWait::Sock` holds the pointer.
  The last holder of the socket frees it, after the descriptor went, so a reader parked across an
  `abort` stays linked to a live record, and nothing is kept per past connection (today: one byte).
  Every event is recorded inside `Poller::wait`, so none can name a freed watch.
- **Register once.** Read at creation, edge-triggered. Write at the first park to write or connect,
  then kept: on macOS a write filter fires at each acknowledgement, a wake Go pays for and most
  servers never need. Adding a filter reports a direction already ready, so no wake is lost.
- **A park makes no host call.** Every call still tries the host first and parks only when it would
  block (`EAGAIN`, or a connect not yet made). The park clears the direction's bit, as today. Events
  are taken only in `Poller::wait`, which cannot run between the try and the park, so one that comes
  after the try is always seen after the clear.
- **`abort`** marks both directions ready with no event, so it wakes both lists itself.
- **Not taken from Tokio:** parking after a short read with no `recv`. A short read does not prove the
  socket drained (`recv` stops at TCP's urgent mark), and a read that would succeed would wait
  instead, one more draw than today (TK-2).
- `Poller::wait` takes 64 events a call, into a buffer the poller owns: it runs on task stacks.
- `listen` passes 4,096 and the host clamps it (Linux `somaxconn` 4,096, macOS 128).
- One-shot descriptors (stdin, child pipes) keep their re-arm.

**Part C: timers (`chan.rs`, `sched.rs`).** Today a dropped `after` makes the next decision walk every
pending timer (200,000 drops: 0.04 s of CPU beside 1 timer, 1.12 s beside 4,000). Pending timers go
into an indexed heap by instant, then channel id; the channel keeps its place. The end drop of the
last `Receiver` takes the timer out at once (TK-18), and a decision takes out only those due. Firing
order among timers due together shows nowhere: each queues into a channel of its own. The heap code is
`wake.rs`'s, shared, not a second copy.

**Part D: finished tasks.** Today a task's record, about 430 bytes, stays in its group until the group
ends, so a server grows with every connection it ever served. A record is now freed as soon as its
task has ended and nothing can reach it:
- A task nobody holds a handle to (`net.serve`'s and `http.serve`'s, and the readers `g.lines` and
  `g.chunks` start) is spawned *detached*.
- `Task.cancel` takes the handle, so a cancelled task is freed at its end, or at the cancel if it had
  ended, when its value needs no release. A value that does stays to the group's end: TK-10 fixes when
  it is released, and that can be seen (a handle in it closes a channel).
- A task that trapped stays: the group's end raises its report (TK-7). `each` keeps its own tasks.
- The record goes with its stack, once another task runs. A group's tasks become an intrusive list in
  spawn order, so leaving it, for a `join` too, is O(1) and the release order stays.
- `agl-interp` keeps every task and group record for the whole run (`Sched::tasks` is indexed by id).
  They become maps by id, with the same rule for when a record goes; ids are never reused.

**Part E: nothing grows inside a long group or loop.**
- **A result nobody can take.** Part D kept a cancelled task whose value holds a handle to its group's
  end. Instead, once no handle can reach a task (it was cancelled, or its handle's block ended with it
  neither joined nor cancelled), its value is released as it ends, or at once if it had ended, and the
  record goes with it. This amends TK-10's "at its group's end" and can be seen: a `Sender` in such a
  result closes its channel sooner. It is TK-10's own general rule, the end of the last binding. A
  trapped task still stays for its report (TK-7). Both `agl run` and builds.
- **Views (`Fs.dir`, `Fs.read_only`, `Net.only`), builds.** Amends SIM-33's "never freed" (#806). A
  capability cannot be stored, captured, sent or be a type argument, so a view leaves a block only as
  the block's value or a function's return. Each task keeps its views in a list, newest first, and
  frees them back to a mark as a function returns (after its defers, unless its result is a
  capability: then the caller does), as a loop's next pass starts, and where `isolate` catches. A
  task's end frees the rest. Views are no longer shared between equal calls, so making one costs no
  search. What outlives the block and was opened through a view must not point at it; each such type
  is checked, and one that does takes the view's parent scope and a copy of what it needs.
- **`agl run`'s `World::others`** gains an entry per `t.simulated`; it goes when that world does.

## Errors and recovery
No diagnostics. A socket the poller refuses stops the run as today.

## Spec gaps
None in the spec. AR-83 amends designs 844 and 848 for `agl-rt`: a socket is registered once, a park
makes no host call, and `listen` asks for a backlog of 4,096 (`agl-interp` keeps 128). Draws are
unchanged; when a host wait becomes ready already depends on the host (AR-22).

## Conformance plan
All existing traces, `--explore` and task cases stay as blessed, under the audit.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0189-real-net-bytes-and-end-together` | accepts | the peer sends a few bytes and finishes before the first read: the bytes, then the end |
| `run/0052-sim-wait-past-deadline` | accepts | simulated: a `join`, a group's end and an `each` each wait on past a 10 ms deadline for a shielded 300 ms sleep, and the clock reaches 300 ms |
| `agl-run/0191-real-net-idle-connections` | accepts | 40 idle connections, one more echoing 200 times, then each idle one is still answered |
| `run/` (new) | accepts | views made in a loop, returned from a function, chosen by a branch, nested, and left by `break`, `return`, `?` and a caught trap; a reader opened through one is used after its block |
| `test/` (new) | accepts | a cancelled task's, and an abandoned task's, `Sender` closes its channel before the group ends |
| a test in `crates/agl/tests` | accepts | the most task records alive at once does not grow with the number of served connections, `g.chunks` readers, or spawned and cancelled tasks, in the build and the interpreter |
| `agl-run/0192-real-net-write-blocks-twice` | accepts | a write that fills the host's buffers, drained, then a second that fills them again |

There is no rejecting case: the slice owns no rule or code. `bench/suite/net-pong` gains loads at 400
clients and at 50 with 400 idle, compared by `bench/compare.py`.

## Seen, not filed
- Waking many tasks at once inserts each into the id-sorted ready set, quadratic in the number woken.
- Of 1,000 connections dialed at once, a build answered 612 to 836 in three tries (308 to 437 before,
  120 to 1,000 for Go). macOS clamps the backlog to 128; accepting several per wake would help.
- `agl check` accepts `var d = todo("q")` and then `d = io.fs.dir("a")`: the ban on a capability in a
  `var` misses a type decided later. It cannot run, since `todo` traps first.
- `a_native_stack_fault_writes_the_trace` failed once on Linux with `ExecutableFileBusy` as it started
  its program, then passed six times: by its look a race between the harness's parallel tests.

## Review
- spec-reviewer (design, 3e1a814f): fix-then-ship — 1 BLOCKER, 5 MAJOR, 2 MINOR, all fixed in this note (the short-read skip is dropped)
- spec-reviewer (review, 203e0a2f): ship — 2 MINOR fixed
- rust-reviewer (review, 203e0a2f): fix-then-ship — 2 MAJOR (the timer walk, now Part C; an untested branch) and 1 MINOR fixed
- rust-reviewer (round 2, 780c0ccd): ship
- spec-reviewer (round 2, 780c0ccd): fix-then-ship — 2 MAJOR (an abandoned task's record, an unpinned case) fixed in Part E
- spec-reviewer (Part E, 7e3d55f1): ship — also run on Linux arm64
- rust-reviewer (Part E, 7e3d55f1, memory safety): ship
