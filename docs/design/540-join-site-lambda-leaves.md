# 540: Defer lambda leaves at a list, `if` or `match` join with no expected type

**Implements:** DOC-SPEC 4 (joins), 5 (closures, E0210), 15 (local bidirectional inference).
**Decisions:** RC-8e, RC-8l → RC-8m. **Status:** built

## Scope

A join with no expected type is head-first today: the first element of a list literal, the first
branch of an `if` with `else`, the first arm of a `match` is typed before its siblings, so an
unannotated lambda leaf in it has no expected type and is E0210 (`closure-parameter-type-missing`)
while the same program with the elements swapped is clean. Probe on `main` (21f0d715), with
`g: fn(Int) -> Int`:

| Site | Lambda leaf first | Lambda leaf later |
| --- | --- | --- |
| `[(fifty(), fn(x) { x }), (big(), g)]` | E0210 at `x` | clean |
| `if c { (fifty(), fn(x) { x }) } else { (big(), g) }` | E0210 at `x` | clean |
| `match o { Some(v) => (fifty(), fn(x) { x }), None => (big(), g) }` | E0210 at `x` | clean |
| `select { v = rx.recv(io) => fn(x) { x }, w = rx.recv(io) => g, }` | E0210 at `x` | clean |

This slice makes all four (DOC-SPEC 11 Select rule 8: "All bodies have one type") order-independent with design 523's mechanism: the leaves are held,
the other values join, then each leaf is typed against the joined type at its position. Out of
scope: joins with an expected type (they give each value its expectation already); generic-call
joins (design 523, unchanged); which shapes are walked through (RC-8k's, unchanged).

## Design

No second mechanism: design 523's `deferred_leaves`, `held`, `hold`, `leaf_expect`,
`live_kid`/`placeholder` and the leaf `enter`/`leave` paths are reused as they are.

1. **Trigger.** On `enter` of a *bare join*: a `ListExpr`, an `IfExpr` with `else`, a
   `MatchExpr` or a `SelectExpr`, whose frame (after `hold_join`) has no expected type that its synth would use,
   i.e. exactly the condition under which its synth takes `join_of` over its own values
   (list: expectation not `List<_>`; `if`/`match`/`select`: `Expect::None` or none).
2. **Leaves.** The same walk as `deferred_leaves`, rooted at the join node's values (a list's
   elements, the tails of a built `if`'s, `match`'s or `select`'s branches). A value that is itself an
   unannotated lambda (through parentheses) is a leaf here, not `Whole`. Leaves already in
   `held` are skipped (filter as in `open_arg_joins`), so an enclosing generic call's plan, or
   an enclosing bare join's, keeps the leaves it holds: the **outermost** owner wins.
   `[[(fifty(), fn(x) { x })], [(big(), g)]]`: the outer list holds `x`'s lambda; the inner
   list, which has no sibling, must not. A container call's `Whole` lambda argument reached
   this way (`[Some(fn(x) { x }), Some(g)]`) is a held leaf too: the inner call's own plan
   skips it when it is in `held` (523 item 7).
3. **Plan and driver.** No leaves → nothing changes. Otherwise the leaves go into `held` and a
   plan keyed by the join node. `arg_plans`/`later_args` are generalised from `ArgList` to any
   plan node (one map, one driver path); `Step::Settle(n)` dispatches on `n`'s kind:
   `settle_arg_joins` for an `ArgList`, `settle_bare_join` for a join node. Driver order for a
   join node: enter its children (held leaves get placeholders via `hold`), `Settle(n)`, the
   `Leaf` steps in source order, `Leave(n)`.
4. **Placeholders add no value.** As in 523: `live_kid` skips a placeholder kid; a placeholder
   nested in a value (a tuple slot) is an open position of the join (RC-8g). A placeholder never
   becomes the head: the `first` choice in `child_done` for `if`/`match` and `first_live_kid`
   for lists use `live_kid`, not only the `Never` test. A bare-lambda branch
   (`if c { fn(x) { x } } else { g }`) is a placeholder kid.
5. **Binding placeholders.** *Every* bare join, owner or not, when its values are joined
   (the owner at `Settle(n)`, a non-owner in its `leave`), binds the still-open placeholders
   among its own values to the joined type: for each value, a one-sided structural match of
   the value's type against the joined type (tuple slots, named-type arguments, list
   elements, function types) that binds **only** open placeholder variables; it never unifies
   a value's type with the join (`Pct` is not unified with `Int`). The *position* of a leaf
   is thus where its placeholder sits in the value types, resolved innermost join first:
   `[[fn(x) { x }, g]]`: the inner list (not the owner) binds the placeholder to
   `fn(Int) -> Int` when it is left; `[[(fifty(), fn(x) { x })], [(big(), g)]]`: the inner
   list has no live value there, the placeholder stays open inside `List<(Pct, V)>`, and the
   owner's settle binds it through `List<…>` and the tuple. The join computation is one
   helper shared with the site's synth, so settle and `leave` cannot disagree.
6. **Typing the leaf.** Unchanged from 523 item 6: expectation `resolve(V)`; the lambda's type
   unifies with `V`; nothing is pushed to the join frame's kids; the result is fitted, not
   joined (RC-8e). Locals of a branch and arm bindings stay in scope (523 checked this; the
   `if`/`match` cases pin it here too).
7. **Open placeholder after settle.** No value types the position: the leaf is E0210, once
   per root cause (item 8). The placeholder is `Unknown` only when the joined type *at its
   position* is `Unknown` (item 5's match binds it to `Unknown`), not because some E0200
   appeared elsewhere: `[(takes("s"), fn(x) { x })]` stays `type-value-mismatch` at `"s"`
   and E0210 at `x`, two root causes, as today. So `[(fifty(), fn(x) { x }), ("s", g)]` is one
   E0200 (the join's, at the later value) and no E0210. A value *at* the leaf's position types
   it: `[(fifty(), fn(x) { x }), (big(), "s")]` fits the leaf to `String`, one E0200 at the
   lambda, none at `"s"` (as check/1347 `value_slot` for the call form).
8. **A typed leaf is a value for the leaves after it.** Leaves are typed in source order;
   when one is typed, the same one-sided match binds each later leaf's still-open placeholder
   in the same join to the typed leaf's type at that position. So
   `[(1, fn(x) { x }), (2, fn(y) { y })]` is one E0210, at `x` (its parameter is `Unknown`, so
   `y` gets `fn(Unknown) -> _`, no report), as check/1347 `untyped_slot` for the call form; with
   `x: Int` written, `y` takes `Int`, as an annotated lambda in the head types later values
   today. No dedup filter.

**As built.** Two departures from items 1 and 8, kept:
- A join whose type `hold_join` held (a value of a generic call's argument join) is not a bare
  join: that join is the call's (design 523, RC-8k), so check/1317
  `if-join-name-branch-not-deferred` keeps its one E0210.
- Item 8 needs no separate rebind: at settle each open placeholder is bound to the joined type
  at its position, which for an all-leaf position is the first leaf's own placeholder, so the
  later leaves share its variable and typing the first types them.
- Fix pass: a bare join's leaf walk goes into every nested `if`/`match` branch value (RC-8k's
  `built` test is unchanged for generic calls), so the outermost bare join owns an else-if
  chain's leaves (one E0210 at the first); a nested walk already covered is not walked again
  (linear on long chains). A non-owner `if`/`match` with no live value counts as a placeholder at
  the enclosing join, so `[if c { fn(x) { x } } else { fn(y) { y } }, g]` is clean. Placeholder
  variables are looked up in a set, not by scanning the waiting leaves (linear on wide lists).
- #578: a held leaf bound at an inner join (not its owner) to a type it cannot be (not a
  function, or another arity) makes that join `Unknown` at its position, like any value that
  misses a join, so the one `type-value-mismatch` is at the lambda and the enclosing join adds
  none (check/1432-join-site-lambda-leaf-inner-miss). The miss is judged from the bound type's
  head and arity only: a same-arity leaf whose fit fails later is not seen by the inner join.
- check/1428-join-site-lambda-leaf-bare-arms added: `match` and `select` whose arms are all bare
  unannotated lambdas, one E0210 at the first.

**Behaviour change.** Every unannotated lambda leaf of a bare join is held, later ones too,
so a value after the leaf can type it. Some valid programs that are E0210 today become clean
beyond the swapped-order ones: `[(fifty(), None), (big(), Some(fn(x) { x })), (1, Some(g))]`
(the head leaves the position open, RC-8g, and `g` now reaches the leaf). A held leaf is
fitted, not joined (RC-8e): `[fn(x) { 150 }, g]` with `g: fn(Int) -> Pct` is one
`contract-refinement-not-proved` at `150`, as `[g, fn(x) { 150 }]` is today. Every other
blessed file must stay unchanged.

Code: `infer/join.rs` (leaf walk for a join node, placeholder binding, settle helper) and
`infer.rs` (`drive`, plan map, `child_done`/`first_live_kid` head test, `select` synth). Not
`values_at` or `infer/member.rs` (A2 works there).

## Errors and recovery

No new codes. A held leaf's own diagnostics come after the join, at the lambda, once. A value
missing the head's base is one E0200 at the later value in source order, as today. Under `skip`
a join gets no plan (as `hold` is a no-op under `skip`).

## Spec gaps

RC-8m (amends RC-8l's last sentence, and RC-8's "later values are typed against the first
one's base" and RC-8c's "later values are typed against the first's type" for lambda leaves;
supersedes design 523's Spec-gaps note on lists): at a list literal, an `if` with `else`, a
`match` or a `select` with no expected type, an unannotated lambda leaf of a
value adds no value to the join and is typed after it, in source order, against the joined type
at its position, fitted, not joined; a typed leaf types the later leaves at its position.
Typing order only: evaluation stays as written (DOC-SPEC 6). DOC-SPEC 5's "expected function type" for a leaf is the
join's; DOC-SPEC 15's bidirectional inference does not depend on which sibling is written first.
Swift and TypeScript do the same for closure literals in collection and conditional contexts.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/0126-join-site-lambda-leaf-any-order | accepts | list both orders; three elements with the leaf first, middle, last; bare-lambda element; nested lists both ways (`[[(fifty(), fn(x) { x })], [(big(), g)]]`, `[[fn(x) { x }, g]]`); `if c { [fn(x) { x }, g] } else { [g] }`; `[Some(fn(x) { x }), Some(g)]`; `[todo, fn(x) { x }, g]`; `[(fifty(), None), (big(), Some(fn(x) { x })), (1, Some(g))]`; `if`, `match`, `select` both orders, tuple and bare-lambda branches; leaf using branch locals and arm bindings; leaf takes the join (`x - 200`); the list a generic call's argument |
| check/1426-join-site-lambda-leaf-untyped | rejects | all leaves unannotated: one E0210 at the first, list, `if`, `match` forms; `[(takes("s"), fn(x) { x })]`: `type-value-mismatch` at `"s"` and E0210 at `x` |
| check/1427-join-site-lambda-leaf-fitted | rejects | `[fn(x) { 150 }, g]`: one `contract-refinement-not-proved` at `150` (and the `if` form); leaf body error names `Int`, one `name-member-unknown`; value at the leaf's slot both orders: one `type-value-mismatch` at the lambda; join failure elsewhere both orders (`("s", g)` after or before): one `type-value-mismatch` at the later value, no E0210 |
| check/0114, 0116, 1339, 1347 | unchanged | design 523's call forms |

## Deferred

- `select` takes its type from its first body, not the join: #573 (RC-8q).
- An all-leaf `if` as a generic call's argument, and a `select` under `?` as a bare join's
  value, still depend on order: #577 (RC-8r).
- A non-built generic call as a value (`[id(fn(x) { x }), g]`) is outside RC-8k's shapes: a
  stated limit of RC-8m.

## Review

- spec-reviewer (design, uncommitted note): fix-then-ship — 4 MAJOR fixed in the note (E0700
  code for a fitted leaf, nested-join position, mismatch window, `select`), 3 MINOR taken
  (behaviour paragraph, cases, RC-8/RC-8c amended).
- rust-reviewer (review, a88b05df): fix-then-ship — 2 MAJOR (quadratic placeholder scan,
  else-if chain placement) fixed in 19c3c0c2; 1 MINOR (`drive` set) fixed.
- spec-reviewer (review, a88b05df): fix-then-ship — 1 MAJOR (all-leaf inner join as a value)
  fixed in 19c3c0c2, 1 MAJOR (`select` head-first) deferred (#573); 2 MINOR taken (shape limit
  stated in RC-8m, cases added).
- spec-reviewer (review round 2, 5ae796fd): fix-then-ship — 1 MAJOR (a leaf missing an inner
  `if` reported twice, #578) fixed in 4f9bdc50.
- rust-reviewer (review round 2, 5ae796fd): ship.
