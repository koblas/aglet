# 771: a leaving deferred call drops the value of the exit it replaces

**Implements:** DOC-SPEC 10 "Resources" rule 4 and "Defer", with ST-14. **Status:** built

## Scope

A deferred call that leaves its block (`defer pass(if c { return None } else { 1 })`) replaces
the exit that ran it (ST-14). The value that exit carried (`return Some(s)`, or a branch block's
tail value) is then never delivered: it is dropped. When it holds a `requires` resource, that is a
resource not finished on a normal path, and the checker must reject it
(resource-value-not-finished, E0500). Today it accepts (#771): the walk of `return Some(s)`
marks `s` given away before the deferred calls run, and nothing checks the value afterwards.

Only the checker changes. `agl run` and `agl build` already behave as ST-14 and BK-57 say.

## Design

All in `crates/agl-check/src/types/infer/linear.rs`.

- **Exits with a value.** `return v` (`ReturnStmt`), and a branch block's normal end whose tail is
  its value (`block()` walked with `tail != Use::Read`). A function body with statements has no
  tail value (`call-return-missing`), so a body's own tail cannot be replaced.
- **What a value carries.** Decided from the value's syntax, never from the exit's type, and never
  from "a slot went dead while `v` was walked" (a `take self` finishing call such as `s.finish()`
  also kills the slot). `carries(v)`, after parentheses, returns the resource places and sources
  that reach the caller through `v`:
  - a place (`s`, `self.a`) naming a slot that must be finished (`o.must && !o.quiet`) and that was
    live in `st` before the value was walked or was made while it was walked (a `let` in a branch
    block, a `match` arm binding), its group not in `reported` after the walk: that slot (a slot
    finished or given away earlier is E0501's, not a dropped value). `carries` runs after the walk;
  - a tuple literal, or a call to a `Some`/`Ok`/`Err` variant: the union over its elements or
    arguments;
  - an `if`, `match` or block: the union over its value branches (tail expressions, arm bodies);
  - any other call or `?` whose node is in `lin.temps` (a record constructor of a resource type,
    or a function returning one): that node, as a source;
  - anything else (`s.finish()`, `None`, a literal): nothing.

  So `return Some(s)`, `return Ok(Some(w))`, `return Some(Sink("x"))` carry; `return None`,
  `return s.finish()`, `return Some(Sink("x").finish())`, `return (s.finish(), None)` do not.
- **The stack.** A new `carrying: Vec<(usize, Option<Carried>)>` beside `exiting`. Before an
  exit's `run_defers`, push `(self.exiting.len(), carried)`, where `carried` is the value node and
  the slots `carries` found (`None` when it found nothing); pop after. Entry `n` is replaced
  exactly when the deferred call running at `exiting[n]` is left.
- **The leaving exit.** In the `ReturnStmt`, `BreakStmt` and `ContinueStmt` arms, before their own
  `run_defers`, when `self.exiting` is not empty: the deferred calls this exit leaves are every
  entry of `exiting` for `return`, and for `break`/`continue` those whose scope `k` is at or
  deeper than the target loop's depth (`k >= depth`). A loop inside the deferred argument is
  deeper than every running call's `k`, so its `break` leaves none. Every `carrying` entry whose
  `n` names a left call is replaced, and each one that carries is reported. This covers nested
  defers: with `defer pass(if d { defer pass(if c { return None } else { 1 }); 2 } else { 3 })`
  before `return Some(s)`, the inner `return` leaves both calls, so `Some(s)` is reported.
- **No revival.** The slots moved into the dropped value stay given away. Re-marking `s` live so
  `leave` reports it would be wrong for `break`: with `s` declared outside the `for` and the
  deferred `break` replacing `return Some(s)`, the break's `leave` covers only the loop's scopes,
  so a revived `s` would flow past the loop and `s.finish()` there would be accepted.
- **Report.** Modelled on `drop_temp`: code `resource-value-not-finished`, gated on `self.report`,
  once per value node (a seen set, so a loop body walked twice reports once). Primary span: the
  replaced exit's value (`Some(s)`). Message: "this `Option<Sink>` holds a value that must be
  finished, and is dropped when a deferred call leaves before it is returned: finish it before the
  exit, or keep `return`, `break` and `continue` out of the deferred call". Related span: the
  leaving `return`/`break`/`continue`, "this leaves the deferred call, so the value is dropped".
  The groups of the slots `carries` found go into `reported` (only when `self.report` is set, so a
  silent walk such as RS-22's `takes` suppresses nothing), so a later use of one on that path
  is not a second diagnostic: same root cause.
- **Failure exits do not fire.** A deferred `?` that fails and a trap (`assert false`, `todo`) are
  failure exits (rule 5): the abandon action runs, which is allowed. Only `return`, `break` and
  `continue` fire.

## Errors and recovery

One E0500 per dropped value, at the value, related at the leaving exit. The slots under it stay
given away and their groups are marked reported: no E0500 for them at the leaving exit and no
E0501 at a later use (1544 `outside` blesses only the E0500 at `Ok(Some(w))`; today it gives an
E0501 at the later `w.finish()`, which is this cascade). The walk goes on as today.

## Spec gaps

- **RS-26 (new; amends ST-14 and BK-57).** Rule 4 says a `requires` value must be finished,
  returned or given away on every path that uses `return`; ST-14 makes a leaving deferred call
  replace an exit. The spec does not say whether the replaced exit's value counts as returned.
  Reading: it does not, since it never reaches the caller; a resource in it is not finished on
  that path, E0500 at the value. What carries is decided from the value, as above. BK-57's
  "checker gap #771" and its case `agl-run/0160-build-defer-leaves-abandons-resource` are
  superseded: that program is now rejected, and `agl-run/0162-build-defer-leaves-replaces-value`
  pins run and build. Keeps every invariant: it only adds a rejection.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1544-defer-leaves-drops-value` | rejects | `make` (`return Some(s)` replaced by a deferred `return`); `in_loop` (a deferred `break` replaces `return Ok(Some(w))`); `outside` (`w` declared before the `for` and used after it: one E0500 only); `skipped` (a deferred `continue`); `inline` (`return Some(Sink("i"))`); `tail` (a branch block's tail `Some(s)`); `nested` (an inner deferred `return` leaves both calls); `labelled` (`break outer` from an inner loop's deferred call); `twice` (`s` finished, then `return Some(s)`: only the existing E0501, no E0500). E0500 at each value |
| `check/0158-defer-leaves-no-value` | accepts | `none` (`return None` in an `Option<Sink>` function); `count` (`return s.finish()`); `failing` (a deferred `?`); `trapped` (`todo` in the deferred call); `in_loop` (`return w.finish()`); `inner_loop` (a `break` of a loop inside the argument); `finished_inline` (`return Some(Sink("x").finish())`); `pair` (`return (s.finish(), None)`) |
| `agl-run/0160-build-defer-leaves-abandons-resource` | removed | its program is now rejected (RS-26) |
| `agl-run/0162-build-defer-leaves-replaces-value` | accepts | 0160 with `return Some(s.finish())`: run and build still replace the exit, output unchanged |
| `check/1232-defer-misuse` | unchanged | `leaves`, `leaves_inner` stay as blessed |

## Seen, not filed

- `drop_temp`-style reports do not check that the path is reachable: a replaced `return
  Some(Sink(..))` after `todo()` would still be reported. A false reject on dead code, below the bar.
- `return select { x = a.recv(io) => Some(s), }` gives E0500 at `s` with no deferred call: the select
  arm's move is not seen. A false reject on rare code. It also masks `carries`' select arm, which
  therefore has no case.
- call-return-missing's "return it" fix is Safe, but on a tail value under a leaving deferred call
  the fixed program gets this slice's E0500. Rare; below the bar.

## Departures from the design

- `carries` skips a value that already has E0330 (call-return-missing), pinned by the unit test
  `linear::tests::unused_tail_is_not_carried`, and slots whose key is in `capture_errs`, as `leave`.
- A call in `temps` also walks the places it is given (`take` arguments, a `take self` receiver), so
  their groups are marked reported too (1545 `wrapped`).
- A deferred `continue` replacing `return Some(w)`, `w` declared outside the loop: E0501 alone at the
  value, since the next pass gives `w` away again (1544 `continued`; recorded in RS-26).
- `carries` and the `before` clone run only when a scope being left has defers.

## Review

- spec-reviewer (design, round 1): rethink — carry predicate, nested defers, E0501 cascade, coverage, BK-57 pinning; all addressed in round 2 of the note
- spec-reviewer (design, round 2): fix-then-ship — 1 MAJOR (a place already given away counted as carried) fixed: only live, unreported slots count
- spec-reviewer (review, 44cb18af): fix-then-ship — 3 MAJOR (temps-arm cascade, `continue` from outside the loop, predicate coverage) fixed in cc2db326; 3 MINOR: BK-57 left as is (RS-26 supersedes it, add-only file), select arm added, accepting coverage added
- rust-reviewer (review, 44cb18af): fix-then-ship — 2 MAJOR (untested arms, `carried_seen` pin) fixed in cc2db326; 3 MINOR: clone gated on defers, guard moved into `replaced`, `wraps` text match kept (a user variant holding a resource is itself a resource type, so `temps` covers it)
