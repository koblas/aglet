# 459: Nested arguments in generic-call joins, a `Never` head, and join containers in lowering

**Implements:** DOC-SPEC 4 (subtyping: refinement ≤ base, `Never` ≤ every type, no covariance;
type arguments inferred from the arguments), DOC-SPEC 6 (calls, "Order"). **Decisions:** RC-8,
RC-8b, RC-8c, RC-8e, RC-8g, RC-12; new RC-8f, RC-8h, RC-8i. **Status:** reviewed

## Scope

Three deferred edges of the generic-call argument join (designs 295, 454).

- **#476 (RC-8h).** A call's own type parameter `T` held bare **and** inside another type, where
  the nested argument is not a deferred lambda, is fixed by the first argument in source order
  today: `spread(big(), [fifty()])` is clean, `spread_last([fifty()], big())` is E0700. Same for
  `[None]` nested, two nested arguments that disagree, an `Add`-bounded `T`, opaque refinements,
  an unannotated lambda at a bare position, an annotated lambda nested.
- **#481 (RC-8i).** `same(stop(), other: fifty())` is E0200 "expected `Never`, found `Pct`":
  `arg_join_expect` unifies the private head variable with the head's type, `Never` included.
- **#459 (RC-8f).** A container built at a join keeps its own recorded type. Lowering must not
  read it where the join's type is meant.

Out of scope: joins of method receivers; written type arguments (they decide `T`, unchanged).

## Design

### RC-8h: one rule for every argument at `T`

A call's own type variable `T` left open by the expected type and written type arguments, not a
literal's, is joined when every parameter mentioning it holds it bare or inside another type
(the `open_arg_joins` condition loses its "nested only with a deferred lambda" clause), with or
without a bare argument: `two<U>(a: List<U>; b: List<U>)`'s `two([fifty()], b: [big()])` is
`List<Int>` in either order, as RC-8c's `[[fifty()], [big()]]` is. **The
values at `T`** are, over all arguments at parameters that mention `T`, in source order:

1. a bare argument: the argument itself (a `Val::Expr`);
2. a nested argument that is *built at the join* (list or tuple literal, a container call such as
   `Some`/`Ok`/`Err`, an `if`/`match` whose live branches are — exactly `join.rs::parts`): the
   leaves at each of `T`'s positions in the parameter type, walked alongside its `parts`,
   recursively, as RC-8c walks `[[big()], [fifty()]]`;
3. any other nested argument (a name, a non-container call, an annotated lambda): a fixed value
   (`Val::Fixed`) at each of `T`'s positions, its type there;
4. an unannotated lambda, **bare or nested**: deferred, no value. Every unannotated lambda of the
   call is typed after the join settles, against the settled `T` (extends RC-8e to bare lambdas).

An open position (`None`, `[]`, RC-8g) adds no value. `Never` and `Unknown` add none (RC-8).
`T` becomes `join_at` over the values; no value at all leaves `T` open, so an all-lambda call
is E0210 in either order.

**Typing.** A nested argument is typed against its parameter type with each occurrence of `T`
replaced by a fresh private variable registered in `join_vars`, as the bare head already is. So
a nested list literal joins its own elements (`hold_join`) and binds nothing of `T`. A later bare
argument is typed against the base of the head (`join_expect`), the head being the first value
at `T` already typed in source order that is not `Never` or `Unknown` (RC-8i): a bare argument, a
nested leaf, or a fixed value's type at `T`. An unannotated lambda that is a leaf of a built
nested argument is deferred like any other (`spread(g, [fn(x) { x }])` is clean), and an open
leaf inside a nested argument (`None` in `[Some(fifty()), None]` at `List<Option<T>>`) stays an
open position, not a fixed value, though the nested list's own join has bound it. After the join, each private variable is unified with the joined `T` (open ones,
`[None]`'s, take it as RC-8g's later open values do).

**Base mismatches.** The values at `T` are blamed as a list's elements are: the first in source
order (bare or a nested leaf, not `Never`/`Unknown`) is the head; a later one whose base differs
from the head's is E0200 at it, "expected `<head's base>`" (`spread(big(), ["s"])`,
`spread_last(["s"], big())`: E0200 at the later of the two). A bare later value is already typed
against the head's base (today's `join_expect`); a nested leaf, typed against a private variable,
is checked when the join closes, before `join_at`, on the `Add` path too. A mismatch makes `T`
`Unknown`.

**Fixed values.** `join_fixed`/`enter_fixed` already give E0197/E0700/E0200 for a built value
entering a fixed position. Two fixed values that disagree: E0200 at the later one in source
order, "expected `<first's parameter type>`", `T` becomes `Unknown`, no other fit check at that
call (one diagnostic, either order).

**`Add`/`Sub`/`Mul`-bounded `T`** (`arith_vars`): with no fixed value, unchanged (the root of
the head). With a fixed value, `T` is the fixed type, so a refinement there is one E0240 where
the bound check reports it today, and the bare values get no E0700 (the variable is marked
mismatched, as `mismatched_at` does).

**Opaque refinements (RC-12)** fall out of `join_fixed`: a base value entering an opaque fixed
position is E0197 at the base value (`spread(n, ss)`, `spread_last(ss, n)`: at `n`); an opaque
built value entering a base fixed position is E0197 at the fixed argument (`spread(s, ns)`: at
`ns`).

Code lives in `join.rs` (collecting values at `T` from the arguments: a new `arg_values`); the
hooks in `infer.rs` stay thin: `open_arg_joins` (condition, private variables for nested
arguments, defer every unannotated lambda), `arg_join_expect`, `close_arg_joins`.

### RC-8i: the head is the first value that is not `Never`

`arg_join_expect` picks the head as `close_arg_joins` and `held_first` do: the first argument in
`j.args` already typed whose type is not `Never` or `Unknown`. While there is none, the current
argument is typed as a head (against the private variable, or nothing for an `if`/`match`), with
no `try_unify` with `Never`. `join_expect`'s template is keyed by that head node.

### RC-8f: a container built at a join is re-recorded at the join's type

Lowering reads only `Facts`, but a container call's own instantiation reaches it through
`facts.targs` (callee node) and `facts.ctors`: `Box(v: fifty(), w: 0)` beside `b: Box<Int>` in an
`if`, a list or an argument join is recorded `Box<Pct>`, so `mono::type_args` builds a `Box<Pct>`
value that `is Box<Int>` does not match ("no arm matched") and `==` calls unequal (design review,
probe in the order fixed-value-second only). Fix: once a join's type settles (list, `if`, `match`,
argument join, and RC-8h's values at `T`), each value of it built at the join is re-recorded at
the joined type, recursively through `parts`: a container call's `targs` entries for the
callee's result slots become the joined type's arguments at those slots, its `ctors` entry the
joined type. A new `join.rs::rerecord(n, &joined)` walks `sites`; `plan_call_site` keeps the callee
node and slot variables it needs. Leaves (`lits`) are untouched: a literal's value is its own.

**Containers.** A call counts as built at the join only when its result position is its own
type parameter left open by the arguments: a call whose receiver decides it (`ps.slice(…)`) is a
fixed value, as a name is (RC-8c's container definition; departure found while building).

## Errors and recovery

No new code. E0700/E0197/E0200 move from "whichever argument came first" to the value the join
assigns them; at most one diagnostic per root cause. No E0700 cascade at bare values when `T`
is `Unknown` or bound-unmet.

## Spec gaps

- RC-8h, RC-8i above supersede, where they conflict, RC-8b's "a parameter held inside another
  type as well … is fixed by the first argument", RC-8c's "a type parameter held both bare and
  nested is not joined (#454)" and RC-8e's "(#476)" sentence. RC-8f supersedes RC-8c's "a
  container keeps its own recorded type (#459)".
- Which of two disagreeing fixed values is blamed: the later in source order (RC-8c's "second
  fixed value that differs is E0200 at it").
- A bare unannotated lambda adds no value to `T`. `apply(fifty(), f: fn(x) { x + 1 }, other:
  fn(y) { y })` is then `T = Pct`: E0200 at `fn(y) { y }` (a lambda where `Pct` is meant) and
  E0700 at `x + 1` (as `apply(fifty(), f: fn(x) { x + 1 }, other: fifty())` is today): two root
  causes, two diagnostics.

## Changes to existing cases

- `check/1407` `take2(pairup(fifty()), q: fifty())` (:145): E0200 at the tuple stays (its
  `String` slot); no new diagnostic.
- `check/0161` `tot`, `first_plus` (:50-51): stay clean (`T` = root of the join, `Int`).
- `check/1293` :87-88 `apply(fifty(), f: fn(x) { x + 1 }, other: fn(y) { y })`: E0200 at
  `fn(y) { y }` stays ("expected `Pct`"), plus E0700 at `x + 1` (spec gaps).
- `check/1293` :77 comment ("the first argument is the first in typing order") is reworded.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0105-nested-generic-call-joins` | accepts | RC-8h built nested args both orders (`spread`/`spread_last`), nested-only `two([fifty()], b: [big()])` and `ot(Some(fifty()), b: Some(big()))` both orders, `[None]` nested both orders, a `Never` nested argument `spread(fifty(), stop())` both orders (adds no value), bare unannotated lambda both orders (`twice`, `same`), annotated lambda nested both orders, `Add`-bounded with built containers both orders; RC-8i `same(stop(), other: fifty())`, `apply(stop(), f: fn(x) { x }, other: fifty())`, `spread(stop(), [fifty()])` |
| `check/1304-nested-generic-call-join-mismatch` | rejects | RC-8h fixed vs bare both orders (E0700 at `big()` each), nested leaf base mismatch `spread(big(), ["s"])` both orders (one E0200 at the later), `Add`-bounded with `["s"]` both orders (one E0200), disagreeing fixed args both orders (one E0200 each), `Add`-bounded fixed refinement both orders (one E0240 each), annotated nested lambda `fn(x: Pct) -> Pct` vs bare `big()` both orders (E0700 at `big()`), lambdas-only call both orders (E0210 each); RC-8i `same3(stop(), b: fifty(), c: "s")`: one E0200 at `"s"` |
| `check/1307-nested-generic-opaque-join` | rejects | RC-12: `spread(n, ss)` and `spread_last(ss, n)` E0197 at `n`; `spread(s, ns)` and swapped E0197 at `ns`; `spread(n, [s])` and swapped E0197 at `n` |
| `test/0070-join-containers-run` | accepts (runs) | RC-8f: package generic `Box<T>` built from a `Pct` beside a `Box<Int>` in an `if`, a list and a generic-call argument join, both orders, matched with `is Box<Int>` and compared with `==`; also an `Option`/`List` nesting |
- spec-reviewer (design round 2, 849f6cc2): ship — re-record must replace `facts.targs` entries (already-bound variables), not unify; pre-existing `if` literal defaulting deferred (#505)
- spec-reviewer (review, 6c3b20af): fix-then-ship — 3 MAJOR (open leaf read as fixed, lambda leaf of a built nested argument not deferred, head with several bare arguments), 3 MINOR (decision supersession wording, 0070 coverage, receiver order) fixed in the fix pass
- rust-reviewer (review, 6c3b20af): fix-then-ship — 1 MAJOR (untested tuple/arity/user-generic/Unknown branches), 3 MINOR (duplicate mismatch check, duplicate type traversal, per-call cost) fixed in the fix pass
- spec-reviewer (review round 2, ede8f4bf): fix-then-ship — 2 MAJOR (lambda-leaf deferral by spelling; whole-argument deferral unrecorded) recorded in RC-8h, pinned, deferred (#518)
- rust-reviewer (review round 2, ede8f4bf): ship — tuple-lambda case added
