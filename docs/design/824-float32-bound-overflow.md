# 824: Reject a Float32 range bound past Float32's range

**Implements:** DOC-SPEC 12 (refinement table, `Float in`), DOC-SPEC 4 (literal typing).
**Decisions:** amends BK-89 and TL-11f (ruled 2026-12-17, #824). **Status:** built

## Scope

A bound of a `Float32` range that is not a finite `Float32` value is a compile error, where
BK-89 rounded it to `±inf` and the type quietly admitted infinity. This covers a literal bound
(`0.0..=3.5e38`, `-3.5e38..`), a folded bound whose `+ - *` step leaves `Float32`'s
range (`2.0e38 * 2.0`), and a `Float32` constant bound whose value does (`let k: Float32 =
2.0e38 * 2.0`), on a `Float32` range or, through BK-89's "folded at its own root", on a `Float`
range. A bound that rounds to `Float32`'s largest finite value or less (`3.4028235e38`,
`3.40282356e38`) stays accepted, as does a `Float` range at `3.5e38`.

A plain `Float32` literal shares the threshold (the issue's "unless it shares the fix"): today
`range_errors` (`crates/agl-check/src/types/infer.rs` ~7138) rejects a literal whose `f64` value
exceeds `f64::from(f32::MAX)`, so `let t: Float32 = 3.4028235e38`, the shortest text of
`Float32`'s largest value and what `string.debug` prints for it, is a false reject while the same
text as a bound is accepted. Both now use one test: the literal's text read once as `Float32`
(`parse::<f32>`, as SR-20) is infinite. `3.4028236e38` stays rejected.

Out of scope: a constant whose own initializer overflows at run
time (`let k: Float32 = 2.0e38 * 2.0` alone stays accepted: `Float32` arithmetic gives `inf`).
`Float` (64-bit) folds keep TL-11f: a non-finite step folds to nothing.

## Design

- **Fold** (`crates/agl-check/src/lower/mod.rs`). In `apply`, a `Float32` step (`at.want ==
  Prim::Float32`) keeps its rounded result even when it is not finite, instead of `Fold::Unknown`.
  A literal leaf that is infinite as `Float32` is `Fault::Outside`, reported at the leaf with the
  literal message, wherever it sits in the bound (`3.5e38 * 0.5`, `-(-3.5e38)`); inside a
  constant's initializer (`at.inner`) the fault becomes `Fold::Misfit`: `let k: Float32 = 3.5e38` is already the constant's own
  `type-literal-unrepresentable`, and the bound `..=k` gets none (TL-11f, one diagnostic per root
  cause). So a bound, or a constant read at root `Float32`, whose leaves are all in range folds to
  the value `agl run` computes, `±inf` or NaN included. `Float` steps are
  unchanged.
- **Judge** (`crates/agl-check/src/types/refine_decl.rs`, `non_finite`, called from `bounds`
  before `judge` for `Kind::Float`): a `v` that is not finite is `type-literal-unrepresentable` at the bound's
  span, before the comparison with the level below. This also takes a `Float` (64-bit) literal
  bound past `Float`'s range (`Float in 0.0..=1.0e999`, accepted today with a cause-less
  `contract-refinement-not-proved` on each use), as `range_errors` already rejects
  `let x: Float = 1.0e999`. It is given the root (`want`) and names it, as the integer arm
  does:
  `` `3.5e38` lies outside `Float32` `` for a `Float32` base, `` …`Float32`, the root of `Low` ``
  for a level. The bound is quoted as its source text (the bound span's text, through `quoted` so a
  long one is cut; an exclusive high bound too, without `..<`), never as its value:
  `f64` Display prints `3.5e38` as 39 digits and a fold prints `inf`. A bound that is not a
  literal (a step, a `Float32` constant, or a `Float` constant read at `Float32`, #825) gets
  `` `2.0e38 * 2.0` has no finite `Float32` value `` instead, which also reads right for NaN. For a `Float`
  range bounded by a `Float32` constant the range named is `Float32`, the constant's.
- **Lowering of a rejected declaration.** `own_refinement` may still store an `inf` or NaN bound
  for a declaration already in error (reached through `refinement_of_type`); no pass after the
  error reports on it, pinned by uses of `Step` and `NotANumber` and a level `OverNaN` over
  `NotANumber` in 1595, which get no diagnostic. (A `bound_value` guard was tried and found to
  change nothing; removed in the fix pass.)
- **Literal check** (`infer.rs` `range_errors`): a `Float32` literal is out of range when its
  text, `_` separators removed (`literal_text`), read once with `parse::<f32>`, is infinite. A
  float literal token always has its text, so there is no second threshold; the `f64` test stays
  only for `Float`. The message is unchanged.
- The bound is not stored in `ends`, so no `type-refinement-range-empty` follows it.

## Errors and recovery

One `type-literal-unrepresentable` per non-finite bound, at that bound; the other bound is
judged as before. A level over a `Float32` refinement with its own non-finite bound
(`type Lower = Low in -3.6e38..` over a rejected `Low`) gets its own diagnostic: two written
bounds, two causes. Uses of a rejected type (`fn half() -> Big { 0.5 }`, `Big.of(x)`) get none. The declaration is then in error as for any bad bound: no `.of` check is built
and no cascade on uses (as `check/1590-*` today).

## Spec gaps

- **G1. A bound past `Float32`'s range** (BK-90, amends BK-89): an error, as ruled. Reuses
  `type-literal-unrepresentable`, the code a `Float32` literal past the range already gets
  elsewhere, so no new code.
- **G2. A folded bound that overflows** (BK-90): rejected the same way, ruled in #824's "Done
  when". A NaN from a fold (`inf - inf`) is not finite either and is rejected the same way. This
  amends TL-11f's "a `Float` result that is not finite is not folded" for `Float32` steps.
- **G3. When a `Float32` literal is out of range** (BK-90): DOC-SPEC 4 states the range rule for
  integers only. Reading: when its text rounded once to binary32 (SR-20) is infinite, so the
  literal check and the bound check share one threshold and `3.4028235e38` (and
  `3.402_823_5e38`) is a `Float32` literal.
- **G4. A `Float` bound past `Float`'s range** (BK-90): rejected by the same arm, naming `Float`.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0295-float32-bound-at-largest-finite` | accepts | `let t: Float32 = 3.4028235e38`, `3.402_823_5e38` and `3.40282356e38` as plain literals, bounds `3.4028235e38`, `3.40282356e38`, `-3.4028235e38..`, `Float in 0.0..=3.5e38`, a fold `1.0e38 * 3.0`; keeps 0292's `Float` range bounded by a `Float32` constant |
| `check/1595-float32-bound-past-float32` | rejects | literal high, literal low, exclusive high, `3.4028236e38` (past the halfway point), fold `2.0e38 * 2.0`, NaN fold `k - k`, `Float32` constant `k`, a constant `let j: Float32 = 3.5e38` whose own literal is the one diagnostic (`..=j` gets none), `Float` range by `k`, `Float in 0.0..=1.0e999` (names `Float`), a level over a rejected `Float32` refinement: one diagnostic each, none on uses of the types; plain literal `let x: Float32 = 3.4028236e38` |
| `agl-run/0285-float32-rounded-bounds` | re-blessed | `Big`/`Low` replaced by a range at `3.4028235e38`: `.of(inf)` is `None`, `.of(3.4028235e38)` is `Some` (and `-3.4028235e38` for the low end), in run and build |
| `check/0292-float32-bounds-round-to-infinity` | removed | its rejecting reading moves to 1595, its accepting part to 0295; BK-90 says they supersede it (BK-89's row still cites 0292, add-only) |

## Seen, not filed

- A finite `Float` bound past a `Float` level prints its value in full: `type A = Float in
  0.0..=1.0` then `type F = A in 0.0..=3.5e38` says "`350000000000000000000000000000000000000`
  lies outside `A`".
- `Float in 0.0..=k + 1.0` with an infinite `Float32` constant `k` gets `type-value-mismatch`
  rather than BK-90's message, since the `Float` step on it does not fold (TL-11f).
- Cross-root `Float` constant on a `Float32` range: ruling #825.

## Review

- spec-reviewer (design, on the draft): fix-then-ship — 4 MAJOR (inner literal cascade, `Float`
  root, G3 unrecorded, `ByM` cross-root) and 2 MINOR fixed in the note before cases
- spec-reviewer (review, dd783bb5): fix-then-ship — 2 MAJOR (leaf blame, `X2` unpinned) and
  2 MINOR (G4 ends, `j` on a `Float` range) fixed in 9b3171c6; round 2: ship
- rust-reviewer (review, dd783bb5): fix-then-ship — 1 MAJOR (`bound_value` arm untested, removed)
  and 2 MINOR (shared `literal_text`, wording) fixed in 9b3171c6; round 2: ship
