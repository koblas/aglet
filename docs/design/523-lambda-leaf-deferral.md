# 523: Defer only the lambda leaves of a nested argument at a generic-call join

**Implements:** DOC-SPEC 4, 6 (generic calls, joins). **Decisions:** RC-8e, RC-8h, RC-8k → RC-8l.
**Status:** built

## Scope

RC-8h types an unannotated lambda that is a leaf of a nested argument built at a generic-call
join after the join settles. Today `deferred_arg` defers the *whole* argument, so its other
leaves add no value: `app((big(), fn(x) { x }), y: fifty())` with
`app<T>(p: (T, fn(T) -> T); y: T)` is E0700 at `big()` (`T` = `Pct`), while the list analogue
`[(big(), g), (fifty(), fn(x) { x })]` is clean. This slice defers only the lambda leaves: the
argument is typed in order with its other leaves, which join `T`; each lambda leaf is typed
after the call's join settles. A bare lambda argument (in parentheses or not) is deferred whole,
as today. Out of scope: which arguments are deferred (RC-8k's built-at-join test is unchanged).

## Design

Not the issue's sketch (settle the join part-way through an argument). Instead the argument is
typed whole before the one `Settle` step, with a **placeholder** where each lambda leaf goes:

1. **Leaves.** `deferred_arg(a) -> bool` becomes `deferred_leaves(a)` (`join.rs`), same walk
   (RC-8k shapes: parens, list, tuple, built `if`/`match` branches, container calls). It returns
   `Whole` when the argument's expression, through parentheses, is itself an unannotated lambda;
   `Leaves(Vec<u32>)` for the unannotated lambdas reached through built values; `None` otherwise.
   `open_arg_joins` excludes only `Whole` arguments from the joins; a `Leaves` argument is a
   nested argument of its join like any other.
2. **Plan.** `arg_plans[list]` holds the `Whole` arguments and every held leaf, merged in
   source order (RC-8e: `chain((fifty(), fn(a) { "s" }), g: fn(b) { b.len() }, y: fifty())`
   types the leaf, deciding `U`, before `g`). A leaf in parentheses is held as the `Lambda`; the
   `ParenExpr` gets the placeholder as its kid. `Walk::held: HashSet<u32>` holds the leaves not yet reached.
3. **`drive`.** On `Enter(n)` with `n` in `held`: remove it, call `w.hold(n)`, push no `Leave`.
   The later `Enter(n)` from the plan (after `Settle(list)`) types it normally. The filter
   applies to every node's children, not only the `ArgList`'s.
4. **`hold(n)`.** The placeholder is a fresh variable `V`, unified with the expectation `n`
   would have got from its parent frame (the tuple slot, list element, or argument type,
   already privatized by `open_arg_join`, so `fn(P2) -> P3`). When that expectation is absent,
   `V` stays open, so a leaf no value types is still E0210 (`same((1, fn(x) { x }), b: (2,
   fn(y) { y }))`); when it failed or is `Unknown` (a built value of the wrong shape,
   `Some(fn(x) { x }, 1)`), `V` is `Unknown`: the shape's E0200 is the one report. Under `skip`, `hold`
   is a no-op and the leaf is dropped from the plan (a leaf with no placeholder is never
   entered, so it never lands as an extra `ArgList` kid). It pushes `(n, V)` into the parent
   frame's `kids` (tuple arity, list length and call shape stay right) and records
   `leaf_expect[n] = V`.
5. **Adds no value.** A placeholder is open: it adds no value to any join, outer or inner.
   `values_at` returns early for a node in `leaf_expect`; a list's or branch join's element join
   skips it as it skips an open position (RC-8g); `arg_head` never picks it.
6. **Typing the leaf.** After `Settle(list)` the top frame is the `ArgList`. `enter` for a node
   in `leaf_expect` takes `resolve(V)` as its expectation (by then `fn(Int) -> Int`), not the
   parent frame's, and no `ArgList`-child path applies to it: not `arg_join_expect` /
   `join_kids`, `parent_arg_expect`, `under_join`, nor `lambda_expect_lost`'s walk up the frames
   (`infer.rs` ~1702; an `Unknown` `V` counts as a lost expectation already reported).
   Locals a leaf captures (a branch's `let`, an arm's bindings) keep their types: the builder
   checks that local types are looked up by binding node, not through the closed frames, and
   carries the scope over if not. Its `leave` unifies the lambda's type with `V` and pushes nothing into the
   `ArgList`'s `kids` (no extra argument, no shape E0200).
7. **Inner container calls.** In `(big(), Some(fn(x) { x }))` the inner call has its own plan:
   its `Arg` is entered after the inner settle, but its lambda is held by the outer plan, so it
   gets a placeholder there and is typed after the outer settle; the call's other arguments add
   their values. No fallback to holding the call whole: if this path cascades, it is cut to a
   follow-up issue and the PR says `Part of #523`.

Code: `join.rs` (`deferred_leaves`, `values_at`, element joins); `infer.rs` only in `drive`, the
new `Walk` fields, `hold`, and the `enter`/`leave` lookups. Not `passes_fn_value` or
`holds_fn_value` (another worker).

## Errors and recovery

No new codes. A lambda leaf's own diagnostics (E0200 in its body, E0210) come after the join, at
the lambda, once. A leaf value missing the head's base is one E0200 at the later value in source
order, as in a list. A held leaf whose call is skipped (`skip`) is never entered (each `held` entry
is removed on its first `Enter`; the guards are unreachable by construction). A placeholder
still open when its leaf is entered becomes `Unknown` if an E0200 appeared among the call's
arguments since its `ArgList` opened (`leaf_type`): without it check/1316's statement and
empty branches gain an E0210 each.

## Spec gaps

RC-8l: an unannotated lambda that is a leaf of a nested argument built at the join (through
lists, tuples, parentheses, built `if`/`match` branches and container calls) adds no value and
is typed after the join, with the bare deferred lambdas, in source order; the argument's other
leaves, a container call's other arguments included, add their values (supersedes RC-8h's
"Limitation (#518)" first clause and RC-8k's last sentence). The reading RC-8b's "joined as a
list's elements are" gives. A list literal is not order-independent this way
(`[(fifty(), fn(x) { x }), (big(), g)]` is E0210): a deferred issue, not this slice.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1304-nested-generic-call-join-mismatch | flip | `lambda_leaf_deferred_whole` (renamed `lambda_leaf_adds_rest`) clean: `T` = `Int` |
| check/0114-lambda-leaf-rest-joins | accepts | target; lambda leaf first `app2((fn(x) { x }, big()), y: fifty())`; list `[big(), …]` beside `[fn(x) { x }]` leaves; two lambda leaves in one argument; a leaf inside a container call `Some(fn(x) { x })` beside a value leaf; leaf in a built `if` |
| check/0116-lambda-leaf-typed-after-join | accepts | the leaf's parameter takes the joined type: `fn(x) { x - 200 }` beside `big()` needs no `Pct` proof (today two E0700) |
| check/0114 (more) | accepts | `mk(big(), fn(x) { x - 200 })` (a container call's other arguments join); two `Leaves` arguments; lambda leaf in a list argument's first row; `if`/`match` leaves using branch locals and arm bindings; `chain` and `chain2` source order both ways |
| check/1347-lambda-leaf-takes-join-in-branches | rejects | leaves in lists and `if` branches name `Int` in their body errors; an untyped slot is one E0210; a value at the leaf's slot one E0200 |
| check/1339-lambda-leaf-rest-joins-mismatch | rejects | `app(("s", fn(x) { x }), y: fifty())` one E0200 at `fifty()`; a body error once `T` = `Int` (`fn(x) { x.nope }`) one diagnostic; only lambda leaves: E0210 once; `appr((fn(x) { "s" }, big()), y: fifty())` one E0200 at `"s"`; `app((fifty(), fn(x) { big() }), y: fifty())` one E0700; a fixed name beside a leaf one E0700 at `big()`; a leaf of the wrong arity one E0200; a wrong shape around a leaf (`Some(fn(x) { x }, 1)`, a 3-tuple) its shape E0200 only; `mk("s", …)` one E0200 at `fifty()`, `mk(fifty(), fn(x) { big() })` one E0700; `chain2`'s `b.nope` one E0199 naming `String` |
| check/1316-if-join-literal-in-container-mismatch | changed | the two `()`-branch E0200s now print `List<_>` (the `if` is typed in order) |

## Deferred

- List literal order independence: #540.

## Review

- spec-reviewer (design, uncommitted note): fix-then-ship — 5 MAJOR fixed in the note (source
  order, leaf context, `Unknown` placeholder and `skip`, container calls decided, cases added),
  2 MINOR taken (list order gap recorded, RC-8b cited).
- spec-reviewer (review, 36dd7fc7): fix-then-ship — 2 MAJOR (container-call clause unpinned,
  note/records out of step with the code) fixed in 261003a0 and the record commit; 2 MINOR
  taken (`chain2`, `in_parens` dropped).
- rust-reviewer (review, 36dd7fc7): fix-then-ship — 1 MAJOR (quadratic first-live-kid scan)
  fixed in 261003a0 with a scale test; 3 MINOR taken (one `live_kid` helper, comments on the
  `leaf_type` arm and the unreachable guards).
