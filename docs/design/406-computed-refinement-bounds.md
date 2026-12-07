# 406: Computed and qualified constants in refinement bounds, decode reach through generics, E0700's `.of` fix

**Implements:** DOC-SPEC 3 (`Range`), 4 (operators), 5 (constants, E0260 reach), 12 (refinements,
interval rules, E0700 fixes), 13 (`decode` checks the refinement). **Pitfalls:** none specific.
**Status:** built

Follows design 305 (#414). Closes #406 (TL-11c), #409 (TL-11e), #410 (E0700 `.of` fix at a blamed
level; the issue calls it "IV-19d", an id already taken, so it is recorded as IV-19e).

## Scope

1. **#406.** A bound reads a value through arithmetic, a negated constant, a module-qualified
   constant and an integer type's `min_value`/`max_value`, besides TL-11b's literal-or-constant
   chain. Bound expressions in this foldable subset are typed, with their errors at the bound.
2. **#409.** `json.decode<T>` in a generic function reaches the refinements of each instantiation's
   type argument, so a constant reaching such a call (called or taken) is E0260.
3. **#410.** E0700's `.of` fix names the expected type, offered only when its `.of` is built.
   With ruling #429 (DOC-SPEC 12 rev 510), a chained refinement's `R.of` takes the root (or the
   first `pub opaque` level of another module), so the fix clears the diagnostic.

Out of scope, each a `deferred` issue: `min`/`max`/`abs`/`clamp` in a bound (DOC-SPEC 12 gives
them a point; here IV-9, #420); type errors in bound forms outside the foldable subset
(`0..=Int.nope`, `0..=Natural.max_value`, a call, #421); a generic method decoding an `impl`'s
type parameter (#422).

## Design

**Typed folding (#406), `lower/mod.rs`.** `bound_fold` becomes a recursive folder, still the one
reader for checker and lowering (`folded_bound`, `bound_int`, `own_refinement`). It folds
against an expected root `want` (in a bound: the refinement base's root for `in`, `Int` for
`len`; inside a constant's initializer: the constant's declared root) and yields `Value(Num)`, `Bad(Diagnostic)`, `Misfit` or
`Unknown`.

- `ParenExpr` → inner. Unary `-` → negate. Integer literal: only when `want` is an integer
  type (never read as a `Float`, INV-8). Float literal: only when `want` is a float.
- `BinExpr` `+ - *` on both kinds; `/` and `%` on integers only (IN-11: truncate toward zero,
  `%` takes the dividend's sign). `Float` `/` is not folded (IV-9). Values computed in `i128`
  over the mathematical integers (DOC-SPEC 12) or `f64`, which must stay finite (else `Unknown`).
- A name or path `bound_item` resolves to a constant → its declared root must be `want`; its
  initializer folds in its own unit with `want` = that root, and its value and every intermediate
  value must lie in that root's range.
- `bound_item` also resolves `m.cap`: `m` an import of a package module (`Target::Module`), `cap`
  an item of its table. E0260 edges (`refine_edges`) see it too.
- `P.min_value`/`P.max_value`, `P` an integer primitive no item shadows → `P`'s range end, when
  `P` is `want`.
- Anything else (a call, a method call, another member) → `Unknown` (IV-9). Inside a
  constant's initializer that holds even for a form the type pass rejects (`Natural.max_value`,
  E0199): bad bounds are fixed before the type pass runs, so its E0700 at uses stays, as today
  (#421).
- Budget: `FOLD_LIMIT` = 1024 nodes per bound, beside `MAX_DEPTH` constant hops → `Unknown`.

What a failure yields depends on where it is (**every `Misfit` has a root diagnostic elsewhere**):

| Failure | In the bound itself | Inside a constant's initializer |
| --- | --- | --- |
| Literal or constant of the other kind/root, `P` not `want` | `Bad`: E0200 at the leaf, as SR-G2's bare literal and bare constant | `Misfit` (the type pass's E0200) |
| Integer literal too large for any type | `Bad`: E0201 at the literal (SR-G2) | `Misfit` (today's) |
| Zero divisor | `Bad`: E0710 at the divisor | `Misfit` (the type pass's E0710) |
| `i128` overflow | `Bad`: E0201 at the bound (its value lies past every type) | `Misfit` (E0261) |
| Intermediate or result outside the constant's root | — (bound is over the mathematical integers) | `Misfit` (E0261, or the error that stops evaluation) |

`refine_decl` reports a `Bad` once at the declaration and marks it bad (IV-19), so its uses report
nothing. A folded value that passes flows through today's literal paths: E0201 for an end outside
the base, an empty range, a negative `len`, an exclusive high counted by its last value.

**Decode reach at instantiation (#409), `types/infer` + `types/consts.rs`.** No type is
substituted, so nothing grows and no cap is needed:

- `decode_refines(env, ty) -> (Vec<(unit, decl)>, Vec<ParamId>)`, moved out of `decode_reach`
  (same limits): the package refinements a decode of `ty` checks, and the type parameters it
  reaches.
- `decode_reach` keeps pushing `Reach::Refine` for the refinements, and pushes
  `Reach::DecodeParam(p)` for each parameter `p` reached.
- Each node with `facts.targs` whose item is a package generic function, called or named as a
  value, pushes `Reach::Instance { callee, targs, taken }`.
- `consts::edges`: per function node, `P(f)` = parameters whose argument `f` decodes: its
  `DecodeParam`s, plus, for each `Instance` of `g` in `f` and `p` in `P(g)`, the parameters
  `decode_refines(targ_p)` reaches. Fixpoint over sets of parameters (monotone, finite). Then
  each `Instance` site in `h` gets an edge to each refinement `decode_refines(targ_p)` reaches,
  `p` in `P(g)`; a `taken` one joins the value-call hub as `Reach::Taken` does (TL-6).
  `api/graph.rs` ignores the two new variants.
- `R.of` through a type argument: a type parameter has no `.of`, so there is nothing to carry.

**E0700 fix (#410), `types/infer/interval.rs`.** `e0700` takes the expected type `chain[0]` beside
the blamed level. The `.of` fix is `<Expected>.of(x)`, offered only when `lower::refinement`
(what fills lowering's `ids.refines`) builds the expected type; otherwise no `.of` fix, for every
E0700 kind. Message and `clamp` fix keep the blamed level.

**`R.of` takes the root (#429, SR-Gb), `types/infer/member.rs`.** `refinement_of` types `R.of`,
called or taken, with parameter `of_param(R)`: walking down from `R`'s base, the first level that is
an opaque refinement of another module (`opaque_elsewhere`), else the root. The run-time check is
unchanged: `lower::refinement` already meets every level down to the root, and a value of the
stopping level satisfies the levels below it. So the `.of` fix clears its E0700.

## Errors and recovery

No new codes. New sites: E0200, E0201, E0710 at a bound leaf (one per bound, the first; the
declaration is then bad, IV-19, no E0700 at uses). E0260 gains edges through generic instances.
A `Misfit` stays silent at the bound, its constant holding the error. An `Unknown` bound stays IV-9.

## Spec gaps

- **TL-11f.** A bound folds when its DOC-SPEC 12 interval is one point built from literals,
  constants, `min_value`/`max_value`, `+ - * / %`, negation, parentheses, typed as DOC-SPEC 4
  types them. Over the mathematical integers: `0..=Int.max_value + 1 - 1` is `Int.max_value`
  (a bound is never evaluated). Narrower than DOC-SPEC 12: `min`/`max`/`abs`/`clamp`, `Float /`.
- **TL-11e.** E0260 reach through a generic is per instantiation, static (DOC-SPEC 5), through
  called and taken instances.
- **IV-19e.** The `.of` fix names the expected type, built, or is not offered (DOC-SPEC 12).
- Rows TL-11b, TL-11c, TL-11d, IV-9, IV-9b, SR-G2 are amended by a new section that names them.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0056-refinement-computed-bounds` | accepts | `String len 0..=cap + 1`, `50 + 50`, `-cap`, `limits.cap`, `Int8.max_value` in an `Int8` bound, `cap * 2`, `-7 / 2`, `-7 % 2`, a `Float` sum, `Int.max_value + 1 - 1`; values inside proved |
| `check/0057-decode-generic-refinement-reach` | accepts | generic decode, no cycle; nested generic; `decode<List<T>>`; inferred type argument |
| `check/1221-refinement-computed-bound-errors` | rejects | value outside a computed range (E0700); computed end past base, empty computed range, negative computed `len`, exclusive computed high (E0201); `0.0..=1 + 2`, `0..=a + 1` with `a: Int8`, `0..=Int8.max_value` (E0200); huge literal in a sum (E0201); `0..=10 / 0` (E0710); `i128` overflow in a bound (E0201); mixed-type and zero-divisor constants feeding a bound: their one error, no E0700; `0..=lim()` stays IV-9 with no `.of` fix |
| `check/1222-decode-generic-refinement-cycle` | rejects | `let cap: Int = dec<Box>()`; #409's `via`; two generics deep; `List<T>`; inferred argument; a taken `dec` called through a value |
| `check/1223-refinement-computed-bound-cycle` | rejects | E0260 through `-cap`, `cap * 2` (one through `limits.cap` cannot be written: it needs an import cycle, E0154) |
| `check/1430`, `1207`, `1206`, `1370`, `1132`, `1139`, `1431` | re-blessed | `.of` fix names the expected type or is gone; `1206`'s `Computed`, `Negated`, `Qualified` fold; `1370` keeps IV-9 through calls |
| `test/0061-refinement-computed-bounds` | runs | `Capped.of` and `json.decode` at run time with a computed bound |
| `check/0079-refinement-of-takes-root` | accepts | `Small.of(n)` with `n: Int` over `Pct`; a `matching` chain's `ShortSku.of("c-300")`; `Small.of` taken as `fn(Int) -> Option<Small>` |
| `check/1259-refinement-of-opaque-stop` | rejects | another module's `pub opaque` middle level: `R.of` takes it, so an `Int` is E0197, that level is accepted |
| `test/0063-refinement-of-takes-root` | runs | `Small.of` from an `Int`, called and taken: 5 and 10 are `Some`, 50, 500 and -1 are `None` |
| `check/1430`, `1431` | re-blessed | `Small.of(n)` with `n: Int` and `Above.of(1)` no longer need the base proved |

## Review

- spec-reviewer (design, round 1): fix-then-ship — 2 BLOCKER, 5 MAJOR fixed in the note (typed folding, failure table, parameter-set fixpoint, taken instances, cases); 3 MINOR: 2 fixed, `min`/`max` deferred (#420)
- spec-reviewer (design, round 2): fix-then-ship — 2 MAJOR: `len` folds at `Int` (fixed); an errored form in a constant stays `Unknown`, since bad bounds are fixed before the type pass (deferred #421); 1 MINOR fixed (`i128` overflow at the bound is E0201)
- spec-reviewer (review, 6efd700a): fix-then-ship — 6 MAJOR fixed in 139f0c9a (Float `%`/non-finite recorded, fold budget recorded and pinned, Misfit rows pinned, leaf forms pinned, fixpoint precision pinned); `R.of` takes its base, so a chained refinement's `.of` fix does not clear E0700: ruling #429; 1 MINOR fixed
- rust-reviewer (review, 6efd700a): fix-then-ship — 4 MAJOR fixed in 139f0c9a (huge literal in a `Float` bound is E0200, total `fault_diagnostic`, constants memoised per fold, untested branches pinned); 3 MINOR: `bound_root` shared (fixed), fixpoint cost deferred (#430), left-first `Bad` kept by design
