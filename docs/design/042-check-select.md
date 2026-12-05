# 042: Check select

**Implements:** DOC-SPEC (rev 423) 11 "Select" rules 2, 4 (the guard's type), 5, 7, 8; 14 codes
E0620, E0622, E0623; rulings #176 (E0623), #190 (SEL-4), #192 (E0621 retired). **Pitfalls:** W-2.
**Issues:** #174; ruling #189 ruled, its E0624 deferred to #200.
**Status:** built

## Scope

| In | Out |
| --- | --- |
| E0620: an arm's expression is a direct `recv` on a `Receiver` or `send` on a `Sender` | Running `select` (#157); lowering stays not built, its message now names #157 |
| A resource in a `send` arm's message is E0422, as for any message; E0621 is retired (ruling #192, SEL-5) | Guard purity, E0624: lands with E0720, which needs the same predicate (#200, SEL-3) |
| E0622: `else` missing when every arm is guarded, or unreachable when one is not | |
| E0623: no channel arm (ruling #176) | Random choice, waiter registration (#157) |
| Typing: guard `Bool`, arm name `Option<T>` / `Result<(), Closed>` (ruling #190), one body type `T`, select `Result<T, Cancelled>` | |
| Flow: bodies are exclusive branches in the linearity pass; `break`/`continue`/`return` in bodies; E0330 for a select whose result is dropped; E0161 for an unused arm name (scope, already) | |

## Design

All in `agl-check`, `types/infer.rs` unless noted; codes in `agl-syntax/src/codes.rs`.

- **Tree.** `SelectExpr` → `SelectArm`* [`SelectElse`]. `SelectArm` = binder (`BindPat` or
  `WildcardPat`), the channel expression, optional `SelectGuard` (`if` Expr), body (Expr, `Block`
  or a jump). `SelectElse` = body.
- **Expectations** (`child_expect`), mirroring `MatchExpr`:
  - `SelectExpr` → arm: the select expects `Result<X, _>` → `X`; anything else, a statement's
    discard included, → the first arm's type that is not `Never`, else none (SEL-8).
  - `SelectArm` → channel expression: none. `SelectGuard` → its expression: `Bool`.
    Body: the arm's expectation. `SelectElse` → body: the same.
- **Classifying an arm** happens on entering its body, the arm's last node after the channel
  expression, so the name is typed before the body reads it. With the parens stripped, the
  channel expression must be a `CallExpr` whose callee carries the std fact (owner `Receiver`,
  `recv`) or (owner `Sender`, `send`), with `method` set. That fact exists only when the base's
  type is the prelude handle, so a package type's own `recv` does not qualify.
  - `recv`: the name is bound to `Option<T>`, where `T` comes from the call's result
    `Result<Option<T>, Cancelled>`.
  - `send`: the name is bound to `Result<(), Closed>`: the call's result
    `Result<(), Closed | Cancelled>` less `Cancelled`, which the select reports for itself
    (SEL-4, ruling #190). A `Sender` whose `T` holds a resource is E0422 where its type is
    written (DOC-SPEC 10 rule 6), as for any message (SEL-5, ruling #192).
  - Otherwise: E0620 at the channel expression, and the name is bound to `Unknown` so the body
    cascades nothing. The E0620 is skipped when a diagnostic already lies inside the channel
    expression, or when its type is unknown (an unknown name is reported by the scope pass).
- **Type of the select** (`synth`). `T` is worked out as for a `match` under the same expectation.
  When every body is `Never`, `T` is `Never`, so `select { … => return x, }?` ends a body. The
  select's type is `Result<T, Cancelled>`. A select in statement position is
  `Result<…, Cancelled>` dropped, which `discard` already reports as E0330.
- **Arm counts** (`synth` of `SelectExpr`, from syntax):
  - With no `SelectArm` at all, E0623 is reported at the `select` keyword, and nothing else.
  - With every arm guarded and no `else`, E0622 is reported at the `select` keyword: "every arm
    has a guard, so `else` is required".
  - With an `else` and an unguarded arm, E0622 is reported at the `else` arm: "unreachable".
  - An arm that got E0620 still counts as an arm.
- **Linearity** (`infer/linear.rs`, one match arm and one function, `branch_select`). On entry
  each guard is walked, then its arm's channel expression on a fork that is joined back, since a
  false guard skips it (rule 4); an unguarded arm's expression is walked directly. Each body then
  runs from that state in its own scope, declaring the arm's name as owned, as `branch_match`
  does, and the bodies' end states are joined. The no-arm path is `Err(Cancelled)`: it is joined in too,
  unless the `select` is the operand of `?`, which abandons what it holds (SEL-7). The arm's
  parts are decoded once, `select::arm_parts`, for both passes.
- **Codes**: E0620 `select-arm-not-channel-op`, E0622 `select-else`, E0623
  `select-no-channel-arm`. None is provisional, since DOC-SPEC 14 assigns them. E0621 is retired
  (rev 423).

## Errors and recovery

| Input | Diagnostic | Not also |
| --- | --- | --- |
| `x = a.first() => x`, `x = a.recv(io)? => x`, `x = wrap(a, io) => x`, `x = c.close(io) => x`, a package type's `recv` | E0620 at the channel expression | Nothing from the body that is about `x`; no E0623 |
| `x = nope.recv(io) => x` | E0199 alone | E0620 |
| `_ = out.send(io, reader) => …` with `out: Sender<stream.Reader<fs.File>>` | E0422 at the parameter type (existing) | |
| `s = out.send(io, 1) => { s?; 1 }` where the function's error lacks `Closed` | E0320 | |
| `select { x = a.recv(io) if p => … }` | E0622 at `select` | |
| `select { x = a.recv(io) => …, else => … }` | E0622 at `else` | |
| `select {}`, `select { else => 0, }` | E0623 at `select` | E0622 |
| `let r: Int = select { … }` | E0200 at the select | Nothing inside the bodies |
| Bodies `1` and `"a"` | E0200 at the second body | |
| `select { x = a.recv(io) => x, }` as a statement | E0330 at the select | E0330 at the body |
| A guard `if n` with `n: Int` | E0200 | |

## Spec gaps

Rows SEL-1 to SEL-8 in `docs/decisions.md` ("Select"). Rulings asked and given in rev 423: #189
(a pure guard names no second-class value or resource; E0624, deferred to #200), #190 (a `send`
arm binds `Result<(), Closed>`), #192 (E0621 retired).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0090-select` | accepts | The §11 program; recv, send (`Result<(), Closed>`, `?` on it) and timer arms; guards; `else`; `break`, `continue`, `return` in bodies; `?`; a typed `let`; all-`Never` bodies |
| `check/0091-select-resources` | accepts | SEL-7: a resource finished in every body (an `else` included), or returned |
| unit test `parenthesised_select_arm_is_a_channel_op` | accepts | SEL-1 (`agl fmt` removes the parentheses) |
| `check/0080-select-arm-scope` (rewritten on channels) | accepts | RS-10 |
| `check/1195-select-arm-scope` (rewritten) | rejects | RS-10; no E0620 after E0199 (SEL-2) |
| `check/1210-select-arm-not-channel` | rejects | E0620: `first`, `recv(io)?`, a helper, `close`, a package `recv`, one bad arm of two; E0199 alone |
| `check/1211-select-send-resource` | rejects | SEL-5: E0422 alone |
| `check/1212-select-else` | rejects | E0622, both halves |
| `check/1213-select-no-channel-arm` | rejects | E0623 alone, `select {}` and `else` only |
| `check/1214-select-types` | rejects | E0200: bodies, `else` body, guard, binding types (a send arm's `Result<(), Closed>`), annotation; E0330; E0320 (a send arm's `Closed` under `?`); E0161 |
| `check/1215-select-resources` | rejects | SEL-7: E0500 for a body that does not finish it, a guarded channel expression that takes it, the no-arm path of a `select` without `?`, and an `else` |
| `test/1016-defer-select-not-built` | re-blessed | The not-built message names #157 |

Peak memory of every case above: under 8 MB (`/usr/bin/time -l agl check`).

## Review

- spec-reviewer (design): fix-then-ship. 5 MAJOR and 2 MINOR, all fixed before code: E0621 is not reported (SEL-5); guarded channel expressions forked; no-arm path not joined; linearity and binding-type cases added; a dropped select gives one E0330; decision rows written
- spec-reviewer (review, cf0bd19): fix-then-ship. 4 MAJOR: no-arm path now joined unless under `?`; `else` starts before any channel expression, and a guarded arm's body sees its own expression run; SEL-1 pinned by a unit test (fmt strips the parentheses); E0620 on an unknown std member deferred (#193). 2 MINOR: E0621 explain text fixed; E0620 waiting on an argument error kept (SEL-2)
- rust-reviewer (review, cf0bd19): fix-then-ship, no panics found. 2 MAJOR fixed (no-arm path; paren and `else` cases). MINORs: one `arm_parts` decoder for both passes, loop cap dropped, `select_type` simplified, unknown-member gap #193
- spec-reviewer (round 2, cff6298): fix-then-ship. 4 round-1 MAJOR resolved; 1 new MAJOR (parentheses between a `select` and its `?`) fixed and pinned in the unit test
- rust-reviewer (round 2, cff6298): ship. MINOR (forks kept whole states per guarded arm, 381 MB at 4000 arms × 2000 locals) fixed: only changed slots are kept
