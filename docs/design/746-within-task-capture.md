# 746: a `within` or `shielded` literal may capture a `Task`

**Implements:** DOC-SPEC 8 (Second-class values), DOC-SPEC 10 rule 7, DOC-SPEC 11 (Groups rule 3,
Cancellation and deadlines), as amended by the user's ruling on #746. **Pitfalls:** IMP-8, IMP-18,
IMP-19. **Status:** built

## Ruling

User, 14 Dec 2026, #746: option A. A function literal written directly as the argument of `within`
or `shielded` may capture a `Task` from its surroundings, as it may a resource, so `t.join()`
inside `io.within` is the timed wait Groups rule 3 describes. The user also ruled "Yes, amend
INV-2": the exception covers `Task` only, and only those two literal kinds. The spec doc is not
edited here; the replacement text is under *Spec text to propose*.

## Scope

- Checker: the exception, the linearity of a captured task, and the still-forbidden forms.
- `agl run` and `agl build`: the issue's example runs and matches in both builds, for a task that
  finishes in time, one that outlives the deadline, an outer scope cancelled, and a trap in the task.
- Not here: capturing `Io`, `Group` or any other capability (still banned everywhere); a `Task`
  method taking a duration (option B, not chosen).

## Design

**Checker** (`agl-check/src/types/infer/capture.rs`). `report_capture` today exempts only a
resource on a scoped path. Add: when the resolved type is `Task<_>` (prelude `Task`, not any other
second-class type), call a variant of `scoped_path` that accepts only `Io.within` and
`Io.shielded` callees (not `group`, not `spawn`) for every closure from the capturing one to the
innermost. `Tri::Yes` returns with no error and records the literals in `lin.scoped` as today;
`Tri::Unknown` behaves as for resources; `Tri::No` falls through to
`closure-capability-capture-forbidden`, unchanged. `member.rs` keeps `scoped_callees` as is; the
`Task` path filters `spawn == false` and checks the callee is not `group` (a second flag, or a
separate map, `task_callees`, holding only within/shielded; builder's choice, simplest wins).

**Linearity** (`linear.rs`). A task is already linear (`join` takes it, E0501; check/1188).
`captures_of` must list a captured `Task` (confirm `holds_or_may` covers it; extend if not), so
rule 7 applies: a literal that takes `t` on some path (`join`, `cancel`, or a `take` argument)
takes it, and a later use of `t` is E0501; one that only reads it (passes it by read to a
helper) lends it, and `t` is live after. A borrowed task (`t: Task<_>` parameter) joined inside
the literal is `resource-loan-consumed`, as outside one (DOC-SPEC 10). A task neither joined nor
taken stays the group's, as today (Groups rule 4). A literal returning `t` (`Timed<Task<_>>`)
stays rejected by the existing storage/closure-result rule.

**Join forwards cancellation (both builds).** Today neither build's `join` sets the joined task's
flag: a join's wait is ready only when the task is done (`agl-interp` `sched.rs:511`, `agl-rt`
`sched.rs:144`, `:1344`), and cancellation reaches the task only through the scope tree. A
`within` scope opened in a group body is a *sibling* of the task's scope, so its deadline never
reaches the task: the run would hang. Groups rule 3 requires "If the waiting scope is cancelled
first, `join` sets the task's cancellation flag and keeps waiting." Implement exactly that in
both schedulers: when a scope is cancelled (deadline passed or cancel propagated), every task
blocked in a `join` whose wait scope is that scope or under it sets its joined task's
cancellation flag (propagating into that task's own scopes as a scope cancel does), and stays
blocked until the task is done. This is part of the cancellation step itself, **not a scheduler
draw**: it happens in the same step that cancels the scope, so the seeded traces stay equal
(BK-48). A `shielded` scope stops it as it stops any cancel.

**Interpreter** (`agl-interp`). Closures capture by value; a captured task handle needs no
change. `join` already waits in the running scope (the `within`/`shielded` scope inside the
literal); add the forward above.

**`agl build`** (`agl-llvm`, `agl-rt`). Two changes:
1. *Capture.* A task captured by the literal goes in the literal's env like any capture; a taken
   one moves in with BK-46's `taken` flag, a lent one is an ordinary capture. Task handles are
   whatever `emit/closure.rs` needs to hold one (no new refcount rule if the handle is plain).
2. *Wait scope and forward.* BK-43 makes a compiled `join` wait in the joined task's group
   scope, justified by "a closure cannot capture a `Task`". That is now false. Compiled `join`
   waits in the running scope (`agl_rt_join` takes the caller's current scope), as `agl-interp`,
   so its deadlines are offered and the forward above fires from it. Group end, `each` and
   `select` keep BK-43.

## Errors and recovery

Only existing codes. `closure-capability-capture-forbidden` once per binding and closure, at the
name, for every form below. E0501 for a use after a literal that took the task. No new cascades:
the accepted capture adds no diagnostic, and a rejected one keeps today's recovery.

## Spec gaps

- **Lent or taken (BK-47).** Not a gap but part of the ruling: DOC-SPEC 10 says "`Task` follows
  rule 1 and no other", so rule 7 is extended to tasks by the amendment. Reading, as the
  coordinator relayed from the user: taken when the literal joins, cancels or gives it away on
  some path; otherwise lent. Keeps INV-2's purpose (the task
  stays on the stack of the scope that made it; the literal runs once, before the call returns) and
  INV-5 (no second live handle after a join).
- **Which literals (TK-27).** Only a literal directly the argument of `within`/`shielded`, through
  nested such literals. `group` and `spawn` literals keep the ban: `spawn` would send the task to
  another task, and the user's ruling names only `within`/`shielded`.
- **Join's forward and wait scope (BK-48).** A join whose wait scope is cancelled sets the joined
  task's flag in the same step, no draw, in both builds; compiled `join` waits in the running
  scope. Supersedes BK-43 for `join` only. TK-26 is closed by the ruling (follow-up row TK-27).

## Spec text to propose (for the user; not applied)

- **INV-2** (DOC-NOTES): "Capabilities and tasks are never stored or sent, and never captured,
  except that a function literal written directly as the argument of `within` or `shielded` may
  capture a `Task`." Depends-on column unchanged.
- **D-14** (DOC-NOTES): "Capabilities and tasks are second-class. Closures never capture a
  capability; only a `within` or `shielded` literal may capture a `Task`."
- **DOC-SPEC 5, Closures**: "A closure captures by value, and only plain values and handles,
  apart from the `Task` a `within` or `shielded` literal may capture (section 8). A function
  literal may use a resource only where section 10 allows." First bullet: "It must not capture a
  capability (closure-capability-capture-forbidden)."  (unchanged; a `Task` is not a capability.)
- **IMP-8** (DOC-NOTES): "... and reject a closure whose free variables include one, except a
  `Task` captured by a literal written directly as the argument of `within` or `shielded`."
- **DOC-SPEC 8, Second-class values**, third bullet: "A closure must not capture one
  (closure-capability-capture-forbidden), except that a function literal written directly as the
  argument of `within` or `shielded` may capture a `Task`, which it takes or borrows as DOC-SPEC 10,
  rule 7 says for a resource. That literal runs once, in the calling task, before the call returns.
  A closure that needs authority declares a parameter for it, as in
  `g.spawn(fn(t) { fetch(t, url) })`."
- **DOC-SPEC 10, rule 7**, new last sentence: "A `Task` captured by a `within` or `shielded`
  literal (section 8) follows the same rule: joining or cancelling it takes it."
- **DOC-SPEC 10**, the `Task` sentence: "`Task` follows rule 1, and rule 7 for the capture section
  8 allows: `join` and `cancel` take it, and a task left unjoined is handled by its group (section
  11)." 
- **DOC-SPEC 11, Groups rule 3**, the timed-wait sentence: "To wait for a limited time, join inside
  `io.within`, whose literal may capture the task: `io.within(limit, fn(w) { t.join() })`. At the
  deadline the task is cancelled, `join` keeps waiting until it stops, and `within` yields
  `TimedOut`." Rule 3's `join` sentence is unchanged; the forward it describes is what both builds
  now do.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0156-within-task-capture | accepts | join in a `within` literal; join in a `shielded` literal; join in a `within` literal nested in another; `t` passed by read to a helper in the literal, joined after (lent); `t: take Task<Int>` parameter joined in the literal (BK-47, TK-27) |
| check/1533-task-capture-forbidden | rejects | `closure-capability-capture-forbidden` for: literal stored in a `let` then passed; a plain closure nested in a `within` literal; a `spawn` literal; a `group` literal; a `within` literal inside a `spawn` literal; a `within` literal inside a `group` literal (path rule); an `isolate` literal; a `within` literal capturing `g.io`/`io`. Storage error for `fn(w) { t }` (task escaping as `Timed<Task<Int>>`). E0501 for `t` used after a literal that joined it, and after one that cancelled it, and after one that joins on only one path. `resource-loan-consumed` for a borrowed `t: Task<Int>` joined in the literal |
| agl-run/0105-within-join-finished | accepts | prints the `Finished` value: task done before the deadline |
| agl-run/0106-within-join-timed-out | accepts | task loops on `sleep` until cancelled, prints on `Err(Cancelled)`; join forwards the cancel; `TimedOut` (BK-48) |
| agl-run/0107-within-join-outer-cancelled | accepts | inner `within` (long) joining inside an outer `within` (short): the forward reaches the task, it prints its cancel and returns; inner `Finished(v)`, outer `TimedOut`. Also a `shielded` join under a cancelled outer scope: the shield stops the join's forward, but the task's own group scope is under the outer scope, so the task is cancelled through the tree; expected task output stated in the case's comment |
| agl-run/1089-within-join-trap | rejects | trap in the task re-raised by the join inside `within` |
| run/0022-within-join-seeded | accepts | seeded: timed join with timed-out and finished arms; both builds' traces and elapsed time match (BK-48) |

## Seen, not filed

- `io.within(limit: …, body: …)` with named arguments gives `call-arguments-mismatch` (pre-existing).
- DOC-NOTES D-15 says "`Task` is not linear", which contradicts DOC-SPEC 10 ("`join` and `cancel` take it").

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR (join forward missing in both builds; cancel takes; spec text for DOC-SPEC 5/10 and IMP-8; missing cases) and 2 MINOR fixed in the note
- spec-reviewer (review, 04173d05): fix-then-ship — 1 MAJOR (task-capture cascade in `captures_of`) fixed in 0a12ced2; MINOR run coverage added (agl-run/0108, check/1533 shapes); MINOR TK-26/BK-43 pointers not applied (rows add-only; TK-27 and BK-48 name what they close and supersede)
- rust-reviewer (review, 04173d05): fix-then-ship — same MAJOR fixed in 0a12ced2; MINOR forward duplicated the cancel path, merged in 0a12ced2; MINOR `runs_in` restore coverage added (agl-run/0108; a restore after a normal nested `group` exit has no observable)
- Departure from the note: compiled `join` reads a per-task `runs_in` instead of taking the scope as an argument, so a join in a helper also waits in the running scope (run/0023)
