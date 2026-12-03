# 019: Slice 009c, unions and causes

**Implements:** DOC-SPEC (rev 245) 3 (Entry point: "`E` must implement `Show`"), 4 (Error unions:
"`A | B` is a type only as the error argument of `Result`"), 9 (Wrapping and finding a cause:
`find_cause`, E0350; Interface methods on a union, E0351), 13. **Picks up:** MB-10 (ruled at rev
241), EX-4, MB-12, the union arm of `Env::implements` (018). **Status:** built

## Scope

| In (009c) | Out |
| --- | --- |
| A union written anywhere but `Result`'s error argument: E0200 (UN-2). `impl I for A \| B` included, which replaces UN-1's conformance check | Unions inferred from patterns and `?`: they are types of values, not written |
| `u.m(…)` on a union value: the interface method every member implements; E0351 naming the first member that does not | Inherent methods on a union: none (a union has only interface methods) |
| A union meets a bound when every member does (018's arm, now pinned), at calls, written arguments and `main` | |
| `main`'s `E` implements `Show` (EX-4): E0240 at the result type | Std error types' `Show`: `Unknown`, never an error (STD-1) |
| `e.find_cause<T>()`: typed `Option<T>`; E0350 when no `T` can occur in `e`'s declared type; E0250 when `e` is not plain data (UN-8) | Run-time traversal (step 3) |
| A union member written twice (`A \| A`): E0196 (UN-10) | Non-nominal members (`Int \| List<Int>`): open item, owner user (UN-10) |
| | The rest of `main`'s shape (`pub fn main(io: Io) -> Int`): open item (UN-9) |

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
  interfaces: E0220. Some member gives `m` through `I` but another does not implement `I`: one
  E0351 at the member name, for the first member's interface, naming the first member that lacks
  it (UN-11). No member gives `m`: E0199 when every member is a closed package type (MB-2 now lists
  unions as closed over their members), else silent. `find_cause` stays built in.
- **`Self` beyond the receiver (UN-7).** The compiler's `match` runs the member's own method, so
  a method whose parameters or result mention `Self` (`merge(self, other: Self) -> Self`), or an
  associated function, cannot be called on a union: E0351 "`merge` takes `Self` beyond its
  receiver, so it cannot be called on a union". Likewise a union meets a bound only when the
  interface's every function takes `Self` as its receiver alone: `implements(A | B, Ord)` is `No`
  (`cmp` takes `other: Self`), so `largest(e)` with `e: A | B` is E0240. Spec defect candidate,
  owner user: DOC-SPEC 9 is sound only for such interfaces.
- **`main`** (`sig.rs` or `types/mod.rs`). `pub fn main` in the root module whose result is
  `Result<(), E>`: `implements(E, Show) == No` is E0240 at `E`'s type node, naming the first
  member that fails when `E` is a union.
- **`find_cause<T>()`** (`infer/member.rs`). The call's `TypeArgs` give `T` (lowered in the
  current scope); none or more than one: E0200 (GN-7's count, "takes 1 type argument"). The call
  is `Option<T>`. `occurs(e, T)` walks `e`'s declared type: `e == T` yes; a union, each member;
  a package record or sum, each field and payload in order, with the type's arguments substituted
  (`Wrap<Int>`'s `item: T` is an `Int`); a newtype, its `.value`; `Option<X>`, `X`; collections,
  functions, tuples and prelude types other than `Option`: no. Std types (not modelled, STD-1),
  `Unknown`, a variable or a type parameter: undecided, silent. A path guard stops recursive types.
  No: E0350 at the type argument, "no `T` can occur inside `E`". Before the walk, `e`'s type must
  be plain data: `is_data(e) == No` is E0250 at the call (UN-8), and the walk is skipped.
- **Union members** (`kinds.rs`). A member written twice in one union is E0196 at the repeat.

## Errors and recovery

- E0350 changes no type: the call keeps `Option<T>`. An E0351 call is `Unknown`; nothing reads
  its type to report again.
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
| UN-7 | An interface method mentioning `Self` beyond the receiver, called on a union or used as a union's bound | E0351 at a call, `No` for a bound (E0240): the per-member `match` cannot pass a `B` as `A`'s `Self`. Spec defect candidate, owner user |
| UN-8 | `find_cause` on a value that is not plain data (DOC-SPEC 9 "every plain data value") | E0250 at the call, as for `==` |
| UN-9 | The code for `main`'s `E` lacking `Show`; the rest of the entry point's shape | E0240 at `E`, as a bound not met. The shape (`io: Io`, `args`, the `Result` result) is not checked yet: open item |
| UN-10 | "Members are distinct nominal types": `A \| A`, `Int \| List<Int>` | A repeated member is E0196. Which types are nominal is not ruled (is `Int`? `List<Int>`?): open item, owner user |
| UN-11 | Members giving `m` through different interfaces | One E0351, for the first member's interface, naming the first member that lacks it |
| UN-12 | A union inferred as a value's type (`Some(e)` is `Option<A \| B>`), and one written as a call's type argument | Inferred unions are types of values and stay legal. A written call type argument is not checked yet (GN-11) |
| UN-13 | Tuples and newtypes in `find_cause`'s walk | A newtype's `.value` is a field, entered. A tuple is not a record or variant, not entered |
| UN-14 | `find_cause<Int>()` where a field is a refinement of `Int` | Found: a refinement's value is a value of its base (DOC-SPEC 4). The walk stops after 64 expanded types and is then silent |
| UN-15 | "`T` is a plain data type" in `find_cause<T>` | `T` must be `Data` as well as the receiver: E0250 at the type argument. A bare union argument is E0200 where written and nothing more |
| UN-16 | `e.m()` on a union where a member reaches `m` through two interfaces | E0220, fixed by `I.m(e)`, which takes the union when every member implements `I` (else E0351) |

Flips (rewritten to `Result<_, A | B>` on purpose): `check/0008` `size(v: Int | String)`, `check/0014`
`seen: Missing | Late`, `check/0022` `either(v: Pair | Wrapped)` (accepting), `check/1021`
`kind(v: Int | String)` (rejecting).

Rows updated in place: UN-1 (a bare union target is E0200 alone), MB-2 (unions closed over their
members), MB-12 (`find_cause` typed), EX-4 (checked).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0032-unions` | Accepts | `failure.retry_after()` on `Err(failure)` of `Result<Quote, A \| B>`; a union passed where `T: Retryable`; `main` with `Result<(), Cancelled>` and with a package error that implements `Show`; `find_cause<Inner>()` through a field, a payload, an `Option` field, a union member, and `e` itself |
| `check/1092-union-lacks-interface` | Rejects | E0351 for a member without the interface, for `merge(self, other: Self)`, for members through two interfaces (one); E0240 for a union where `T: Ord`; E0240 for a union passed where `T: Retryable` and one member lacks it; E0199 for a method no member gives |
| `check/1093-cause-cannot-occur` | Rejects | E0350 for a type not inside, one only inside a `List` field or a tuple, a generic record's argument that is not it; E0200 for no type argument; E0250 on a record holding a function |
| `check/1094-bare-union` | Rejects | E0196 for `A | A`; E0200 for a union parameter, result, field, `let` annotation, `List<A \| B>`, `Result`'s value argument, `impl I for A \| B` (nothing else) |
| `check/1095-main-show` | Rejects | E0240 for `main` returning `Result<(), Plain>` where `Plain` has no `Show`, and a union with one such member |

## Review

- spec-reviewer (design, 828b794): fix-then-ship, 7 MAJOR, all addressed in the note: `Self`
  beyond the receiver (UN-7, reported); std types undecided in `find_cause`; the four flips
  planned; plain data (UN-8); `main`'s code and shape (UN-9); distinct members (UN-10, partly
  deferred); the walk's newtype, tuple and substitution choices (UN-13). MINORs: UN-11, UN-12.
- spec-reviewer (review, 23b7cc3): fix-then-ship, 5 MAJOR fixed in the next commit: E0220 and
  the interface path on unions (UN-16), `find_cause<T>`'s `T` must be `Data` (UN-15), a
  refinement found as its base (UN-14), one diagnostic for `find_cause<A | B>`. MINORs fixed:
  `{…}` and E0351 name the failing member, a parameter's fix is its bound. MINOR deferred: 195
  pins only the union form of `main`'s error (open-items). The E0351 result type is now stated
  as `Unknown` in the note.
- rust-reviewer (review, 23b7cc3): fix-then-ship, 2 MAJOR fixed in the next commit: the walk's
  cap answered `No` (false E0350) and now is silent; `find_cause` and union calls cascaded off an
  unresolved bound. MINORs fixed: bound fixes for parameters, accepting walk cases (a
  self-referential sum, 70 distinct types, a growing generic) in 032.

## As built

- `main`'s check lives in `kinds.rs` (`main_show`); bare unions and repeated members in `kinds.rs`
  (`union_type`); union calls in `member.rs` (`union_call`); `find_cause` in `member.rs`, its walk
  in `Env::cause_occurs`. `195` pins the union form only: a package has one `main`.

## Rulings (rev 252)

The user ruled UN-1, UN-3, UN-7 and UN-10 (decisions.md). Built here: a union member must be a
type declared with `type` (E0200 at the member; the union lowers to `Unknown`, so nothing
cascades), a refinement judged by its base. `check/0008` and `check/1021` moved off `Int | String`;
`check/1092` now uses declared members for its `Ord` and parameter cases. `spec-examples/013` and
`014` re-extracted.
- spec-reviewer (review, 7b8da50): fix-then-ship, 3 MAJOR fixed in the next commit: `Self` inside a
  compared type in a law, the prelude `Add`/`Sub`/`Mul` laws (GN-18), and a union method is the
  interface every member implements (one member's own ambiguity no longer E0220, UN-16). MINORs
  fixed: `law_data` names a generic target's parameter, `!=` and generic cases in 196, the UN-10
  row names the prelude sums.
- rust-reviewer (review, 7b8da50): fix-then-ship, 1 MAJOR fixed in the next commit (`Option<Self>`
  in a law, and the `Self: Ord`/`Self: Show` hints, now silent). MINORs fixed: `law_data`'s hint,
  196 now has a two-file package, `Option<Self>`, generic targets and `<`/`{…}` on `Self`.
  spec-examples 013 and 014 were re-extracted from spec rev 252.
- spec-reviewer (review, 6ce0a1f): fix-then-ship, 1 BLOCKER and 3 MAJOR fixed in the next commit:
  `I.m(e)` on a union is E0199 with the receiver fix where `e.m()` reaches `I` (MB-8); `<`, `+`
  and `{…}` on `Self` in a law are reported (GN-19); `Sub` dropped from GN-18; a union's
  candidates come from its members' impls, so inherent methods do not hide them (UN-16). GN-18
  for `Add` and `Mul` kept and put to the user (open-items). MINOR case gaps fixed in 032, 192, 196.
- rust-reviewer (review, 6ce0a1f): fix-then-ship, 1 MAJOR fixed in the next commit (`law_data`
  skipped a lost bound); MINORs fixed: blanket targets skipped, GN-18 cases for `Mul`, a
  refinement, an unbounded and a lost parameter, `T: Add` without `Data`.
- spec-reviewer (review, 38d0f56): fix-then-ship, round-5 findings confirmed fixed; 1 MAJOR fixed in
  the next commit: a blanket `impl<T> I for T` of an interface with a `Self`-comparing law is E0250
  again (only a misplaced one is skipped, GN-20).
- rust-reviewer (review, 38d0f56): ship. MINOR deferred: `union_ifaces` scans every impl per call
  (GEN-1).
