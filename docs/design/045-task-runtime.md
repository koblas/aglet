# 045: Tasks, groups and channels under simulation

**Implements:** DOC-SPEC (rev 424) 11 (Groups; Cancellation and deadlines; Channels; Timers;
Shared state; Scheduling), 12 (simulation, the seeded scheduler, the deadlock report), 13
(`std.task`, `Clock.after`), 10 (`Task` follows rule 1), 9 (a trap ends its task, cancels its
group, poisons a `Locked` cell). **Pitfalls:** IMP-16 to IMP-21, IMP-27. **Invariants:** INV-2,
INV-6, INV-10. **Issues:** #157 (STD-1e), part A of two. **Status:** built

## Split

The issue does not fit one PR: it is about 2.5 times #206. The line is whether the change touches
lowering.

| Part | Content | PR |
| --- | --- | --- |
| **A (this note)** | The scheduler and its switch points, the timer scan, `group`, `spawn`, `join`, `cancel`, a trap in a task, `checkpoint`, `within` reworked, `shielded`, channels with close on last release, `Clock.after`, `locked`, `each`, the deadlock report | This one: `Part of #157` |
| **B** | `select` (a new IR node, its lowering and its run-time request over the same waiter machinery), `Group.lines` and `Group.chunks` | #207 (`slice`); it `Fixes #157` |
| Deferred | `agl test --explore n` (a CLI flag and a seed-derivation decision) | #208 (`deferred`) |

## Design

**A task is a host thread that holds a baton (TK-1).** The evaluator recurses on the host
stack, so a task that suspends inside it needs its own stack. Values are `Rc` trees, `unsafe` is
forbidden for the workspace, and a stackful-coroutine crate would bring unsafe code and a
lifetime knot (its yielder must reach every native). So each spawned task runs on its own
`std::thread` inside a `std::thread::scope` opened by `run_test`, and **exactly one thread runs
at a time**: the one holding the baton. Every scheduling decision is made by the thread that
holds it, with the world in hand, so the schedule is a function of the program and the seed
alone. This departs from DOC-SPEC 15's "without a host thread" in mechanism, not in behaviour:
§11's "Simulated: one thread" is about execution, and only one thread ever executes. To make
values movable between threads, `agl-interp`'s `Rc` becomes `Arc` (IMP-27 already calls for
atomic counts on storage that crosses tasks). Nothing else in the evaluator changes.

```rust
// interp/src/sched.rs
struct Baton { state: Mutex<Hand>, turn: Condvar }
struct Hand { running: u32, shared: Option<Shared>, woke: Option<Woke> }
struct Shared { world: World, reports: Vec<Report>, consts: Vec<ConstState> }
enum Woke { Go, Cancelled, Killed, Deadlock(Vec<String>) }
```

`Interp` keeps its per-task fields (`frames`, `scope`, `here`, `ord`, `codec`, `stream`, its own
`Budget`, so the stack limit is measured on the task's own thread) and moves the shared ones
(`world`, `reports`, `consts`) through the baton at each switch. Natives see `i.world` as now.

**State in the world.** All of it is single-threaded data the baton holder owns:

```rust
struct TaskRec { scope: u32, group: Option<u32>, state: TState, at: Loc, name: String }
enum TState { Ready, Running, Blocked(Wait), Done(Ended) }
enum Wait { Io, Sleep(i128), Join(u32), GroupEnd(u32), Recv(u32), Send(u32), Each(u32) }
enum Ended { Value(Value), Trap(Failure), Stopped(Failure) }
struct Chan { cap: usize, buf: VecDeque<Value>, closed: bool,
              senders: Weak<End>, receivers: Weak<End>, timer: Option<i128> }
struct GroupRec { scope: u32, tasks: Vec<u32>, joined: Vec<bool>, trap: Option<Failure> }
struct Cell { value: Value, poisoned: bool }
// Scope gains `shield: bool`; World gains `sched: SplitMix64` (seeded like `rand`, separate)
```

New values: `Value::Sender(Arc<End>)`, `Value::Receiver(Arc<End>)` (`End { chan: u32 }`),
`Value::Task(u32)`, `Value::Locked(u32)`; a `Group` is a `Value::Cap` of a new `CapKind::Group`
whose scope is the group's (its `io` accessor is an `Io` in that scope).

**Switch points.** Exactly §11's list: a channel operation other than `close`, `join`, a sleep,
any I/O, and `checkpoint` (a contended `with` cannot happen: the body gets no capability, so it
cannot switch, and one thread runs). "Any I/O" is every native that today checks
`World::blocked` (Console, Fs, Proc, the file side of streams). One function,
`Interp::switch(wait) -> Eval<Woke>`, is the only place a task gives up the baton.

**One scheduling decision (IMP-16).** At a switch the holder:
1. marks itself `Ready` (an I/O switch) or `Blocked(wait)`;
2. fires every `after` timer due at or before now (creation order), then refreshes the
   waiters until nothing changes: a `Sleep` whose instant is at or before now; a `Recv` whose
   channel has a message, is closed or has no live `Sender` and no pending timer; a `Send`
   whose channel has room, is closed or has no live `Receiver`; a `Join`, `GroupEnd` or
   `AnyDone` whose tasks are done; any waiter except `Join`, `GroupEnd` and `AnyDone` whose
   scope is cancelled (`World::blocked`). Each becomes `Ready`. So a clock moved by
   `testing.advance` wakes every sleeper it passed at the next decision;
3. if none is ready: finds the earliest instant **strictly after now** among the blocked
   sleepers' wake times, the pending `after` timers and the deadlines on blocked tasks' scope
   chains (cut at a shield), moves the clock there and goes back to 2. The clock never moves
   back, and a deadline already passed is not pending. Ties: a waiter re-checks cancellation
   first, so a deadline beats a wake or a timer at the same instant (SM-2). With nothing
   pending it is a deadlock;
4. picks among the ready tasks, sorted by id: **one draw of `sched.index(n)` when `n >= 2`, no
   draw when `n == 1`**. So a test with one task draws nothing and its schedule, clock and output
   stay as they are (`0016` to `0026` must bless unchanged);
5. hands the baton to the pick, or keeps running if it picked itself.

**Every switch point is one decision, drawn before the call's effect**, including a call that
completes at once (`send` with room, `recv` with a message, a `print`, a call that gives
`Err(Cancelled)` at once): the call first yields (`Wait::Io`), then acts (TK-2).

A woken task re-checks its operation from the top: cancellation first (§11: "from then on every
blocking operation in the scope returns `Err(Cancelled)`"), then the channel or the task.

**Groups (§11 rules 1–5, IMP-19).** `io.group(body)` makes a group scope under the running one
and calls `body(g)` in the current task. `g.spawn(f)` makes a child scope, a `Ready` task and its
thread; it is not a switch point. `join` returns `Done(Value)` at once, else blocks on
`Join(t)`, which cancellation does not wake. "`join` sets the task's flag" needs no code of its
own: a task cannot be captured (E0441), so the joiner's scope is always an ancestor of the
task's, and cancelling it reaches the task through the tree. `cancel` cancels `t`'s scope and returns. When `body` returns, every task not joined
has its scope cancelled, then the opener blocks on `GroupEnd(g)` (which, like `join`, cancellation
does not end), then returns the body's value.

**Traps (DOC-SPEC 9, IMP-21).** A trap ends its task as `Ended::Trap`; its group's scope is
cancelled and the first trap is recorded on the group. At the group's end, after every task
has finished, the opener raises it. A `join` of a task that trapped raises the same trap in the
joiner (TK-6). A trap in the body: the group is cancelled, waits for every task, then the trap
goes on. `isolate` stays as built (inline): it catches the trap after the group has waited.
**Other stops** (`t.fail`, a not-built node, a deadlock, a kill) end the test: the group kills
its tasks instead of waiting.

**A task's end.** Its thread drops everything it owns (the body closure, its frames, its
arguments) and moves its result into the world *before* it passes the baton, so the next
decision sees exact handle counts (IMP-20). Spawned threads have a 256 MiB stack, and a task's
stack limit is that less a 32 MiB margin, so deep recursion in a task traps `StackOverflow`; its
heap counts against the test's limit from the test's start. At most 1,024 tasks are alive at
once: one more traps `OutOfMemory` ("more than 1024 tasks at once"), the same on every host
(TK-13). At a group's end, the stored results of tasks nobody joined are dropped.

**A stop in a task** that is not a trap (a not-built node) ends the test at once: its thread hands
the baton to task 0 with `Woke::Stop(failure)`, whose blocking call fails with it and unwinds,
killing every group's tasks on the way. One failure, no deadlock report (TK-8).

**Killing.** A task is never dropped while suspended. To kill one, the holder hands the baton to
it directly (no draw: a kill is not a scheduling decision) with `Woke::Killed`; its `switch`
returns a quiet `Stop::Killed` failure, its stack unwinds through ordinary code (no deferred
call runs on a failure, DOC-SPEC 10), the groups it opened kill their own tasks the same way,
and its thread hands the baton back and ends. A task that never started ends at once.

**Deadlock (§11, §12).** With no ready task and nothing pending, the holder builds the report,
one line per live task in id order: `the test` or `task N (spawned at file:l:c)`, then what it
waits for and where (`waits at main_test.agl:12:5 to receive on channel 2`, `… for task 3 to
end`, `… for the tasks of the group opened at …`). It hands the baton to task 0 with
`Woke::Deadlock`; task 0's blocking call fails with `Stop::Deadlock(lines)` and unwinds, killing
every group's tasks on the way. The test fails as a new `FailureKind::Deadlock`
(`"deadlock"` in `--json`): `deadlock: no task can run`, the lines under it.

**Timers and deadlines.** `Clock.sleep` blocks on `Sleep(now + span)` (the `Instant` overflow
check stays). `within` keeps its shape: the body runs inline in a child scope; its deadline is
found by step 3 when a task waits under it. `shielded(limit, body)`: a child scope with
`shield: true` and its own deadline `now + limit`, not bounded by the parent's; `blocked` stops
its walk at a shield, and so does a cancellation spreading down. It yields `Timed` as `within`.
`Clock.after(span)` makes a capacity-1 channel with `timer: Some(now + span)` and returns its
`Receiver`; the pending timer counts as a live sender, so `recv` waits; when it fires the
`Instant` is put in the buffer and the timer is gone, so a second `recv` gives `Ok(None)`.

**Channels (IMP-20).** `channel(io; capacity)` makes a `Chan` and an `Arc<End>` for each side;
the world keeps `Weak`s, so "the last `Sender` is released" is `senders.strong_count() == 0`,
exact and never deferred: a copy is an `Arc` clone, and its release is the `Arc`'s drop.
- `send`: cancelled → `Err(Cancelled)`; closed or no live receiver → `Err(Closed)`; room →
  push, `Ok(())`; else block `Send(chan)` and retry.
- `recv`: cancelled → `Err(Cancelled)`; a message → `Ok(Some(m))`; closed, or no live sender
  and no timer → `Ok(None)`; else block `Recv(chan)` and retry.
- `close`: sets `closed`; not a switch point; the waiters are refreshed at the next decision.

**`locked`, `each`.** `locked(io, value)` makes a `Cell`. `with(io, body)`: cancelled →
`Err(Cancelled)`; poisoned → `Err(Poisoned)`; else it takes the value out, calls `body` with
its `mut` parameter, puts the final value back (a closure form of `call_out`) and returns
`Ok(r)`. A trap in `body` poisons the cell and goes on. `read` gives a copy. `each(io, items,
body; limit)` is a group of its own: it spawns up to `limit` tasks, each `body(t, item)`, blocks
on `Each(g)` until one ends, spawns the next, and returns the values in input order; a trap is
handled as in a group.

## Errors and recovery

No diagnostics. A native never panics. A host thread that cannot start is a trap
`OutOfMemory` ("could not start a task"), the one allocation the heap limit does not see. A
poisoned mutex or a closed condvar inside the baton (only a bug could cause either) is an
internal error that ends the test.

## Spec gaps (decisions TK-1 to TK-14)

- TK-1 a task is a host thread that holds a baton; `Rc` becomes `Arc`. Departs from DOC-SPEC 15's
  "without a host thread" in mechanism only.
- TK-2 the scheduler's generator: SplitMix64 seeded from the test's seed, a stream separate from
  `Rand`'s; one `index(n)` draw per decision with two or more ready tasks, none with one; ready
  tasks ordered by id.
- TK-3 "any I/O": every call that checks a cancelled scope today (Console, Fs, Proc, file
  streams). `Log` and `Clock.now` are not switch points.
- TK-4 simultaneous timers: deadlines, then sleepers' wakes, then `after` timers by creation
  (keeps SM-2; IMP-17).
- TK-5 a waiter woken re-checks cancellation before its channel.
- TK-6 `join` of a task that trapped raises the same trap in the joiner.
- TK-7 the first trap of a task in a group is the one passed on, unless the body itself fails:
  then the body's failure goes on (a trap passed to it by `join` included).
- TK-8 a stop other than a trap inside a task (a not-built node) ends the test at once.
- TK-9 the deadlock report's text and its `FailureKind`.
- TK-10 a handle is released at the end of the scope of its last binding: a block clears the
  slots its `let`s bound when it exits (after its deferred calls), a frame at its function's end.
  DOC-SPEC 10 rule 1 also allows release at last use, which would make close-on-release
  differ between implementations (`recv` after the sender's last use: `None` or a deadlock).
  That is a spec defect: ruling #209, with end of scope as the interim.
- TK-11 `Clock.after`'s pending timer counts as a live sender, and its channel's capacity is 1.
- TK-13 at most 1,024 live tasks; one more traps `OutOfMemory`, on every host.
- TK-14 `each` "calls its argument once per item, in order" (DOC-SPEC 8, 13): the calls are
  *started* in input order; with `limit` above 1 their bodies interleave as the seed picks. With
  `limit: 1` they run one after another.
- TK-12 `isolate` stays inline, not a task of its own; one thread runs, so the difference is not
  observable.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0027-tasks` | accepts | `group`, `spawn`, `join`'s value; `cancel` sets the flag and returns, the task sees `Err(Cancelled)` at its next switch, the group still waits (seen through the log); unjoined tasks cancelled at the body's end; `join` inside `within` times out and the task got `Cancelled` (§11 rule 3); `checkpoint` in a loop; a trap in a task caught by `isolate` around the group, after the other tasks ended; `join` of a trapped task (TK-6); two tasks printing interleave in the order seed 0 gives (TK-2; the blessed file is the repeatability check); `testing.advance` past a sleeping task's wake (the reviewer's p4) |
| `test/0028-channels` | accepts | FIFO; `send` waits while full; `close`, drain, then `Ok(None)`; close on release of the last `Sender` held by a task that ended (TK-10); `Err(Closed)` after `close` and when the last `Receiver` is gone; many senders; `recv` in a cancelled scope; a `recv` woken by a `within` deadline (TK-4); `Clock.after` as a timer, its second `recv` `None` (TK-11); many receivers; the `let` of a channel inside an inner block released at its end (TK-10, p3); an unjoined task's result dropped at its group's end (p6) |
| `test/0029-locked-each` | accepts | `with` and `read`; a trap in `with` poisons the cell, later calls `Err(Poisoned)`; `each`'s input order, its `limit` (the most in flight, counted in a `Locked`), `limit: 1` in order (TK-14); a trap in `each` under `isolate` |
| `test/0030-shielded` | accepts | `shielded` inside a cancelled `within` still prints; its own deadline gives `TimedOut`; a deadline later than the parent's holds; a group's cancellation stops at a shield |
| `test/1019-task-failures` | rejects | the deadlock report: two tasks receiving from each other, and the test alone on a channel whose sender it holds; a trap in a task ending the test; a trap in `each` and in `with`, no `isolate`; a not-built node in a task while the body waits (TK-8, p8); a not-built node in the body while tasks are pending (the kill path: one failure); a shielded deadline failing a check; a poisoned cell's `Err` returned by the test; `Err(Closed)` returned |
| `test/1003-not-built-yet`, `test/1008-sim-failures` (changed) | rejects | `a_group` and `not_built_inside_isolate_is_not_caught` used `group` as their not-built node; `net.connect` takes its place, so SM-11 keeps its pin |
| `test/1016-select-not-built` (changed) | rejects | `select`, `lines`, `chunks` still not built; `Clock.after` and `recv` now run |
| `test/0016`–`0026` | — | bless unchanged (TK-2's no-draw rule) |
| unit tests | — | the decision loop's step 3 ordering; `blocked` stopping at a shield |

## Review

- spec-reviewer (design, note draft): fix-then-ship. TK-1 accepted (DOC-SPEC 15 is advice). Folded
  in before code: the BLOCKERs (drop before the hand-off; a sized task stack and the fixed task
  cap, TK-13; the test's heap base); MAJORs: TK-10 by block-end release, plus a `ruling` issue on
  rule 1's "may release at last use"; steps 2–3 fire what is due and look only after now; TK-2
  says every switch point is a decision drawn before the effect; TK-8 by `Woke::Stop`; 1003 and
  1008 move to `net.connect`; TK-14 for `each`; the coverage rows above; unjoined results dropped.
  MINORs: TK-7's order with TK-6; the `join` flag path removed as unreachable (E0441); `AnyDone`
  not woken by cancellation.
- spec-reviewer (review, f144254): fix-then-ship. 6 MAJOR fixed in the same PR:
  - `for`, `match`, `while let` and `guard` bindings are released at the end of their scope (TK-10);
  - an unjoined result is dropped after a body trap;
  - TK-2 lists every decision point;
  - cancellation-first cases for `recv`, `read` and `with` (TK-5);
  - `capacity`/`limit` below 1 is recorded as TK-15 and pinned;
  - E0611 is opened as #210. E0610 already has a home at step 6.
  
  MINORs fixed:
  - TK-4 now says the firing order is pinned in #207, and the deadline-beats-timer tie is pinned;
  - TK-7's second clause is pinned (`the_body_trap_wins`);
  - TK-13 is reworded and pinned;
  - unit tests for `decide`;
  - a rejecting case for each rule that had only an accepting one.
- rust-reviewer (review, f144254): fix-then-ship. 4 MAJOR fixed in the same PR:
  - binding release, as above;
  - task stacks count with the heap limit (TK-13; 100 tasks 40,000 deep went from 6.6 GB RSS to an `OutOfMemory` trap at 550 MB);
  - the scheduler scans only the live tasks and the pending timers, and reuses its ready buffer;
  - cases for the task cap and the stack limit, and unit tests for `decide`.
  
  MINORs fixed: the cap counts spawned tasks only (TK-13 reworded to match); `task_main` drops `body` and `args` on every path before `finish`; `joined` is renamed to `settled`.
  
  MINORs deferred to #211: a spawner thread instead of a scoped `TaskCtx`, `natives` cloned per task, the dead `Wait::Io` arms, and a spin starving the other tasks.
- rust-reviewer (review round 2, 583d925): ship. No BLOCKER or MAJOR. The stack accounting and the live/timers bookkeeping were checked complete on every path that ends a task.
