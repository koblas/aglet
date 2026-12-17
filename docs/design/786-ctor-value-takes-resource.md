# 786: a constructor value takes a resource argument

**Implements:** DOC-SPEC 5 (a one-field constructor as a function value), DOC-SPEC 10 Resources
rule 1 (read lends, `take` gives away). **Status:** built

## Scope

A one-field constructor used as a function value (`Some`, `Ok`, `Err`, a user record or variant
with one field, a user `resource type`'s constructor) is typed today as `fn(T) -> Owner` with a
read parameter, whatever `T` is (`ctor_value`, `crates/agl-check/src/types/infer.rs`). A
constructor stores its argument, so at a resource type the value lends a resource and then keeps
it: `let s: fn(R) -> Option<R> = Some; let o = s(r)` leaves `r` with two owners, checked clean
(#786). The same holds for a user `resource type Wrap = { r: R }` at `fn(R) -> Wrap`.

Conversely `let s: fn(take R) -> Option<R> = Some` is rejected today (`type-value-mismatch`,
found `fn(_) -> Option<_>`), so no program can use a constructor value over a resource at all.

This slice fixes both. It leaves alone the direct call `Some(r)` (already gives `r` away,
`ctor_callees`) and constructors with two or more fields (not values,
`name-constructor-value-forbidden`).

## Design

**Rule (RS-27).** A constructor value's parameter is `take` where its field's type may hold a
resource, as a named function `fn wrap(x: take R) -> Option<R>` is. Elsewhere it is `read`.
"May hold a resource" is the predicate the linear pass uses for a lent value it reports
`resource-loan-consumed` on when stored: a type that holds a resource (`Tri::Yes`), and a type
parameter that may take one, such as `S` of `resource type Hold<S>` (DOC-SPEC 10 rule 6), so
`fn(S) -> Option<S> = Some` inside `impl<S> Hold<S>` is rejected exactly where the lambda
`fn(y) { Some(y) }` is. A bare function type parameter `T` (MC-14: never a resource there) stays
`read`, and the lambda and the constructor both check clean at `fn(T) -> Option<T>`.

The mode is decided **after inference**, not when the value is typed: at that point the field
type is usually still a variable, and joins (`if`, `match`, a list literal), generic arguments
(`pick<F>(Some, other: none_of)`), return position and argument position give no expected `Fn`.

1. **In `ctor_value`** (`crates/agl-check/src/types/infer.rs`), a constructor that is not a callee
   gets `take` at a slot only when the frame's expected type is a `Ty::Fn` of the same arity whose
   slot is `take`; otherwise `read`. `mut` is never adopted: `fn(mut Int) -> Option<Int> = Some`
   stays `type-value-mismatch`, as a named `read` function does there. So
   `fn(take R) -> Option<R> = Some` unifies, and `s(take r)` gives `r` away through the existing
   take-mode function-value path (`call-mode-marker-mismatch` without the `take`).
2. **After inference**, every constructor value (non-callee, in `value_tys`) whose resolved type
   has a `read` slot that may hold a resource gets one `type-value-mismatch` at the value:
   "`Some` stores its argument, so as a value it takes it: it is `fn(take R) -> Option<R>`, not
   `fn(R) -> Option<R>`; write the parameter's type with `take`". This one check covers the let
   annotation, return, argument, join and generic routes alike; unification passed at each, so
   there is no second report at the join or the call. A value inside a span that already has a
   diagnostic (an E0200 that took its type) is skipped.

Known limit, accepted: a join with no expected type takes the first value's type. A
`take` function first (`if c { taker } else { Some }`) gives the constructor an expected
`fn(take R)`, which it adopts, so the join checks clean. The constructor first
(`if c { Some } else { taker }`, `[Some, taker]`, `pick(Some, other: taker)`) types it `read`,
so the later function gets one `type-value-mismatch` and the constructor nothing more
(`join_heads` quiets its type arguments). A reject, not an unsound accept; the fix is the
annotation or the other order.

**Build (amends BK-63).** `agl build` refuses a constructor value over a parameter that may hold
a resource (#778, "not compiled yet"), and `agl-run/0165-build-resource-ctor-value-not-built` pins
that for #786. That program is now rejected by `agl check`, so the case and its `build-skip` line
are removed and the program becomes `check/1600`. The refusal is lifted for a `take` slot: the
thunk over the direct call moves its argument into the built value, as `Some(take r)` does, and
the new `agl-run/0291` builds with the leak check clean. A `read` slot that may hold a resource
never reaches the emitter. BK-63 gets an amending row (BK-92) saying so.

## Errors and recovery

- `type-value-mismatch` at the constructor value, one per value, from step 2. No second report
  at the join, the call through it, or the binding.
- `resource-take-target-invalid` stays the one report for `fn(take Int) -> Option<Int> = Some`:
  step 1 adopts the `take`, so no `type-value-mismatch` is added.

## Spec gaps

- **RS-27.** DOC-SPEC 5 lets a one-field constructor be a function value but does not give its
  parameter's mode. Chosen: `take` where the field holds a resource, because a constructor
  stores its argument (rule 1: only `take` gives away), matching the direct call and a named
  function with the same body. The alternative, refusing a constructor value at any resource
  type, rejects `fn(take R) -> Option<R> = Some`, which is sound, for no reason.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0300-ctor-value-takes-resource` | accepts | `fn(take R) -> Option<R> = Some` and `= Ok`, a user resource record constructor at `fn(take R) -> Wrap`, each called with `take`; `impl<S> Hold<S>` with `fn(take S) -> Option<S> = Some`; generic `fn(T) -> Option<T> = Some`; `fn(Int) -> Option<Int> = Some` and `xs.map(Some)` over `List<Int>` |
| `check/1600-ctor-value-lends-resource` | rejects | the #786 example and `Wrap` at `fn(R) -> Wrap` (let), `Some` returned at `fn(R) -> Option<R>`, passed to `keep(f: fn(R) -> Option<R>)`, joined by `if` and `match` with a `fn(R) -> Option<R>` value, in a list literal, through `pick<F>`, and `fn(S) -> Option<S> = Some` in `impl<S> Hold<S>`: one `type-value-mismatch` each, at `Some`/`Wrap` |
| `check/1601-ctor-value-taken-resource-reused` | rejects | `s(take r)` then `r.read_line()`: `resource-value-consumed`; `s(r)` without `take`: `call-mode-marker-mismatch` |
| `check/1602-ctor-value-take-not-resource` | rejects | `fn(take Int) -> Option<Int> = Some`: only `resource-take-target-invalid`; `fn(mut Int) -> Option<Int> = Some`: `type-value-mismatch` |
| `agl-run/0291-build-ctor-value-take-resource` | accepts | a `fn(take R) -> Option<R>` constructor value run and built: reads both lines through the new owner; leak check clean |

Removed: `agl-run/0165-build-resource-ctor-value-not-built` and its `build-skip` line.

## Seen, not filed

- `holds_resource` counts `Task`, so `fn(take Task<Int>) -> Option<Task<Int>> = Some` is a `take`
  slot; whether `Option<Task>` is legal storage is not settled here.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR folded into this note before the build
- spec-reviewer (review, 0008a11d): fix-then-ship — 2 MAJOR, 3 MINOR fixed in 59e6b34d
- rust-reviewer (review, 0008a11d): fix-then-ship — 1 MAJOR, 2 MINOR fixed in 59e6b34d; `value_fn_ty`'s `ctor: bool` left, as the reviewer advised
- spec-reviewer (round 2, aff9e2b6): fix-then-ship — 1 MAJOR (a resource-taking parameter `S` of `Reader<S>` refused at `fn(take S)`) fixed in the final commit
- rust-reviewer (round 2, aff9e2b6): ship
