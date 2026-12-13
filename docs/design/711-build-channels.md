# 711: compile channels, select, par_map and Locked (part 2 of #711)

**Implements:** DOC-SPEC 11 (Channels, Select rules 1–8, Shared state, Scheduling, Data
parallelism), DOC-SPEC 10 rules 1 and 4 (a handle lives to its scope's end; values crossing
tasks), DOC-SPEC 15 lowering rows `Sender`/`Receiver`, `Locked`, Channel handoff, select.
**Pitfalls:** IMP-16, IMP-20, IMP-21. **Builds on:** `docs/design/711-build-tasks.md` (part 1).
**Status:** built

## Scope

Under `agl build`: `task.channel`, `Sender.send`, `Sender.close`, `Receiver.recv`, `select`
(guards, `else`, `recv` and `send` arms), `Clock.after` (timers are channels, TK-11), `task.locked`,
`Locked.read`, `Locked.with`, `List.par_map`, and the deadlock report. Off `build-skip`:
`1008-deadlock`, `0029-build-par-map-not-built`, `0061-build-channel-not-built`,
`0069-build-locked-not-built`, `0070-build-clock-after-not-built` (names kept, C-6; comments
updated).

Still refused (BK-4), moved to one deferred issue (#734): `within` (`0062`) and `shielded`
(`0068`) need deadline scopes (a cancellation on the clock, a scope the parent's cancel skips);
`isolate` (`0063`), `task.each` (`0064`), a `Never` spawn body (`0067`) and `Group.lines`/`chunks`
are new task shapes. None needs a channel change. `0065` stays on #729.

## Design

**Same decisions as `agl run` (BK-4, BK-35).** Every operation is a port of the interpreter
(`agl-interp/src/natives/task.rs` `send` 414, `recv` 435, `with_cell` 454; `select.rs` 21–80;
`sched.rs` `Chan` 128–195, `refresh` 445, `deadlock_report` 879), on part 1's one-worker
scheduler and its one SplitMix64 stream. `send` and `recv` run a decision first (TK-2, TK-3),
then loop: cancelled scope → `Err(Cancelled)` (TK-5); `send`: closed or no `Receiver` left →
`Err(Closed)`, room → push; `recv`: pop → `Some`, closed or no `Sender` left → `None`; otherwise
wait (`State::Send(c)` / `Recv(c)`) and re-check from the top when woken. `close` sets the flag
and is not a switch point. No direct hand-off to a waiting receiver (DOC-SPEC 15 "Channel
handoff" row): the interpreter queues and lets the next decision pick, and a hand-off that runs
the receiver next would change the order (decision BK-36).

**Channel object.** `agl-rt/src/chan.rs`: `{ id, cap, len, head, buf: [elem_size × cap],
closed, senders, receivers, release: fn(*mut u8) }`, allocated with the counted header and marked
at creation (DOC-SPEC 15 row). `id` is a per-program counter in creation order, the number the
deadlock report prints. Ids are never reused: the runtime keeps a program-wide channel counter and task counter (the
interpreter's `chans` and `tasks` indexes; `main` is task 0), separate from part 1's live-task
list, and each record carries its id. `Sender<T>` and `Receiver<T>` are each a pointer to a small counted *end*
(`{ chan, is_sender }`); copies of a handle share the end, so the end's count reaching zero is
"the last `Sender` (or `Receiver`) is released": it decrements the channel's `senders` (or
`receivers`), and the channel is freed, releasing buffered messages through `release`, when
both reach zero. A message is copied in and out by `memcpy` of the element's compiled size; it is
marked before it is queued (DOC-SPEC 10 rule 4, GT-17). A message type that holds a
`Sender` or a `Locked` (legal: DOC-SPEC 10 bans only `Receiver`s and functions) is refused under
BK-4 (`0080`, #734), so a buffered message never holds a handle.

**Channel lifetime.** The channel record has its own count, separate from the two end counts:
each end holds one, the pending-timer list holds one for each timer entry, and a waiting select
or `recv`/`send` holds one through its arm array or frame. The record is freed when that count
reaches zero, never while a timer is listed (a `Clock.after` channel has no `Sender` end, so
"both ends at zero" is not a free condition). A `select` keeps the arm handles it evaluated on entry
(`after(...)` temporaries included) until the select ends, after the chosen body, as the
interpreter does (`select.rs`, `_handle` dropped after `make`).

**Handles live to their scope's end** (DOC-SPEC 10 rule 1, IMP-20, BK-18, TK-10). `own.rs`
`releases_at_last_use` returns `false` for any type that is or holds a `Sender` or `Receiver`
(`Locked` too, for simplicity), transitively: a tuple, an `Option` or `List`, a record or enum
through its declared fields (`Named` walks its definition, not only type arguments), and a
function value whose captures may hold one: a closure literal stays when a capture's type holds a
handle; a function value from a call, a parameter or a field stays always, since its type does
not show its captures; a `Seq` follows the same rule. A closure literal capturing no handle still
releases at last use (`0033`'s copy count depends on it). So `0077`'s returned closure, the only holder of `tx`, keeps the
channel open to the end of `ping`'s scope. An assignment over a handle releases the old one there,
through a `mut` parameter too (TK-25, `0079`); a `_` in a destructure releases its part at once
(`0079`'s `lone`). A spawned task's captured handles are released when its
entry ends, before `agl_rt_task_end`'s decision, as the interpreter drops them.

**select.** The lowering evaluates the arms on entry in written order (guard, then channel,
capability, message; rule 3, 4) into a stack array of `{ chan, send, scope, slot }`, then calls
`agl_rt_select(arms, n, loc)`. The runtime does what `select.rs` does: one decision; no live arm →
returns `ELSE` (TK-22); loop: any live arm's scope cancelled → `CANCELLED` (TK-17); ready arms in
written order, one `index(n)` draw when n ≥ 2 (TK-16), the chosen arm's operation done in place
(a `recv` writes the message and a `Some`/`None` flag into its slot; a `send` reports
`Ok`/`Err(Closed)`); none ready → `State::Select` and re-check when woken. `select` is a return-trace site (AR-2): rule 5's
`Err(Closed)` bound by a `send` arm and rule 8's `Err(Cancelled)` start their trace at the `select`
(`1070`); `send`, `recv`, `read`, `with` are trace sites as calls are (`1071`). The compiled code then
branches to the arm's body; a `send` arm not chosen has its message released at the `select`'s
end, arm names at the body's end (TK-10).

**Timers** (TK-4, TK-11, TK-18). `io.clock.after(span)` makes a capacity-1 channel with a
pending timer (wake = now + span, the real monotonic clock, as `agl run` under the real `Io`) and
returns its `Receiver`; no `Sender` exists, and a pending timer counts as a live sender
(`no_sender` false). The runtime keeps the pending timers in creation order. Each decision first
fires every due timer in that order (pushes the `Instant`, clears the timer), dropping one whose
`Receiver` is gone (TK-18), then refreshes waiters. With nothing ready, the worker `nanosleep`s to
the earliest of sleepers and timers; with neither, it is a deadlock.

**Locked.** A counted cell `{ value slot, poisoned }`, its value marked at creation and on every
store (GT-17, GT-19). `read` checks cancellation, then poison, then returns a shared copy (count
up). `with` is emitted IR, not a runtime callback (BK-26/27: no Rust frame unwinds): a runtime call
does the cancel and poison checks and takes the value out, leaving the slot empty; the compiled
code `invoke`s the closure with it `mut`, then a runtime call stores it back. The landing pad
marks the cell poisoned and resumes the unwind (DOC-SPEC 15 `Locked` row, IMP-21); the slot stays
empty, so the value is released once, by the unwind, and the cell's own release skips an empty
slot. Neither `read` nor `with` is a switch point (TK-3); one worker means no lock is taken (D-73:
the only lock on user data would be this one).

**par_map** lowers as `map`: in order, on the calling task, no spawn and no draw. The interpreter
does the same (`coll.rs` 73), DOC-SPEC 11 makes parallel evaluation optional and requires the
result to equal `map`'s; spawning would draw and change the order (BK-36). D-77 makes its input
and results values that cross tasks, so the list is marked before the map and each result after
(`agl_rt_mark`), keeping the representation M:N would need, as part 1 does for spawn.

**`while let`** is lowered too (it was refused by the backend): the spec's idiom for reading a
channel is `while let Some(m) = rx.recv(io)? { … }` (DOC-SPEC 11 Channels), and `0071`, `0072`,
`0077`, `0079` use it. It lowers as `loop { match e { pat => body, _ => break } }`, with the
loop's strip check when its body has no switch point.

**`task.channel`** takes its message type from where its value goes, since the IR's `Expr::Std`
carries no type arguments: an expected `(Sender<T>, Receiver<T>)` (a `return` from a function of
that result type, a typed binding), or a `let` destructure that names at least one end (`(_, rx)`
compiles). With neither, as in `let (_, _) = task.channel<Int>(…)`, it stays refused (`0084`).

**Switch points in loops.** `emit/task.rs` `switches()` adds `send`, `recv`, `select` (a timer's
`recv` included), so a loop holding one has no strip check; `close`, `read`, `with` do not count.

**Deadlock** (AR-5 superseded for builds). `decide` finding nothing ready and no sleeper formats
the interpreter's report: header `<loc of main's wait>: deadlock: no task can run`, then one line
per blocked live task in id order: `` `main` `` or `task N (spawned at <loc>)`, ` waits at <loc> `,
and `to receive on channel N`, `to send on channel N`, `for task N to end`, `for the tasks of the
group opened at <loc>`, `to select: receive on channel N, send on channel M`. So each blocking
runtime call (`join`, group end, `send`, `recv`, `select`) and `spawn`, `group_open` take a static
`file:line:col` string. The process then flushes stdout and exits 101 at once without unwinding
the blocked tasks, like out of memory (BK-24): no stats file; `build_suite.rs` adds the deadlock
header to its direct-exit list. `agl run` runs no `defer` either: `1069`'s `main` defers a print
that neither mode prints (checked under `agl run`).

## Errors and recovery

No new diagnostics. Anything outside the scope keeps BK-4's `agl: … is not compiled yet`.
`agl: internal error` (status 4) only for runtime states the interpreter also calls internal (a
select drawing past its arms).

## Spec gaps

- DOC-SPEC 15 "Channel handoff" (receiver runs next), its select row ("polled in a shuffled
  order", channels locked in a global order), its `Locked` row (a lock) and DOC-SPEC 11's
  optional parallel `par_map`: BK-35 wins: the interpreter's order (written-order arms, one draw),
  no lock under one worker, `par_map` inline. BK-36, pinned by `0071` (a hand-off would run the
  consumer before `b sent 1`), `0074`, `0075`.
- Timers use the real clock under both modes, so which of two timers fires first is the same
  only when they are far apart; `0076` keeps 10 ms vs 500 ms. BK-35's "always matches" holds up
  to wall-clock races, as part 1 said for sleeps.
- A deadlock in a build (AR-5 said it would hang): reported as `agl run` does, exit 101 without
  unwinding, BK-37.

## Conformance plan

`agl-run` cases, expected output from `agl run` (written, red under the build suite now), run
under both modes (`live 0` where the run unwinds):

- `0071-build-channel-pipeline`: two producers, capacity 2, consumer loops to `None` when the
  producers' captured `Sender`s are released; full and empty waits.
- `0072-build-channel-closes-at-scope-end`: the producer's `tx`, last used by a closure called
  early, keeps the channel open until the producer ends (`closed` after `producer ends`). A
  scratch variant that closes at the last use prints `closed` first: the case discriminates.
- `0073-build-channel-closed`: `close` twice, `send` → `Closed`, drain then `None`, last
  `Receiver` gone → `Closed`, a cancelled `recv` (logged), `String`s left in a buffer released.
- `0074-build-select`: draws among ready arms, guards, `else`, unchosen `send` arm's `String`
  released, a select woken by a sender, a waiting select cancelled at group end (logged).
- `0075-build-locked-par-map`: two tasks `with` on a `Locked<List<String>>`, `read` copies,
  `par_map` equal to `map`.
- `0076-build-clock-after`: `after` alone waits (no deadlock), second `recv` `None`, ready channel
  beats a pending timer arm, timer arm when nothing comes, the sooner of two timers.
- `1068-build-locked-poisoned`: a trap in `with` inside a nested group; a watcher in the outer group
  logs `Poisoned`, then, cancelled, `Cancelled` from the same poisoned cell (TK-5); trap to `main`.
- `0077-build-closure-holds-sender`: a returned closure is `tx`'s only holder.
- `0078-build-select-arms`: entry order (logged), a false guard skips its channel expression, a
  closed channel is ready, `recv` arm binds `None`, `send` arm binds `Err(Closed)`.
- `0079-build-sender-overwritten`: assignment and `mut` parameter release (TK-25); `_` in a
  destructure.
- `1070-build-select-closed-trace`, `1071-build-send-closed-trace`: return traces.
- `0080-build-handle-message-not-built`: refused (BK-4, #734).
- `1069-build-deadlock-tasks`: report lines for receive, send, select, join by `main` and by a
  task; `main`'s `defer` does not run. The group-end line ("for the tasks of the group opened
  at") needs a cancelled task stuck in `join`, which no program reaches without another deadlock
  line first; a runtime unit test pins its text.
- `1008-deadlock`, `0029`, `0061`, `0069`, `0070` off `build-skip`.
- Runtime unit tests: TK-18 (a timer whose `Receiver` is gone is dropped), end counts, an empty
  `Locked` slot is not released twice.

## Seen, not filed

- `agl check <file>` outside a package only parses: rc 0 for a type error (`crates/agl/src/main.rs:421`; pre-existing, spec-reviewer).
- `agl build` refuses the pattern `Err(Refused(what))` when the error type is a union such as `Problem | Cancelled` ("the pattern `Refused` is not compiled yet").

## Not split

The design review suggested `Locked` and `par_map` as a slice of their own. Kept: the task that
started this slice names them, and they share the marking and runtime cell code with channels.

## Review

- spec-reviewer (design, 063c7f25): fix-then-ship. BLOCKER (timer channel freed while listed) and 6
  MAJOR (handle messages refused #734, transitive handle release, return-trace sites, select rule
  cases, TK-25 case, cancel-before-poison case) fixed in 1e9c647a; 3 MINOR fixed (BK-36/37,
  timer spacing, 1069 comment). Split of Locked/par_map declined (see Not split).
- spec-reviewer (review, bf138278): fix-then-ship. 3 MAJOR (eager ring allocation, uncovered
  refusals, task.channel rule misstated) fixed in 84568604..131c1432; MINOR BK-18/AR-5 records
  answered by BK-37 and BK-38; MINOR select rule 5 case added to 0078.
- rust-reviewer (review, bf138278): fix-then-ship. 6 MAJOR (out-of-bounds location read on
  deadlock, quadratic timers, racy unit test, while-let exit case, after-overflow case, end-count
  free test) and the closure-release and select-arm type gaps it saw fixed in 84568604..131c1432;
  2 MINOR fixed (cross-crate number pins, 0076 timer widened).
