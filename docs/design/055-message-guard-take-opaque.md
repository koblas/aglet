# 055: Messages, select guards, `take` and opaque refinements

**Implements:** DOC-SPEC 3 (Visibility), 5 (Take row, receivers), 10 ("No cycles"), 11 (Select
rule 4). **Codes:** E0610, E0611, E0624, E0502, E0197. **Issues:** #210, #200, #51, #248.
**Status:** built

## Scope

Four checker rules that the spec states and the checker does not yet enforce:

1. **E0610 / E0611 (#210).** The contents of a `Locked<T>` hold no handle and no function value;
   a channel's message type holds no `Receiver` and no function value.
2. **E0624 (#200, SEL-3).** A `select` guard names no second-class value and no resource.
3. **E0502 beyond receivers (#51, MC-9).** `take` on a parameter, an argument, a lambda
   parameter or a function type's parameter whose type is not a resource or task.
4. **E0197 for base-typed values (#248, RC-7).** Outside its module a `pub opaque` refinement
   takes no expression of its base type (or of another refinement of it), proved or not.

**Split off.** The batch also held four linearity-pass issues: #75 (FL-13 nested record
slots), #194 (RS-2b generic resource bodies), #197 (RS-2c messages and coverage) and #203
(ST-14 defer walk). Each reworks `linear.rs`; together with the four codes above they are too
much for one reviewable PR. They stay open for a follow-up slice that owns `linear.rs`.

## Design

**E0610 / E0611.** Two new `Leaf` kinds in `Env::holds` (`types/env.rs`): `Unlockable`
(a function type, `Seq`, `Sender`, `Receiver`, `Locked`, `Reply`, a service handle) and
`Unsendable` (a function type, `Seq`, `Receiver`). Records and sums are walked by field and
payload (the sum-payload arm of `holds` lists the new leaves), and a union by its members; a
function type answers `Yes` at once. Resources, tasks and capabilities answer `No` here because
E0422 and E0440 already own them. A type parameter answers `Yes` unless it is bounded by `Data`
(or `Json`): the rule is checked at the definition (DOC-SPEC 6), so a generic body cannot
make `Locked<T>` for an unbounded `T` and later instantiate it with a `Sender` (TK-24, ruling
#257). The check runs in `check_bound_uses` (`types/infer.rs`), where each call's inferred
type arguments are resolved. `BoundUse` carries the callee node; a call whose callee's
`StdFact` is std `task.channel` or `task.locked` (std identity, not the callee's text: a
package `fn channel<T>` is not judged) and whose `T` answers `Yes` is E0611 or E0610 at the
call. Written types (`Receiver<fn() -> Int>`
in a signature) are not judged: no such value can be made without a reported call.

**E0624.** In `select_arm_body` (`infer/select.rs`), after the guard is typed, walk the
guard's subtree for `NameExpr` nodes that are locals or `self`. Each binding type is resolved
(`tab.resolve`) first, since the guard is typed before its arm's body. The predicate,
`impure_name`, is a function of its own so that E0720 can reuse it. A name whose type is
second-class (`capture::second_class`, `Task` included) or holds a resource
(`holds_linear == Yes`) is E0624 at that name, one per guard. A function literal in the guard is skipped: a capability or resource it uses is a capture,
which E0441 or E0421 reports.

**E0502.** `receivers.rs` grows a pass over every `take` token in the file:
- a `Param` with a written type (`x: take T`), a `LamParam` with a written type, and each
  `take` parameter of a `FnType` (via `fn_type_shape`);
- the type is lowered in `Env::param_scope` of the nearest enclosing declaration, and is
  judged when `holds_resource` is `No` (a type parameter, unknown or `Option<S>` is silent);
- E0502 at the `take` token, with a `review` fix removing `take ` (callers' `take x` then
  need the same edit; that is why it is not `safe`);
- an `impl I for T` method parameter whose interface counterpart also takes is skipped: the
  interface's own `take` is the root cause (as MC-10).

A bare type parameter in `take T` is judged at the declaration only when it is bounded by
`Data` or `Json`, which no resource implements. Otherwise it is judged at each use, because
DOC-SPEC 10 rule 6 gives E0422 at the use for a resource (`fn keep<S>(s: take S)`). A
`take x` argument at such a parameter, and an untyped `take x` of a function literal whose
slot such a parameter decides, are recorded when the call's arguments are set up and judged
once settled: a settled type that holds no resource is E0502 at the `take`, with no fix.

**E0197.** A `mut` argument whose place is another module's opaque refinement, passed to a
wider `mut` parameter, is E0197 at the argument (RC-11). In `settle_refine_sites`: for each level of the expected refinement chain that the
value does not already lie in, a level that is `opaque_elsewhere` gives E0197 at the value
and the site gets no run-time check. A site is skipped when its value is a literal variable
(`tab.is_literal` at push time), or when it encloses a literal's E0197 or another site's:
`unify_top` reports each literal (VA-8), so `keep(if c { 1 } else { 2 })`, `keep(-5)` and
`keep((n))` give one report per root cause. One E0197 per site.

## Errors and recovery

No new recovery paths: each check only adds a diagnostic and types continue as before.
Cascades avoided: E0611/E0610 not stacked with E0422/E0440 (resources and second-class answer
`No`); E0624 once per guard; E0502 once per root (`take` declaration, interface, or generic
argument); E0197 not repeated for a literal. A non-resource value taken by `take` is not
linear, so no E0501 follows (checked: the linear pass ignores non-linear values).

## Spec gaps

Recorded in `docs/decisions.md`: TK-23, TK-24 (ruling #257), SEL-10, SEL-11, MC-13, MC-14,
RC-10, RC-11. SEL-3, RC-7 and SL-36 are updated.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0130-message-plain` | Accepts | messages of plain data, `Sender`, `task.Locked`, errors; `Locked` of records and tuples; `T: Data`; a package `channel` |
| `check/1301-message-handle` | Rejects | E0611 for `Receiver`, fn, `Seq`, a record, a sum, `Option` of a tuple, `List`, `Map`, another module's opaque type; E0610 for `Sender`, `Receiver`, `Locked`, the opaque type, fn, a record, a sum; unbounded `T` |
| `check/0131-guard-pure` | Accepts | locals, arithmetic, a pure call, a plain field, a closure over plain values, a handle, a function-valued local |
| `check/1303-guard-impure` | Rejects | E0624 for a capability, one passed to a call, a resource, a task, a resource `self`; a literal's capture is E0441 alone |
| `check/0132-take-resource` | Accepts | `take` on resources, `Option` of one, a task, a `stream.Reader<S>`, a function type and literals |
| `check/1305-take-not-resource-param` | Rejects | E0502 on parameters, a function type in a signature and in a field, an interface (its impl silent), `T: Data` once, a generic argument, typed and untyped literals |
| `check/1306-opaque-base-value` | Rejects | E0197 at an argument, `let`, a field, a return, `Natural`, `Option` payload, both join orders, assignment, an operator's result, a `mut` argument; literals once; nothing after `todo` or an unknown name |
| `check/0133-opaque-own-module` | Accepts | the home module makes values; another module reads one as its base and uses a plain refinement |

E0610, E0611 and E0624 are registered in `crates/agl-syntax/src/codes.rs` with explain text.

## Review

- spec-reviewer (design, 243b7a7): fix-then-ship. MAJORs fixed: `mut` arguments (RC-11); a `Data`-bounded `take T` reported once at its declaration (MC-14, narrowed: the spec's own `keep` example gives E0422 at the use, so an unbounded `T` stays judged per use); guard literals left to the capture rules (SEL-10); the missing cases; the decision rows. MINOR fixed: only a literal's or another site's E0197 suppresses one.
- spec-reviewer (review, ff18ebe): fix-then-ship. MAJORs fixed: an interface's `take T` judged at its `impl`; a sibling-held value (`s == n`, a join, a list) read as its base, not E0197; E0197 inside an E0200 dropped. The literal operand (`x + 1`) keeps VA-8's E0197, as `check/1072` pins. MINORs fixed: "may hold" for any type with a parameter; the "even one that fits" wording. Deferred: #270 (RC-11 `mut self`), #271 (MC-14 uses outside a call).
- rust-reviewer (review, ff18ebe): fix-then-ship. MAJORs fixed: `take` uses judged from the callee's declared types (no scan of every call's type arguments); a method's `impl` parameter judged at use; only a tail or a literal operand suppresses an outer E0197. MINORs fixed: one `Env::data_bounded`; names (`take_sites`, `report_take_sites`, `report_cell_or_message`, `tail_reported`); the fused doc; "is or holds". Left as they are: the linear `reported` scan, now done only for tails and operators; no unit tests, since the conformance cases reach the branches (the 120-deep type stays `Unknown` and silent, like the other leaves).
- spec-reviewer (review round 2, 491e5f6): fix-then-ship. One MAJOR fixed: an untyped join or list let a base value become an opaque `Score` with no E0197. Only an operator's operand is now read as the base, and the joins are pinned in `check/1306`. The conflict over literal operands and joins went to ruling #272 (RC-12).
