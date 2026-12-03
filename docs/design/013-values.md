# 013: Slice 008d, types used as values

**Implements:** DOC-SPEC 4 (user types; a refinement is built with `.of`; "a `pub opaque type`
exports its name but not its constructor"), 6 ("an interface is not a type: there are no
interface-typed values"), 12 (`R.of(x)` returns `Option<R>`).
**Picks up:** VIS-1 (`m.State`, `Positive(3)`), CHK-2 (E0170 on interface calls), TY-1 #5.
**Status:** built

## Scope

The open-items row for 008d named four code families. Design review r1 cut it three ways:

| In (008d) | Out |
| --- | --- |
| E0199 for a type with no constructor used as a value: a sum, a refinement, an interface, a prelude or std type with no constructor, a type parameter, a foreign type (VA-1) | E0910 and `sql.Statement` (T-17, N-19): **slice 008g** |
| `R.of(x)` typed `fn(B) -> Option<R>` for a package refinement `R` over `B`; E0197 for `m.R.of` on a `pub opaque` refinement (VA-8) | Interface-path calls `I.m(a)` (MB-8, VA-3 to VA-5): **slice 008h**, after the user rules on MB-8. Review r1's findings 1–7 are its input |
| | `.of` on prelude refinements and sized integers (`Natural.of`, `Int8.of`): STD-1 |

Two items on the row close with no code:

- **E0170 on interface calls is moot** (VA-6). An interface `FnSig` cannot take a clause (P-28,
  E0050), and a function of `impl I for T` cannot be deprecated (MD-1). So no call reaches a
  deprecated function through an interface.
- **E0171 on `Ty` identity (TY-1 #5).** N-27's comparison was probed wherever it could differ
  from type identity: `Self` against the type's name, `m.T` against `T`, `List<Box>`,
  `fn(Box) -> Int`, a refinement against its base, swapped type parameters, a union inside
  `Result`, bound order. All agree. The item is closed. `Self` is pinned both ways; `m.T` against `T`
  was already pinned in `check/0014` (VA-7).

## Design

**A. A type used as a value** (scope walk, `scope.rs`). An upper-case name in an expression
resolves under `Want::CtorOrType` (N-22). The use is E0199 at the name when all three hold:
- it finds a type;
- no constructor has that name (so `type Done = | Done` and the prelude's `Cancelled` are
  values);
- the name is not a path base (`Pct.of`, `Walk.walk`, `m.T.f`).

The message says what the type is and how to make a value:

| Type | Message | Fix |
| --- | --- | --- |
| Refinement: package, or the prelude's `Natural`, `Positive`, `Byte` | "`Pct` is a refinement, not a constructor: `Pct.of(x)` checks a value and returns `Option<Pct>`, and a literal of its base type takes the type from context, as `let p: Pct = 3`". The `let` example only for an integer base; a generic refinement "returns an `Option`". A `pub opaque` one from another module: "…its checked constructor `m.Opq.of` is private to module `app.m`" | Review, `Pct(` → `Pct.of(`, only for a package refinement whose `.of` is visible, as the callee of a call with one positional argument. The type pass drops it unless the expected type is undecided (an inference variable included), or `Option` of `Pct` or of something undecided |
| Sum: package, or the prelude's `Option`, `Result`, `Ordering`, `TrapKind`, `Timed` | "`Color` is a sum type, not a value: name a variant, as `Red`". The example is the first variant, written as this file reaches it: `Red`, or `m.Red` through an import, with `(…)` when it has fields. A `pub opaque` sum from another module: "…its variants are private to module `app.m`" | None |
| Interface: package, or the prelude's `Show`, `Ord`, `Add`, `Sub`, `Mul`, `Data` | "`Walk` is an interface, not a value: its methods are called on a value of a type that implements it" | None |
| A numeric prelude type (`Int(x)`) | "`Int` is a type, not a value: there are no casts; convert with a named method, as `x.to_int()` or `f.round()`" | None |
| Any other prelude, std or foreign type | "`Io` is a type, not a value" | None |
| Type parameter | "`T` is a type parameter, not a value" | None |

The rules apply in this order:
- **Visibility first.** A private `m.State` keeps its E0197 (slice 007), and so does a `pub opaque`
  record `m.Box`, or a std opaque type such as `time.Duration` built as a value.
- **`m.State`**, the case VIS-1 named, is a `pub opaque` sum. It gets the sum row (VA-2), not
  E0197: a sum has no constructor named after it, opaque or not.
- **Once per name per file**, as other E0199s are (N-17).
- **The type pass** types the use `Unknown`. A call on it types its arguments and gives
  `Unknown`, so no E0200 follows.

The walk records each refinement fix with the call node, as `wholes` records E0161 fixes. The
type pass keeps the fix only when the call's expected type is unknown or an `Option`
(`types::check_file`, after `wholes`, before PAT-1's retain).

**B. `R.of`** (type pass, `member.rs::type_member`). For a package refinement `R` over base `B`,
with no `of` of its own in an inherent `impl` (which wins), and no type parameters (VA-9):
- **`R.of`** is a function `fn(B) -> Option<R>`. Its argument is checked against `B` (E0200), and
  its result is `Option<R>`.
- **Other members** of a refinement stay open (MB-2), so nothing new is reported.
- **`m.R.of` from another module, on a `pub opaque` refinement,** is E0197: "`m.Pct.of` is the
  checked constructor of a `pub opaque` refinement, which module `app.m` does not export"
  (VA-8). The scope walk reports it with the other `m.T.f` paths. `m.Pct` stays usable as a
  type.

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0199 | A type with no constructor used as a value | `Unknown`. A call's arguments are still typed |
| E0197 | `m.R.of` on a `pub opaque` refinement from another module | `Unknown` |
| E0200 | `R.of`'s argument is not its base; its `Option<R>` result where something else is expected | As for any call |

A use that already has E0199 or E0197 from the walk gets nothing from the type pass.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| VA-1 | A type with no constructor used as a value (`Color`, `Pct(3)`, `Walk`, `Int(x)`) | E0199. Under N-21 the name has no value or constructor, and E0200 has no expected type to compare against. DOC-SPEC 6 says an interface has no values; DOC-SPEC 4 says a refinement is built with `.of`. A DOC-SPEC 16 candidate, because E0199's text says "unknown" |
| VA-2 | `m.State` for a `pub opaque` sum | E0199 (VA-1), not E0197: no constructor is being hidden |
| VA-6 | E0170 on interface calls | Moot: no interface method can be deprecated (P-28, MD-1) |
| VA-7 | E0171 on type identity (TY-1 #5) | N-27's comparison agrees with type identity on every probed input. Closed |
| VA-9 | `.of` on a generic refinement (`type Few<T> = List<T> len 1..=3`) | Left open, as other refinement members are (MB-2): `Few.of([1])` is `Unknown`. Typing it needs the type argument inferred from the base |
| VA-8 | **For the user.** `pub opaque` on a refinement: DOC-SPEC 4 hides "its constructor or fields", and a refinement has neither, so `opaque` would change nothing (a second spelling, INV-8) | `R.of` is the refinement's checked constructor, so `pub opaque` hides it: `m.Pct.of(3)` from another module is E0197. Literals at `m.Pct` are E0700's slice (DOC-SPEC 12). DOC-SPEC 13's `pub opaque type Str` exports a `Str.of`, though it is not a refinement |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0025-values` | Accepts | `Pct.of(3)` as `Option<Pct>`; `let p: Pct = 3`; a record and a newtype as function values; `type Done = \| Done` and the prelude's `Cancelled` as values; `Pct.of`, `m.T.f` as path bases; `m.Pct.of(3)` on a `pub` refinement; `Opq.of` inside the module of a `pub opaque` refinement; a user's own `Code.of` winning; `Few.of([1])` left open (VA-9); `match` on a sum's variants |
| `check/0014-deprecated-clause` (edited) | Accepts | VA-7: `Self` against `Counter` |
| `check/1042-deprecated-replacement-signature` (edited) | Rejects | VA-7: `other: Self` against `other: Int` is E0171 |
| `check/1071-type-as-value` | Rejects | E0199 for a local sum, `m.State` (opaque), `m.Color` (not opaque, example `m.Red(…)`), the five prelude sums, `json.Value`, `m.Walk`, a package refinement, `Pct(3)` with its review fix, `let _: Int = Small(4)` and `let _: Option<Tiny> = Wide(2)` with no fix and no E0200, `Positive(3)` with no fix, `m.Level(2)` with its fix, `m.Opq(3)` with none, a `String` and a generic refinement, an interface, `Show`, `Int(x)`, `Io`, a foreign type, a type parameter. Once per name per file. `m.Box` and a private `m.Hidden` stay E0197 |
| `check/1072-refinement-of` | Rejects | E0200 for `let n: String = Pct.of(3)` and for `Pct.of("x")`; E0197 for `m.Opq.of(3)` on a `pub opaque` refinement |

## Review

- spec-reviewer (design, r1): fix-then-ship. A and B are buildable. C (interface-path calls)
  rests on MB-8, which is unruled, and carries seven MAJORs: `Self` from the expected type
  (MB-9), a silent second spelling, generic interface arguments fixed by the impl, an index
  complete for std types (E0231), `Walk.walk` as a value, receiver modes, refinement receivers.
  C moved to slice 008h with those findings as its input. Fixed in A and B:
  - opaque refinements (VA-8, for the user);
  - B's rejecting pins, and the accepting pins for a variant named like its type;
  - the fix offered only where `Option` fits;
  - the variant example as the file reaches it;
  - the prelude sums named;
  - the `Int(x)` wording;
  - E0197 over E0199 for a private type.
- rust-reviewer (review, 26d01ee): fix-then-ship. MAJORs fixed: a user's own `of` wins over the
  built-in; the prelude kinds live in `std_lib` beside `PRELUDE_TYPES`, with a unit test that
  classifies every prelude type; pins for the std branch, `m.Walk` and every prelude sum. MINORs
  fixed: the fix kept only for `Option` of the same refinement; the call set is a `HashSet`.
  Left: the once-per-name key ignores kind (N-17), and a first bare `Pct` suppresses a later
  `Pct(3)`'s fix.
- spec-reviewer (review, 26d01ee): fix-then-ship. MAJORs fixed: `m.Opq(3)` no longer offers the
  hidden `.of`; the `let` example only for integer bases, "an `Option`" for a generic refinement;
  generic `.of` recorded (VA-9) and pinned; pins for a foreign type, the std branch, the prelude
  sums, `m.Walk`, and `Opq.of` in its own module. `Walk.walk` dropped from 025's plan, since
  interface paths are 008h's. MINORs fixed: a rejecting `Self` pin in 142; `Option`'s example is
  `Some(…)`, its first variant in DOC-SPEC 4; `Str.of` noted beside VA-8; inference variables
  named in the fix rule.
