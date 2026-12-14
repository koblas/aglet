# 729: resources moved into a literal under `agl build`

**Implements:** DOC-SPEC 10 rules 3, 5 and 7; DOC-SPEC 11 Groups rule 4; DOC-SPEC 15 Task group
row. **Pitfalls:** IMP-12 (`?` abandons), IMP-21 (trap unwinding), IMP-27 (storage crossing
tasks). **Status:** built

## Scope

`agl build` compiles a function literal that takes a resource (`Lambda.takes`, NS-9): the literal
written directly as the argument of `spawn`, `group`, `within` or `shielded` that finishes, gives
away or (in `spawn`) only uses an outer resource. Today `closure()` refuses every such literal
(`closure.rs:279`, "a lambda that takes a resource"), so `group`, `within` and `shielded` are
refused too; the guard is one, so this slice builds all four, a case each. The resource is
finished or abandoned exactly once on every path: normal end, `?`/cancellation, a trap in the
literal, and a spawn that raises `OutOfMemory`. `0065-build-spawn-resource-not-built` leaves
`build-skip` (name kept, decision C-6; its BK-4 comment is rewritten).

Not here: Group.lines/chunks (#744), streams (#743), foreign and simulated-fs resources (#736).

**A task result never holds a resource.** DOC-SPEC 6 (Type arguments, rev841 line 582) accepts a
resource type argument only by a resource type, by a function whose signature uses the parameter
only inside resource types' arguments, by `testing.handle`, `Option` and `Result`. `spawn<T>`
uses `T` in `fn(Io) -> T` and `Task<T>`, neither a resource type, so `T = Upload` or
`T = Option<Upload>` is `resource-storage-forbidden`; the checker already rejects both. The
issue's "unjoined task result holding a resource" therefore has no program: pinned by a rejecting
check case and decision BK-45, not by a build case. `agl_rt_group_end`'s release of unjoined
results (TK-10) stays as it is.

## Design

**Environment.** A closure environment is `{ i64 count, ptr drop, captures... }`. A literal with
takes gets one more field after `drop`: `i8 taken`, 0 when made. Captures in `l.takes` are
**moved** into the environment, not retained: the outer slot is dead after the literal is made
(own.rs already counts `l.takes` as given away at that point; the outer frame emits no abandon
for it and no drop flag unless a path merge needs one, as for any `take`). A lent capture of a
resource in a `group`/`within`/`shielded` literal stays an ordinary capture, retained and
released by it like any capture (see Departures).

**First call.** The literal's body starts by loading each taken capture from the environment into
its own frame slot as an owned local, then stores `taken = 1`. From there the literal's frame owns
it and the existing machinery of design 712 applies unchanged: finish by a `take self` method,
abandon at scope end (rule 3), abandon on a `?` exit or `Err(Cancelled)` (rule 5), abandon in the
`invoke` pad on a trap (BK-29, BK-30). A literal with takes is called at most once (rule 7).
Every spawned task runs its entry even when cancelled before it starts (`sched.rs` `start`), so
the call is skipped only when something traps between making the closure and calling it: a
spawn that raises `OutOfMemory`, or the call-depth trap at the opener's push (`group`,
`task.rs:175`; `within`/`shielded` through `apply_at`, `closure.rs:427`). The task entry's
`%deep` branch cannot trap a literal with takes: a task starts at depth 0. On each of these the
owner of the closure is released (the opener's pad, the `nospawn` branch), the count reaches
zero with `taken == 0`, and the environment abandons the resource.

A resource made outside a group reaches a task through two literals: the outer frame moves it
into the group literal's environment, that literal's frame moves it into the spawn literal's
environment, and the task's frame owns it from its call. Each hop is the same move.

**Environment drop.** The drop helper of an environment with takes (`Helper::EnvDrop`, extended)
releases the counted captures as now and, when `taken == 0`, abandons each taken capture by its
type's abandon action, newest capture first. It is emitted whenever the captures are counted or a
taken capture has an abandon action with any effect (a counted field), else `null` as now.

**Spawn `OutOfMemory`.** `agl_rt_spawn` returns null and has written the report; the `nospawn`
branch releases the spawner's owner of the closure (already there), and the task never held one.
The count reaches zero, the environment drop runs with `taken == 0` and abandons the resource in
the spawning task, then `raise` unwinds it (DOC-SPEC 15 Task group row). Under `agl run` the
abandon is silent for a user resource, so output matches; the leak check sees it.

**Crossing.** `cross_env` marks the environment's counted storage as crossing (GT-8). A taken
resource's counted fields are reached through the environment drop's walk the same way, so they
are marked too; the builder checks `cross_env` walks the extended layout and does not read
`taken` as a pointer.

## Errors and recovery

No new diagnostic. The only `NotCompiled` text removed is "a lambda that takes a resource".

## Spec gaps

- **BK-45** A task's result never holds a resource: `spawn<T>` with a resource in `T` is
  `resource-storage-forbidden` (DOC-SPEC 6 Type arguments for a resource type argument; DOC-SPEC
  10 rule 6 for one that holds a resource, such as `Option<Upload>`). The group-end abandon of
  such a result has no program; `check/1532-spawn-result-resource` pins the rejection.
- **BK-46** A taken capture moves into the environment and into the literal's frame at its one
  call; the environment abandons it only if that call never happens (spawn `OutOfMemory`, the
  call-depth trap at the opener's push). The abandon runs in the trapping task
  after the report is written, and nothing a user resource does is visible; pinned by
  `1084-build-spawn-resource-out-of-memory`, `1085-build-group-literal-depth-trap`,
  `1087-build-within-literal-depth-trap` and `1088-build-shielded-literal-depth-trap`.

## Conformance plan

Each resource has counted fields (`String`, `List<String>`), so a missed abandon leaves `live > 0`
and a double abandon trips `agl: count error` in `build_suite`. Each prints which path ran.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0065-build-spawn-resource-not-built` | accepts (leaves build-skip) | moved into a task, finished there |
| `agl-run/0101-build-spawn-resource-used-only` | accepts | a task that only reads a no-`requires` resource abandons it at its end |
| `agl-run/0102-build-group-literal-takes-resource` | accepts | `group`, `within`, `shielded` literals finish an outer resource; a lent one stays the caller's and is finished after; a literal that finishes on one branch and only reads on the other abandons it at its end |
| `agl-run/0103-build-spawn-resource-cancelled` | accepts | a task holding a resource cancelled at group end before it ever ran, one cancelled mid-sleep by `cancel`, and a `within` literal cancelled by its deadline: each abandons on the `?` exit |
| `agl-run/0104-build-resource-through-group-into-task` | accepts | a resource made in `main` moves through a `group` literal into a `spawn` literal and is finished in the task |
| `agl-run/1082-build-spawn-resource-task-traps` | rejects (trap, 101) | a task traps while holding a taken resource; pad abandons it |
| `agl-run/1083-build-group-literal-resource-traps` | rejects (trap, 101) | a `group` literal traps after taking an outer resource, beside a lent one with counted fields (a wrong abandon of the lent one is a count error) |
| `agl-run/1084-build-spawn-resource-out-of-memory` | rejects (trap, 101) | the 1,025th spawn takes a resource and raises `OutOfMemory`; the environment abandons it |
| `agl-run/1085-build-group-literal-depth-trap` | rejects (trap, 101) | the call-depth trap at a `group` push, before its literal runs; the environment abandons two taken resources (one with no counted field) and releases a lent `String` once (the mask selects) |
| `agl-run/1087-build-within-literal-depth-trap` | rejects (trap, 101) | the call-depth trap at a `within` push (`apply_at`), before its literal runs |
| `agl-run/1088-build-shielded-literal-depth-trap` | rejects (trap, 101) | the same at a `shielded` push |
| `agl-run/1086-build-task-resource-body-traps` | rejects (trap, 101) | the group body traps while a sleeping task holds a taken resource; the task is cancelled and its `?` exit abandons it |
| `run/0021-sim-task-resource-cancelled` | accepts, seed 0 | two tasks each take a resource, one sleeps and is cancelled at group end; output and trace compared in both builds (`sim_suite` has no leak check: the leaks are pinned by the `agl-run` cases) |
| `check/1532-spawn-result-resource` | rejects | `spawn` whose task returns `Option<Upload>`: `resource-storage-forbidden` (accepting side: every `spawn` of plain data, e.g. `agl-run/0055`) |

## Seen, not filed

- `agl check <file>.agl` on a lone file exits 0 with no diagnostics, even for a file with an error.
- `resource-storage-forbidden`'s text says "only `Option` and `Result` may hold one" while
  rejecting `spawn`'s `T = Option<Upload>`.
- `0065`'s resource fields are literals (`"x"`, `["p"]`), so a leak there may not show; `0104`
  covers the same path with fields built at run time.
- Spec conflict, ruling asked: Groups rule 3's "join inside `io.within`" cannot be written, as a
  closure cannot capture a `Task` (#746, TK-26).

## Departures in the build

- A lent resource capture of a `group`/`within`/`shielded` literal is retained into the
  environment and released by it like any capture (BK-15): the IR carries no resource flag on a
  value type, and retain plus release balances (`1083` shows no count error, `live 0`).
- `Helper::TakenEnvDrop(mask)` instead of an extended `EnvDrop`, which Seq environments share at a
  fixed tuple offset. A literal that takes past its 64th capture is refused with `NotCompiled`.
- own.rs, task.rs and agl-rt are unchanged: `closure()` zeroes the outer slot after the move, so
  later releases of it are no-ops, and the existing release paths (`nospawn`, the entry's
  `trapped`, the opener's pad) drop the environment's last owner when the literal never runs.

## Review

- spec-reviewer (design, note draft): fix-then-ship — 6 MAJOR (depth-trap path, group→spawn chain,
  trap outside the literal, cancel in a non-spawn literal, run/ case cannot see leaks, never-run
  task) and 3 MINOR fixed in the note
- spec-reviewer (review, 531612f3): fix-then-ship — 1 MAJOR (0103 never-ran task) and 3 MINOR
  (mask, within/shielded depth cases, note accuracy) fixed in 8e78f383 and 45db54c4
- rust-reviewer (review, 531612f3): fix-then-ship — 3 MAJOR (test gaps: mask encoder, untaken
  mask, null-drop arm) and 2 MINOR (`env_first`, encoder duplication) fixed in 8e78f383
