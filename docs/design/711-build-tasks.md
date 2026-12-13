# 711: compile tasks and the green-thread scheduler (part 1 of #711)

**Implements:** DOC-SPEC 11 (Groups rules 1–5, Cancellation, Scheduling), DOC-SPEC 9 (`OutOfMemory`
from spawn), DOC-SPEC 10 rule 4 (crossing tasks), DOC-SPEC 15 lowering rows Loop, Counts, Value
crossing tasks, Task group, Trap. **Pitfalls:** IMP-16, IMP-19, IMP-21. **Status:** built

## Scope

Under `agl build`: `io.group`, `Group.spawn`, `Task.join`, `Task.cancel`, `Io.checkpoint`,
cancellation through join and group end, a trap inside a task, `Clock.sleep` as a switch point,
the loop preemption check, counts on storage that crosses tasks. `0005-tasks-seed-zero` leaves
`build-skip`.

Still refused under BK-4 (part 2 or later): channels (`Sender`, `Receiver`, `Clock.after`),
`select`, `par_map`, `Locked`, `task.each`, `Group.lines`/`chunks`, `within`, `shielded`,
`isolate`, and a spawn that captures a resource or whose task result holds one (DOC-SPEC 10
rule 7; deferred #729). `1008-deadlock` and `0029-build-par-map-not-built` stay on the skip list.

## Design

**Schedule = `agl run`'s, bit for bit.** BK-4 says a build never differs from `agl run`, and AR-11
pins `agl run` to seed 0 (`0005` shows one interleaving). So the runtime is one worker thread
(M:1), not the spike's M:N work-stealing scheduler. `agl-rt/src/sched.rs` ports the interpreter's
`World::decide` (`agl-interp/src/sched.rs:383`): ready tasks listed in id order, one
`index(n)` draw of SplitMix64 seeded 0 (port of `world.rs` `SplitMix64`, rejection sampling
included) only when two or more are ready (TK-2). A decision runs where the interpreter runs one:
before the effect of every switch point (TK-3: `Console` calls, `checkpoint`, `sleep`, `join`),
every wait and re-wait (`join`, group end), every task end. Spawn is not a switch point; a new task
starts Ready (`start_task`). Three or more ready tasks exercise `index(n)`'s rejection loop; a
group end that finds every task done draws nothing. Woken calls re-check cancellation first (TK-5). With no task ready and
a sleeper pending, the worker `nanosleep`s to the earliest wake (as `wait_until` does under the
real `Io`); none pending is a deadlock, which this slice can reach only through a bug (no channels)
and reports as `agl: internal error` status 4. "Bit for bit" holds up to wall-clock timing:
when sleeps overlap, which wakes are due at one decision depends on the host, as under `agl run`.

**Scopes.** The runtime keeps the scope tree (DOC-SPEC 11 Cancellation): `main`'s root, a child
per group and per spawned task, each with a cancelled flag and its parent. A capability value
(`Io`, the group's `g.io`, a task's `t`) is the pointer to its scope (DOC-SPEC 15 Capability row),
so every switch-point call checks the scope it was made through, walking up to the root. Cancelling
a scope cancels its descendants (a nested group's grandchild included). `join` in a cancelled scope
sets the joined task's flag and keeps waiting, returning the task's own result (rule 3).

**Tasks and stacks** (D-72, GT-12). Context switch: the spike's `arch.rs` (aarch64 and x86-64
naked asm), ported into `agl-rt`. Each task gets an `mmap` reservation of `agl_stack_bytes` (the
size `main` already runs on) with its lowest page `PROT_NONE`; untouched pages cost nothing
(16 KiB idle measured). At most 1,024 live spawned tasks (TK-13): the 1,025th, or a failed `mmap`
(D-75), raises `OutOfMemory` in the spawning task. `agl_rt_spawn` returns a status and the compiled
caller raises (BK-26: no Rust frame unwinds). A stack is unmapped when its task ends and has been
switched away from for good.

**Per-task runtime state.** The shadow stack (BK-6), call depth (D-80), the pending-trap flag
(BK-27) and the trap report buffer move from statics into a task record that the switch swaps in.
`main` is task 0.

**Lowering.** `Group.spawn(f)` → `agl_rt_spawn(group, entry, env)` where `entry` is an emitted IR
function per spawn site: it `invoke`s the closure and catches (a catch point, like `main`'s
driver), stores the result or the trap in the task record, releases what it holds, and calls
`agl_rt_task_end` (never returns). `io.group(body)` is a catch point (GT-13): the body is
`invoke`d; normal or caught, ordinary code then runs rule 4 (cancel unjoined, wait for all, release
unjoined results, TK-10) or rule 5 (cancel the group, wait), then returns the value, re-raises the
body's trap, or raises the first task trap (TK-7). `join` yields, then waits; a trapped task's trap
is raised in the joiner (TK-6). When a task traps, its entry cancels the group's scope at once and
keeps the trap as the group's failure if it is the first to end so (`finish`, `sched.rs:851`), so
the body's next switch point gets `Err(Cancelled)` and sleepers wake. Both group-end paths release
unjoined results; rule 5's path releases nothing of the body, whose frames the unwind released. No switch point is emitted on a cleanup pad.

**Trap report.** BK-25 writes the report at the raise. With tasks, TK-7 lets the body's trap win
over a task's, so a task's report must not be written yet. Change: the raise formats the report
into the running task's buffer (from its shadow stack); `main`'s driver writes the buffer it ends
with. A re-raise (group end, or `join` of a trapped task, TK-6) moves the trapped task's buffer to
the raising task and writes nothing; it is never re-formatted from the joiner's shadow stack. Output for a program
with no tasks is unchanged.

**Preemption check** (GT-3). Every loop whose body has no switch point loads the running task's
`preempt` byte once per strip of at most 4096 iterations (inner counter; dropped where the range
proves ≤ 4096 trips) and calls `agl_rt_preempt` when set. Under M:1 nothing sets it: a yield there
would reorder output against `agl run`, and DOC-SPEC 11 says the yield "is not observable". The
monitor thread of GT-4 comes with several workers (deferred issue).

**Counts across tasks** (GT-7, GT-8). A spawn's captured environment and a task's result cross.
Before crossing, the compiler calls `agl_rt_mark` on each counted value, following DOC-SPEC 15's
"Value crossing tasks" row: storage with several owners is marked together with everything it
reaches; a value with one owner moves untouched, but nested storage with a count above one is
marked with everything it reaches (GT-8); a write in place into marked storage (`push`, map
insert, field write) marks what it stores (GT-7). Bit 63 is the mark; a bit-62 static object is
never marked or walked. agl-rt unit tests pin each of the three rules. Count ops test bit 63 and use `atomicrmw` when set; uniqueness
masks it. One worker means no race yet, but the representation is the one M:N needs. `Task<T>`
joins `releases_at_last_use`'s handle exclusion (`own.rs:118`): released at its group's end.

**Departure from `agl run`** (BK-24): `agl run` charges each task's host stack to the heap limit
and traps `OutOfMemory` for many deep tasks (TK-13); the build has no heap limit, so the same
program runs. Likewise `agl run` runs a task on a 256 MiB host thread and traps `StackOverflow`
("nested too deeply for the interpreter's stack") when that runs out, often before the `calls`
limit; a compiled task traps only at the `calls` limit (D-80), as `main` does under both (BK-34).
The 1,024-task cap and an unmappable stack still raise `OutOfMemory`. Stacks are
mapped `MAP_NORESERVE` where the host has it, so 1,024 reservations of the `stack` limit do not
need committed memory.

## Errors and recovery

No new diagnostics. Anything outside the scope keeps BK-4's `agl: … is not compiled yet`, status 2.
Runtime faults that cannot be traps (switch while unwinding, GT-13; `munmap` failure) print
`agl: internal error: …` and exit 4.

## Spec gaps

- Conflict, not gap: DOC-SPEC 11 says a compiled loop yields when another task waits; BK-4 + AR-11
  require `agl run`'s output. Interim: M:1, the check never fires. BK-32, ruling #728.
- Where a task trap's report is written (TK-7 vs BK-25): BK-33.
- Task stack size = `agl_stack_bytes`, guard page, unmapped at task end: BK-34.

## Conformance plan

`agl-run` cases, run under both `agl run` and `agl build` (build suite):

- `0005-tasks-seed-zero` off `build-skip`.
- `00NN-build-three-tasks-draw`: three tasks printing three lines each (`index(3)`, decisions
  at task end, a group end with every task done).
- `00NN-build-tasks-join-values`: tasks returning `String` and `List<String>`, captured `String`,
  joined; zero-leak.
- `00NN-build-group-end-cancels`: an unjoined task blocked in `checkpoint`/`print` gets
  `Err(Cancelled)`; `task.cancel`; unjoined `String` result released.
- `00NN-build-pure-loop-beside-printer`: a 100,000-iteration pure loop in one task, another
  printing; output equals `agl run`.
- `00NN-build-sleep-in-tasks`: two tasks sleeping 0 ms and 300 ms print in wake order.
- `00NN-build-nested-group-cancel`: a task opens a group whose task sleeps 5 s; the outer body
  returns early, unjoined, so the grandchild's sleep gives `Err(Cancelled)` at once; a `join`
  in the cancelled scope returns the task's own result.
- `10NN-build-trap-in-task`: a task traps while the body prints after a yield; the body's print
  gets `Err(Cancelled)`, a sleeping sibling wakes; body returns a `String`; report, status 101,
  zero-leak.
- `10NN-build-join-trapped-task`: TK-6.
- `10NN-build-body-trap-beats-task-trap`: TK-7.
- `10NN-build-task-limit`: 1,025 live tasks → `OutOfMemory`.
- Refusals (BK-4), each in `build-skip`: `0061-build-channel-not-built` to `0065-build-spawn-resource-not-built` (`-within-not-built`,
  `-isolate-not-built`, `-each-not-built`).

## Seen, not filed

- `Console` as a parameter type is refused under `agl build` (#730, filed: false reject).

## Review

- spec-reviewer (design): fix-then-ship. 6 MAJOR fixed in the note (task trap cancels the group at
  once; scope tree; resources across tasks refused, #729; preemption is a spec conflict, ruling
  #728; sleep case gap and three-task draw case; full marking rules). 3 MINOR fixed (join moves
  the task's report; refusal cases; BK-24 departure named).
- spec-reviewer (review, 7bc65c99): fix-then-ship. BLOCKER (deep recursion in a task: `agl run`
  traps on its 224 MiB host stack, the build only at `calls`) recorded as a departure in BK-34 and
  pinned by `build_deep_task_reaches_the_calls_limit`; MAJOR (BK-32..34 missing) fixed in cda01434;
  MINOR refusal cases added (0067..0070) in a6125560; MINOR D-75 path pinned by a unit test; GT-3
  conformance case not added (unobservable under M:1, emit unit tests pin it). Out of slice: #730.
- rust-reviewer (review, 7bc65c99): fix-then-ship. 3 MAJOR (switch, tree marking and scheduler
  unit tests) and 2 MINOR (free at join, per-call marking) fixed in b54268f4..3b4a6de9; stack reuse
  deferred (#731).
