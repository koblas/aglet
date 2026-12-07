# 454: Generic-call joins typed out of source order, and open first values

**Implements:** DOC-SPEC 4 (subtyping: no type is covariant; type arguments inferred from the
arguments), DOC-SPEC 6 (calls; "Order": evaluation order). **Decisions:** RC-8b, RC-8c (amended
here as RC-8e, RC-8g). **Status:** built

## Scope

Two edges design 295 left open, both making a join depend on where a value is written.

- **#454 (RC-8e).** A generic call's own type parameter `T` held both bare and inside another
  type (`apply<T>(x: T; f: fn(T) -> T, other: T)`, `spread<T>(x: T, xs: List<T>)`) is today
  fixed by the first argument: `apply(fifty(), f: fn(x) { x }, other: big())` is `Pct` with
  E0700 at `big()`, the swapped bare arguments give `Int`.
- **#471 (RC-8g).** A first value that leaves a position open (`None`, `[]`, `Ok(1)`'s error
  slot) makes its own open variable the template: `[None, Some(fifty()), Some(big())]` is E0700
  at `big()`, `[Some(fifty()), None, Some(big())]` is clean.

Out of scope: a container's own recorded type (#459); E0210 for undecided type arguments (#455,
another worker, also in `infer.rs`).

## Design

### RC-8e: the rule

Built only for lambdas; the rest of #454 is deferred (#476, design review findings 1-6).

A call's own type variable `T` that the expected type and written type arguments leave open,
that is not a literal's, is joined (RC-8b) when every parameter either holds it bare, does not
mention it, or holds it inside another type **and** its argument is a *deferred lambda*: a lambda
literal with at least one unannotated parameter. Today only the first and second kinds qualify.

1. The bare arguments join as today (`open_arg_joins`): the first is typed against a private
   variable, the rest against `join_expect` of it.
2. Deferred lambdas are typed after every other argument of the call, once each joined variable
   has settled (today's `close_arg_joins` step, run early), against their parameter with `T`
   settled. Their parameters take `T`'s settled type.
3. A deferred lambda's result does not join: it is fitted to the settled variable by subtyping
   like any value against an expected type (IMP-11 still infers it from the body, then checks
   it), so `apply(fifty(), f: fn(x) { big() }, other: fifty())` is E0700 at `big()`.
4. (Code review.) Once a list has a deferred lambda, every lambda literal in it with an
   unannotated parameter (looked up through parentheses) is deferred too, in source order, so a
   lambda that reads another's result still comes after it; a lambda that is itself a bare
   joined value is not (it keeps RC-8b). A deferred lambda never decides a joined variable
   wherever it is written (`apply2(fn(x) { big() }, x: fifty(), other: fifty())` is E0700), and
   for a variable that is not joined "first argument" means first in typing order (#476 may
   revisit).

So `apply(fifty(), f: fn(x) { x }, other: big())` and `apply(big(), f: fn(x) { x }, other:
fifty())` are `Int` with no diagnostic, and `fn(x) { x + 1 }` computes at `Int` in both.

Unchanged (today's "first argument decides", recorded as still open in #476): a nested
argument that is not a deferred lambda (`spread(big(), [fifty()])`, `[None]`, a name, an
annotated lambda), so no new fit check, no new cascade with E0200, E0240 or E0197; and an
unannotated lambda at a bare position, which still heads a join and can be E0210.

Typing order is not evaluation order: DOC-SPEC 6 "Order" says arguments are *evaluated* as
written, and nothing ties type inference to it. Only the checker's typing order changes; the
interpreter and lowering keep source order.

### RC-8e: the walk

`check` drives `Walk` from `tree.preorder()`. Replace that loop with a driver in `infer.rs` with
an explicit stack over `tree.children`, emitting the same `enter`/`leave` events, that after
`enter(n)` asks the walk for an order of `n`'s child nodes: `None` (source order, every node but
a planned `ArgList`) or a permutation of the `ArgList`'s `Arg` nodes, deferred lambdas last.
No recursion (deep input must not overflow the stack). `Preorder` in `agl-syntax` is not changed.

- `open_arg_joins` records, per `ArgList`, the deferred `Arg` nodes and the join's variable.
- Before entering the first deferred `Arg` (or at the list's leave when none), the walk settles
  the join (today's `close_arg_joins` body, plus step 3's fit check). The list's leave then only
  closes joins not yet settled.
- `Frame::kids` of the `ArgList` (and anything reading it positionally) must stay in source
  order: put a deferred argument's kid back at its source position when it is pushed, or sort
  by node position at the list's leave. Diagnostics: check whether `out` is ordered by span
  later; if not, the reorder must not change the order of emitted diagnostics in existing cases.
- Scopes: an argument opens no scope its siblings see, so reordering is safe; `skip` handling is
  unchanged (a skipped node's subtree is still walked, as events, in the chosen order).

### RC-8g: open first values

In `join_expect` (`infer/join.rs`), at a position the first value leaves open (its type there
is an unbound variable that is neither a join variable nor a literal's, so a literal still
widens: `[None, Some(500), Some(fifty())]` stays `List<Option<Int>>`), put a fresh join variable as at a leaf,
instead of keeping the first value's own variable. `join_leaves_of` then joins those positions
over the values that fill them; the first value's open variable is bound to the join's type
there, as RC-8c already says of open positions. One set of fresh variables per later value, as
today.

## Errors and recovery

No new codes. In RC-8e the E0700 at a later bare argument goes (the join is its base); a
deferred lambda's body or result is checked against the settled type. In RC-8g the E0700 of the
open-first order goes. A deferred lambda whose
call failed to match (`callee` unresolved) is typed in place as today (`lambda_expect_lost`).
Malformed `ArgList`s with no plan walk in source order.

## Spec gaps

- **RC-8e** (amends RC-8b): typing order of a call's arguments is the checker's (DOC-SPEC 6
  "Order" fixes evaluation order only). A type variable held bare and in the parameter of a
  deferred lambda is joined over its bare arguments; the lambda is typed after, against the
  settled type, and its result is fitted, not joined. Keeps "no covariance": nothing nested is
  joined. RC-8b's "held inside another type ... is fixed by the first argument" and RC-8c's
  "held both bare and nested is not joined (#454)" are narrowed to non-lambda nested arguments.
- **RC-8g** (amends RC-8c): the "not yet order-independent" sentence goes; an open first value
  takes no part at that position, wherever it stands in the join; a literal's variable still
  widens.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0092-type-argument-joins` (`open_first`) | accepts | RC-8g both orders: `[None, Some(fifty()), Some(big())]`, `[[], [fifty()], [big()]]`, literal `[None, Some(500), Some(fifty())]` |
| `check/0094-generic-call-joins-out-of-order` | accepts | RC-8e: `apply` both bare orders, body at the settled base (`x + 1`) both orders, lambda result fitting |
| `check/1293-out-of-order-joins` | rejects | RC-8e: joined type shown by E0200 at a return, lambda result `big()` E0700 against settled `Pct`. RC-8g: `"s"` E0200 in both orders, joined type shown by E0200 |
| `check/1407-generic-call-joins` (`not_joined`) | rejects, rebless | E0700 at `big()` goes; the return's E0200 now says `Int`; comment updated |

## Review

- spec-reviewer (design, uncommitted draft): fix-then-ship — 7 MAJOR: #454 narrowed to deferred lambdas (findings 1-6 deferred to #476 with their inputs), lambda-result rule recorded (7); 3 MINOR fixed (swapped orders, literal widening, records)
- spec-reviewer (review, 8e001f8b): fix-then-ship — 4 MAJOR fixed in 0a8ddfe5/22128823 (lambda-first and other-variable rules recorded and pinned, parens), 3 MINOR fixed, pre-existing `Never`-first join deferred (#481)
- rust-reviewer (review, 8e001f8b): fix-then-ship — 1 MAJOR fixed in 0a8ddfe5 (defer every unannotated lambda), perf and test-gap MINORs fixed, O(params×args×targs) MINOR left (generated code only)
- spec-reviewer (review round 2, 22128823): ship
- rust-reviewer (review round 2, 22128823): ship
