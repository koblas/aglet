# 019: Slice 009c, unions and causes

**Implements:** DOC-SPEC (rev 245) 3 (Entry point: "`E` must implement `Show`"), 4 (Error unions:
"`A | B` is a type only as the error argument of `Result`"), 9 (Wrapping and finding a cause:
`find_cause`, E0350; Interface methods on a union, E0351), 13. **Picks up:** MB-10 (ruled at rev
241), EX-4, MB-12, the union arm of `Env::implements` (018). **Status:** draft

## Scope

| In (009c) | Out |
| --- | --- |
| A union written anywhere but `Result`'s error argument: E0200 (UN-2). `impl I for A \| B` included, which replaces UN-1's conformance check | Unions inferred from patterns and `?`: they are types of values, not written |
| `u.m(…)` on a union value: the interface method every member implements; E0351 naming the first member that does not | Inherent methods on a union: none (a union has only interface methods) |
| A union meets a bound when every member does (018's arm, now pinned), at calls, written arguments and `main` | |
| `main`'s `E` implements `Show` (EX-4): E0240 at the result type | Std error types' `Show`: `Unknown`, never an error (STD-1) |
| `e.find_cause<T>()`: typed `Option<T>`; E0350 when no `T` can occur in `e`'s declared type | Run-time traversal (step 3) |

## Design

- **Bare unions** (`kinds.rs`, in the written-type walk). A `UnionType` node is allowed only as
  the second type argument of a `PathType` that resolves to the prelude `Result`. Anywhere else:
  E0200 at the union, "a union `A | B` is a type only as `Result`'s error argument: declare a sum
  type", and the union lowers as written so uses do not cascade. An `impl` whose target is a
  bare union reports only that E0200: `impls.rs` skips a union target.
- **Union receivers** (`infer/member.rs`, `env.member` on `Ty::Union`). Candidates: for each
  member, the interfaces whose `impl` gives `m` (inherent methods do not count). An interface
  that some member gives and every member implements (`implements != No`) is the method: its
  `Sig` with `Self := the union`, through `sig_value`; `mut self` runs `mut_receiver`. Two such
  interfaces: E0220. Some member gives `m` through `I` but another does not implement `I`: E0351
  at the member name, naming the first such member and `I`. No member gives `m`: E0199 when every
  member is a closed package type (MB-2 now lists unions as closed over their members), else
  silent. `find_cause` stays built in.
- **`main`** (`sig.rs` or `types/mod.rs`). `pub fn main` in the root module whose result is
  `Result<(), E>`: `implements(E, Show) == No` is E0240 at `E`'s type node, naming the first
  member that fails when `E` is a union.
- **`find_cause<T>()`** (`infer/member.rs`). The call's `TypeArgs` give `T` (lowered in the
  current scope); none or more than one: E0200 (GN-7's count, "takes 1 type argument"). The call
  is `Option<T>`. `occurs(e, T)` walks `e`'s declared type: `e == T` yes; a union, each member;
  a package record or sum, each field and payload in order; `Option<X>`, `X`; everything else
  (collections, functions, prelude and std types other than `Option`) no. `Unknown`, a variable
  or a type parameter: undecided, silent. A path guard stops recursive types. No: E0350 at the
  type argument, "no `T` can occur inside `E`".

## Errors and recovery

- E0351 and E0350 change no type: the call keeps the interface's result or `Option<T>`.
- A bare union is still lowered to `Ty::Union`, so a parameter written `A | B` still types its
  uses; only the declaration is reported.

## Spec gaps

| ID | Question | Reading |
| --- | --- | --- |
| UN-2 | The code for a bare union (DOC-SPEC 4 gives none) | E0200, the type-mismatch family, at the union |
| UN-3 | DOC-SPEC 9's `find_cause` example has `retry_delay(failure: quotes.Error \| Cancelled)`, a bare union parameter (`spec-examples/013`) | Spec defect, W-2, owner user: MB-10's ruling makes it E0200. The example should take a `Result` or a named sum |
| UN-4 | A union member that has the method as an inherent one | Does not count: a union's methods are interface methods only |
| UN-5 | `find_cause` through a `Result` field | Not entered: the spec lists only `Option` |
| UN-6 | `find_cause` with no type argument | E0200 "`find_cause` takes 1 type argument" |

Rows updated in place: UN-1 (a bare union target is E0200 alone), MB-2 (unions closed over their
members), MB-12 (`find_cause` typed), EX-4 (checked).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/032-unions` | Accepts | `failure.retry_after()` on `Err(failure)` of `Result<Quote, A \| B>`; a union passed where `T: Retryable`; `main` with `Result<(), Cancelled>` and with a package error that implements `Show`; `find_cause<Inner>()` through a field, a payload, an `Option` field, a union member, and `e` itself |
| `check/192-union-lacks-interface` | Rejects | E0351 for a member without the interface; E0240 for a union passed where `T: Retryable` and one member lacks it; E0199 for a method no member gives |
| `check/193-cause-cannot-occur` | Rejects | E0350 for a type not inside, one only inside a `List` field, a sibling type; E0200 for no type argument |
| `check/194-bare-union` | Rejects | E0200 for a union parameter, result, field, `let` annotation, `List<A \| B>`, `Result`'s value argument, `impl I for A \| B` (nothing else) |
| `check/195-main-show` | Rejects | E0240 for `main` returning `Result<(), Plain>` where `Plain` has no `Show`, and a union with one such member |
