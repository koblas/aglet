# 734: Compile deadline scopes, isolate and each with agl build

**Implements:** DOC-SPEC 11 (Cancellation and deadlines, Groups: `isolate`, `task.each`),
DOC-SPEC 9 (`Trap`), DOC-SPEC 10 (messages). **Pitfalls:** IMP-16, IMP-17, IMP-18, IMP-19.
**Decisions:** BK-35, BK-36, TK-2, TK-3, TK-4, TK-5, TK-14, SM-2, SM-11, SIM-1, SIM-7.
**Status:** built

## Scope

`agl build` compiles, matching `agl run` output, status and (under the simulated `Io`) the
trace decision for decision:

- `io.within(limit, body)` and `io.shielded(limit, body)`, returning `Timed<T>`.
- `io.isolate(body)`, returning `Result<T, Trap>` with a compiled `Trap` value.
- `task.each(io, items, body, limit:)`.
- `g.spawn` of a body typed `Never` (0067).
- A channel message holding a `Sender` or a `Locked` cell (0080).
- `Locked.with` given a named function (0083).
- `task.channel` with no end named and no end type expected (0084).

Cases leaving `agl-run/build-skip`: 0062, 0063, 0064, 0067, 0068, 0080, 0083, 0084.

**Left out.** `Group.lines` and `Group.chunks` take a `take stream.Reader<S>`: they need
`std.stream` compiled (no part of it is today) and the pump task owning that reader is a
resource moved into a task (#729). They go to #744, with #734's end-of-input bullet; compiled
streams are #743. #739 (quotes run case) is done here only if it falls out cheaply once
`within` passes the seeded cases.

## Design

**Runtime scope record** (`agl-rt` `sched.rs` `Scope`, `#[repr(C)]`): add `deadline` (an
explicit none, e.g. `has_deadline: bool` beside an `i64`; not an `i64::MAX` sentinel, since a
deadline of exactly `i64::MAX` is offered as a wake instant by the interpreter) and
`shield: bool`. Port `agl-interp` `World` exactly:

- `agl_rt_scope_child(parent, limit, has_limit)`: deadline = min(inherited, now + max(limit,0)),
  inherited = `deadline(parent)` (walk up to and including the nearest shield). Groups and
  spawned tasks keep `deadline = i64::MAX`; `deadline()` walks parents, as the interpreter's
  `child(parent, None)` stores the inherited one — same answer, since a scope's ancestors never
  change. (Either form; it must give `World::deadline`'s answer.)
- `agl_rt_scope_shielded(parent, limit)`: own deadline now + max(limit,0), `shield = true`.
- `blocked(s)` reads the clock once, walks to and including the nearest shield, sets
  `cancelled` on any scope whose deadline is at or before now, and answers whether any scope on
  the walk is cancelled (`World::blocked`). `Tasks::cancelled` and `chan_ready` go through it,
  so a sleeper or a channel waiter becomes ready at its deadline (SM-2, TK-5).
- `next_timer(now)` offers, besides `after` timers, the deadline of every blocked task's
  `waits_in` scope and of each select arm's scope, as `agl-interp` `sched.rs` `next_timer`
  does, and `decide` jumps to the earliest of these and the sleepers' wakes. `Next::Stuck` with
  a pending deadline waits, not deadlocks. The set of instants offered must equal the
  interpreter's, `Join`/`GroupEnd` waits included, so the clock (and the trace's `at`) agree.
- A scope record for `within`/`shielded`/`isolate` lives in the frame of the emitted call
  (an `alloca` the runtime initialises), freed with the frame: the body runs in the current
  task, and every group opened inside ends before the body returns.

**Emitter** (`agl-llvm` `emit/task.rs`):

- `within`/`shielded`: open the scope, call the body with an `Io` cap of it through `invoke`;
  on return call `agl_rt_scope_timed_out(scope)` and build `Finished(v)` or `TimedOut`,
  releasing `v` in the second. The test is `natives/sys.rs` `timed`'s exactly: read the clock;
  the deadline walked up to the shield (`deadline()`) is at or before now, **or the scope's own
  `cancelled` flag** is set (IMP-18). It does not reuse `blocked()`, which walks ancestors'
  flags: a task cancelled while its `within` body sleeps 1 ms still gets `Finished(false)`
  (0096). No yield and no decision: neither is a switch point (TK-3). A trap unwinds through
  the scope unchanged (1078).
- `isolate`: child scope (inherited deadline), body through `invoke`; the landing pad restores
  the depth as `group` does and builds a `Trap` (`kind`, `message`, `location`, `trace`, DOC-SPEC
  9's field order) from the running task's trap report **held as data**: kind, message, site and
  stack captured at the trap, never parsed back from the printed text (a message may hold
  newlines and `path:line:col` text: 0093). `isolate` pushes its own call site, as `group` does,
  so the trace holds the `isolate` call (`agl-interp` gives 4 entries for 0093's program). The
  caught report is then dropped, so a later trap prints only its own report (1077). Only traps
  are caught (SM-11); a group failure that re-raises a task's trap is a trap and is caught
  (0063). A call-limit `StackOverflow` is caught if the compiled call limit raises it as a trap;
  a native stack fault (GT-5) is not, and stays a difference recorded under Seen, not filed.
- `task.each`: port `natives/task.rs` `each` to a runtime entry
  `agl_rt_each(io, items, body, limit, …)`: a group of its own, starts up to `limit` tasks in
  input order (not switch points), waits in a new `State::AnyDone(g, seen)` — a wait, so a
  decision (TK-2) — collects results in input order, stops starting on a failure. A failure
  cancels the group, **waits for every running body to end** (as `agl-interp` does through its
  group end; `kill_group` only runs when the wait itself fails), then re-raises: a sibling
  sleeping when another body traps logs "cancelled" before the report (1076). `AnyDone`, like
  `GroupEnd`, is not woken by cancellation. `each` over `[]` makes no decision (0097). Not desugared to spawn-then-join: that makes a different number of
  decisions and the seeded trace would differ.
- `spawn` of a `Never` body: the task entry never writes its slot; slot size 0, no drop.
- Messages holding a `Sender` or `Locked` cell: `own::releases_at_last_use` learns these
  handle types (BK-38), so the channel's slot release and the recv side count them.
- `Locked.with` given a named function: wrap the function value as the `Fn` the literal path
  already takes.
- `task.channel` with no end named: the message type comes from the call's type argument.

## Errors and recovery

No diagnostics. Refusals (`BuildError::NotCompiled`) for these forms go; any form still out of
reach keeps a `no(...)` naming it. The runtime never panics: a missing scope pointer is an
internal error (exit 4), as elsewhere in `sched.rs`.

## Spec gaps

None new. `isolate` inline follows TK-12; `each` as a wait follows TK-2; compiled order follows
BK-35. Rows added to `docs/decisions.md` only cite the new pinning cases.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| agl-run/0062, 0063, 0064, 0067, 0068, 0080, 0083, 0084 | accepts | off build-skip, match `agl run` |
| agl-run/0090-build-within-finished | accepts | body returns first: `Finished(v)` |
| agl-run/0091-build-within-nested-deadline | accepts | a child's deadline is never later than its parent's |
| agl-run/0092-build-shielded-ignores-parent | accepts | a cancelled parent does not reach a shielded sleep |
| agl-run/0093-build-isolate-trap-fields | accepts | message with newlines intact, location, and the 4-entry trace printed |
| agl-run/0094-build-each-order | accepts | `limit: 2`, results in input order |
| agl-run/0095-build-shielded-own-deadline | accepts | within(10ms){ shielded(50ms){ sleep 30ms } }: shielded finishes, within times out |
| agl-run/0096-build-within-parent-cancelled | accepts | task cancelled while its `within` body sleeps: `Finished(false)` (own flag only) |
| agl-run/0097-build-isolate-ok | accepts | `isolate` of a body that returns: `Ok(v)`; `each` over `[]` |
| agl-run/1076-build-each-body-traps | rejects | a body trap cancels and waits for the sibling (its log line), then the same report |
| agl-run/1077-build-isolate-then-trap | rejects | caught trap, then a later trap prints only its own report |
| agl-run/1078-build-within-body-traps | rejects | a trap inside a `within` body unwinds through it, same report |
| run/0016-deadline-meets-wake | accepts | seeded: a deadline and a sleeper's wake due at one instant; the sleep through the deadline gives `Err(Cancelled)` (SM-2); two ready, one draw, trace equal |
| run/0017-each-seeded | accepts | seeded `each`, `limit: 2`: interleaving and trace equal; `each` inside a `within` whose deadline passes |
| run/0018-deadline-beats-timer | accepts | `select` of a timer and a deadline due at the same instant (SM-2, TK-4) |
| run/0019-shielded-under-cancel | accepts | seeded: parent group cancelled during a shielded sleep |
| run/0020-deadline-over-joiner | accepts | a joiner under a deadline: result and elapsed time match (BK-43) |
| agl-run/0098-build-locked-message | accepts | a `Locked` cell sent through a channel |
| agl-run/0099-build-never-task-ok | accepts | a `Never` spawn body runs and traps into `isolate` |
| agl-run/0100-build-with-named-contract-fn | accepts | a named function with a contract given to `Locked.with` |
| agl-run/1079-build-each-cannot-start | rejects | `each` past the task limit cancels, waits, then `OutOfMemory` (BK-42) |
| agl-run/1080-build-never-task-traps-join | rejects | joining a `Never` task that trapped re-raises its trap |
| agl-run/1081-build-each-cannot-start-order | rejects | after a failed start, the bodies keep `agl run`'s order (one group-end wait) |

## Seen, not filed

- TK-12's reason ("no difference can be seen") no longer holds since traces (SIM-1) exist: an
  `isolate` run as its own task would take a task id. It also departs from DOC-SPEC 9's table
  ("as its own task"). Kept as recorded; a ruling candidate if someone needs the task form.
- A native stack fault (GT-5) ends the process even inside `isolate`; `agl-interp`'s call-limit
  `StackOverflow` (TL-2) can be caught.
- `agl run`'s `each` rescans its started tasks on every pass, so a long list is quadratic
  there too (the compiled one is linear since 4d8c08bb).
- `blocked()` reads the clock per call while a decision's `refresh` uses the `now` it took;
  under the real clock the two can differ by jitter within one decision.

## Review

- spec-reviewer (design, note draft): fix-then-ship — 5 MAJOR, 3 MINOR, all taken into this
  note
- spec-reviewer (review, b10facd5): fix-then-ship — 1 MAJOR (`each` failed start diverged; the
  interpreter now cancels and waits, BK-42) fixed in e73a788f; MINOR decisions rows added
  (BK-40..BK-44), docs refusals listed in 5ef089d2
- rust-reviewer (review, b10facd5): fix-then-ship — 2 MAJOR (quadratic `each`, missing `Never`
  and contract-thunk cases) fixed in 4d8c08bb, e73a788f; 2 MINOR fixed in 4d8c08bb, 5ef089d2;
  case rename declined (decisions pin cases by name, add-only)
- rust-reviewer (review round 2, 5ef089d2): ship
- spec-reviewer (review round 2, 5ef089d2): fix-then-ship — 1 MAJOR (after a failed start the
  compiled `each` waited per body, `agl run` once for the group) fixed after round 2 by
  waiting in `GroupEnd`, pinned by `agl-run/1081`; checked against `agl run` by hand, no
  third round
