# 485: E0250 at an impl whose type makes a law parameter not Data

**Implements:** DOC-SPEC 12 (law parameters, rev 524), DOC-SPEC 6 (GN-10 sentence). **Issues:** #485 (LT-8), #493 (LT-2c, ruling #475). **Status:** built

## Scope

- **Impl-side E0250 (#493).** DOC-SPEC 12, rev 524: "A law's parameter types must be `Data`
  (E0250): reported at the law when no implementation can make one `Data`, and at an `impl`
  whose type, put for `Self` and the interface's type arguments, makes one not `Data`." The
  law side is built (design 466, LT-2b). This slice adds the impl side and retires the
  "not built" outcome for a non-`Data` (law, impl) pair (LT-2).
- **Pins (#485).** E0821 suppression of the law-side E0250, and the binding of an interface's
  type parameter to the impl's interface argument in law tests.
- Not here: anything about which impls are law-tested (LT-1b) or how laws are lowered.

## Design

All in `agl-check`.

1. **Collect laws while typing.** At `SyntaxKind::LawDecl` (`types/infer.rs`, the arm that
   calls `law_param_data`), record for the enclosing interface `Def`, in declaration order, one
   `LawInfo { name, params: Vec<(name, Ty)>, self_eq: bool, flagged: bool }`. `Ty` is the lowered
   parameter type, `Self` and the interface's type parameters still free. `self_eq` is GN-10 for
   this law: its body compares `Self` with `==`/`!=` (today's `self_eq` set, now per law).
   `flagged`: some parameter type of the law already has a diagnostic (law-side E0250, E0800, a
   name error, E0821). `check_file` returns these; `lib.rs` merges them over files as it does
   `self_eq` today.
2. **Prelude `Ord`.** Its two `law` blocks (DOC-SPEC 6, LT-3) take only `Self`. `law_data` gives
   `Def::Prelude("Ord")` one synthetic `LawInfo { name: "antisymmetric", params: [("a", Self)],
   self_eq: false, flagged: false }`. The prose laws of `Add`, `Sub`, `Mul` are not `law` blocks
   and put no bound (GN-18): untouched.
3. **One check per impl** (`types/impls.rs::law_data`, generalised, same call site). Skips, as
   today (GN-20): a bare-union target, a misplaced impl, a `lost_param` target, an impl on a
   refinement (`over_base`). New skips, one root cause: an impl whose interface arguments have the
   wrong count (E0200), and an impl whose header (target or interface arguments) already carries a
   diagnostic (E0250/E0240 for a bound on a type or interface parameter, name errors). Then walk
   the laws in order, skipping `flagged` ones; for each, its parameters in order: substitute the
   target for `Self` and the impl's interface arguments for the interface's type parameters; the
   first with `Env::is_data == Tri::No` (the impl's own bounds apply, so `impl<T: Data>` passes)
   gives E0250. A law with no such parameter but `self_eq` and a target that is not `Data` gives the
   GN-10 E0250 (today's message). The first hit ends the impl: **one E0250 per impl**, at its
   target type.
4. Message for the parameter rule: "`{I}.{law}` takes `{p}: {written}`, which is `{substituted}`
   here and not `Data`: a law's parameters are generated, so {why}", `why` as in today's
   `law_data` (`add the bound `T: Data`` when an impl parameter is the cause, bare or inside).

## Errors and recovery

- E0250 at the impl target only; after it the package is not clean and no law is lowered, as for
  every E0250. No cascade at the impl's members or its uses.
- A law already reported at the law (any diagnostic in a parameter type): no impl report for it,
  one root cause. Another law of the same interface may still report at the impl.
- An impl on a refinement (`over_base`) keeps its own diagnostic and gets no E0250.
- `no_generator` in `lower/laws.rs` stays as the general fallback (LT-2: listed, fails as not
  built, never skipped): a refinement with no value (`Named.labelled`), and any pair whose
  `is_data` is `Maybe`/`Unknown` with no diagnostic. A pair that is `No` can no longer reach it.

## Spec gaps

- **LT-2c (supersedes LT-2b's impl sentence and LT-2's "not built" for non-`Data` pairs).**
  Ruling #475 picks reading B. Choices left open, made here: which parameter is named (the first,
  laws in declaration order, parameters in order); a law flagged at the law suppresses only itself;
  GN-10 runs only when no parameter is reported, so one E0250 per impl; prelude `Ord` counts
  through its `Self` parameter.
- **GN-10 only.** A law that compares `Self` with `==` but takes no `Self` (it builds one through
  a generic function) keeps today's GN-10 message; pinned in 1304 (`Built`).
- **Records amended** (rows added, not rewritten): LT-2c; LT-2b's impl sentence and LT-2's
  not-built for a `No` pair superseded; LT-3's "not built on a non-`Data` type" now an E0250;
  GN-20's skip list governs LT-2c too.
- **Breaking.** Cases that implement `Ord` or a law interface for a non-`Data` type, or as
  `impl<T: Ord> Ord for W<T>` without `T: Data`, move to a `Data` type or add `T: Data`, keeping
  what they pin; rejecting ones (`check/1130-std-ord-cycle`, E0251) must still give only their
  own code. `test/1051-law-fails` loses `Thunk` and `test/1056-generic-impl-law-fails` loses
  `Holder<fn() -> Int>` and `Plain.Zed`: those are now 1304's `Fun`, `Tag`/`W`, `Conv for B`.
  The builder lists every moved case and what it pins in the PR body.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0105-law-data-at-impls` | accepts | `impl<T: Data>` generic impls; `impl Ord` for a record of `Data`; `Conv<X>` whose law takes only `x: X`, implemented as `Conv<Int>` for a type holding a `fn` (only substituted parameters count); an interface without laws on a non-`Data` type |
| `check/1304-law-data-at-impls` | rejects | E0250 at the target: `a: Self` holding a `fn` (`Keep`); blanket `impl<T> Tag for T`; `Ord` for a newtype over a `fn` (`Fun`) and `impl<T: Ord> Ord for W<T>`; `Conv<fn() -> Int> for B` naming `x`; `impl<T> Conv<T> for D<T>` (add `T: Data`); first law first parameter (`Order.first.a`); flagged law gives nothing, `==` included (`Apply`); a later clean law still reports (`Pair.second.b`); one E0250 where GN-10 also applies (`Same`); GN-10 message alone (`Built`); nothing more at a header with its own E0250 (`Need`) or E0200 (`Conv for C`); nothing at uses (`uses`) |
| `check/1307-law-param-integration-type` | rejects | #485: a law parameter typed with an integration file's type in a plain spec file is E0821 alone, no E0250 at the law or its impls |
| `check/1096-law-needs-data` (existing) | rejects | re-blessed: impls whose laws take `a: Self` now get the parameter message |
| `test/1059-generic-impl-law-binds-arg` | rejects | #485: `impl<T: Data, U: Data> Conv<U> for Duo<T, U>` with a law that fails for every `x`: counterexample prints a `U` value, so `X` binds to `U` |

## Review

- spec-reviewer (design, note draft): fix-then-ship — 6 MAJOR (flagged law vs GN-10, header skips, GN-10-only pin, order pins, moved not-built cases, recovery pin) and 3 MINOR (records, `no_generator` fallback, rejecting moved cases) folded into this note and 1304
- spec-reviewer (review, 0e96d086): fix-then-ship — 4 MAJOR (duplicate/overlap E0250, 1096 `Ranked` GN-10 pin, 1057 fn-type integration pin, target header skip unpinned) and 3 MINOR (law order pin, depth limit recorded in LT-2c, records) fixed in b9287908
- rust-reviewer (review, 0e96d086): fix-then-ship — 4 MAJOR (duplicate/overlap via `shadowed`, union, `over_base` and target-skip pins) and 1 MINOR (`prelude_ord` comment) fixed in b9287908, a85755fb; no second round (the fix pass kept the design; `clash.rs` now skips a shadowed impl's E0220, pinned in 1304)
