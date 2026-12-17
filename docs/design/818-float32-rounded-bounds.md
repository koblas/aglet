# 818: Float32 refinement bounds are rounded to Float32

**Implements:** DOC-SPEC 12 (refinement table, `Float in`, "proved statically for: Literals"),
DOC-SPEC 4 (float order). **Decisions:** resolves BK-87 (ruled on #818, 2026-12-17).
**Status:** built

## Scope

A `Float32` refinement's bounds are rounded to `Float32` once, where the check is lowered, and a
value is in range when its `Float32` value lies within the rounded bounds. `let t: Tenth = 0.1`,
`Tenth.of(0.1)` and `json.decode` then agree, in `agl check`, `agl run` and `agl build`.
`Float` (64-bit) refinements are unchanged. Nothing else changes: no new diagnostic, no new
syntax.

## Design

- **Lowering, the one source.** `own_refinement` in `crates/agl-check/src/lower/mod.rs` builds
  `ir::Refine::Float` from bounds folded at root `want`. When `want` is `Prim::Float32`, the fold
  works as `agl run` evaluates `Float32`: a literal leaf is read from its text with
  `parse::<f32>()` (one rounding, as lowering `body.rs` and both JSON decoders do; `f64` then
  `as f32` rounds twice and is wrong at a halfway point), a constant leaf is its `Float32` value,
  and each `+ - *` step is rounded to `Float32`. So `let hi: Float32 = 0.1 * 0.1` and
  `type H = Float32 in 0.0..=hi` give a bound equal to `hi`'s run-time value, and `H.of(hi)` holds.
  The result is stored widened to `f64` (exact). `meet` then works on rounded bounds.
- **Empty range.** `refine_decl.rs` `holds_none` (type-refinement-range-empty, SR-G2) judges a
  `Float32` range by its rounded bounds: `Float32 in 0.1..<0.100000001` is empty (both ends round
  to `0.1f32`) and is rejected at the declaration, once, with no diagnostic at its uses;
  `Float32 in 0.100000001..=0.1` holds `0.1f32` and is accepted.
- **Interpreter and decode.** `refine_holds` (`agl-interp`) and the built decode check
  (`agl_rt_jd_refine_float`, which widens a `Float32` value and compares it with the IR bounds)
  read the IR bounds, and a `Float32` value is already rounded, so both follow with no change of
  their own. BK-85's "tested against the unrounded bounds" no longer holds: the bounds it reads
  are now rounded. `agl-run/0271-build-json-float-refine` line `tenth rounded up` changes from the
  error to `Ok(0.1)` in both builds.
- **Built `.of` on a `Float` range.** `agl build` refuses `Expr::RefineOf` with a `Float` check
  today (`emit.rs`, only `Refine::Int` is built), so `Tenth.of(0.1)` could not agree under the
  build. This slice builds it beside the `Int` arm: widen a `Float32` value to `double` with
  `fpext` (exact), then test it as `refine_holds` does with `float_cmp`'s total order: NaN sorts
  above every number, so it passes a low bound and fails any high bound; `-0.0` equals `0.0`.
  Low bound: `fcmp uge` (true for NaN); high bound: `fcmp ole` / `olt` (false for NaN). `and` the
  results, then `self.option`. Comparing in `double` against the rounded bounds equals comparing in `float`.
- **Reports.** `agl run`'s refinement-failure report prints a bound with
  `float_debug(_, Float32)`, the shortest text of the rounded value (`0.1`), so no report shows
  `0.10000000149011612`. The checker's out-of-range diagnostics name the type, not the bound.
- **Checker, literal proof.** `Level::Float` in `types/infer/interval.rs` compares a literal's
  decimal value today. When the level's root is `Float32`, the literal's text is read with
  `parse::<f32>()` (so `1.0000000596046447753906250001` rounds up past `Float32 in 0.0..=1.0`, as
  lowering rounds it), then compared with the rounded bounds. So `0.100000005` (which rounds to `0.1f32`) is
  accepted by `Float32 in 0.0..=0.1`, and `0.100000009` (which rounds to the next `Float32` up) is
  rejected, as `.of` does at run time.
- **Nested bound check.** `refine_decl.rs` checks a level's float bound against its base's check.
  When the root is `Float32`, the bound is read as above before the comparison; the message still shows
  the bound as written.
- **No folding on the value side.** The checker proves a `Float` refinement only for a literal (and
  `-`, parentheses); `0.05 + 0.05` as a value is not folded today and stays unproved
  (`Fail::Literal { literal: false }`). The ruling does not change that.

## Errors and recovery

No new diagnostic. A literal past the rounded bound gets the existing out-of-range diagnostic at
the literal, once. A value literal too large for `Float32` is already rejected as unrepresentable
before this check runs. A bound is not range-checked against `Float32`: a bound past its largest
value rounds to `±inf`, like any other bound (`Float32 in 0.0..=3.5e38` holds `inf`). A fold
step whose result is not finite folds to nothing, as TL-11f says for `Float`.

## Spec gaps

- **What a `Float32` range means** (BK-87): its rounded ends, as ruled. New row BK-89 resolves
  BK-87. SR-20 pins the literal proof: a literal is
  rounded to the root's precision before it is compared.
- An empty or non-empty `Float32` range is judged by its rounded ends (part of BK-89).
- `.of` on a `Float` range is now built under `agl build` (part of BK-89, which also amends
  BK-85's "tested against the unrounded bounds").
- A bound past `Float32`'s largest value rounds to `±inf` (part of BK-89).
- A `Float32` constant used as a bound of a `Float` range is folded at its own root, so the bound
  equals the constant's run-time value (`let c: Float32 = 0.1 * 0.1; type T = Float in 0.0..=c`
  holds `0.0100000005`). Literal `Float` bounds are unchanged (part of BK-89).
- A nested-bound diagnostic on a folded `Float32` bound shows its shortest `Float32` text.
- An exclusive high bound `..<0.1` on `Float32` excludes `0.1` written as a literal, because both
  round to the same value. This follows from the ruling; pinned by case.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0290-float32-rounded-bounds` | accepts | `let t: Tenth = 0.1`; `0.100000005` rounds onto the bound; `0.7` against `Float32 in 0.7..` (bound rounds down); folded bound `0.1 * 0.1` accepts the literal `0.0100000005`; a nested level with the same bound; `Float in 0.0..=0.1` accepts `0.1` |
| `check/1590-float32-literal-past-rounded-bound` | rejects | `0.100000009` against `Float32 in 0.0..=0.1`; `0.1` against `..<0.1`; `0.69999993` below `0.7..`; `0.0100000015` past `..=0.1 * 0.1`; the halfway literal `1.0000000596046447753906250001` past `..=1.0`; `0.100000005` against `Float in 0.0..=0.1` (unchanged); nested bound `0.100000009` past `Tenth` |
| `check/0291-float32-range-holds-rounded-value` | accepts | `Float32 in 0.100000001..=0.1` holds `0.1` |
| `check/1591-float32-range-empty-after-rounding` | rejects | `Float32 in 0.1..<0.100000001`: range-empty at the declaration, none at its use |
| `agl-run/0285-float32-rounded-bounds` | accepts | `.of` (literals) and `json.decode` (both builds): `0.1`, `0.100000005` in, `0.100000009` out; `..<0.1` excludes `0.1`; `0.7..` accepts `0.7`; `H.of(hi)` for `hi = 0.1 * 0.1`; `Big.of(inf)` and `Low.of(-inf)` are `Some`; `Float` range unchanged; NaN passes `0.0..`, fails `..=0.1`; `-0.0` in `0.0..=0.1` |
| `check/0292-float32-bounds-round-to-infinity` | accepts | `0.0..=3.5e38`; `Low = Float32 in -3.5e38..` with `Lower = Low in -3.6e38..`; `(0.1)` as bound and value; `Float in 0.0..=c` for `Float32` constant `c = 0.1 * 0.1` accepts `0.0100000005` |
| `check/1592-float32-constant-bound-messages` | rejects | `Float in 0.0..=c` rejects `0.0100000008`; nested `Tenth in 0.0..=c` with `c = 0.100000009` names `0.10000001` |
| `check/1593-float32-paren-literal-bounds` | rejects | `(0.1)` as bound and value; a parenthesised halfway bound rounded once makes `..<1.0000001` empty (fmt drops the parentheses, so the case also carries `format-file-not-canonical`) |
| `agl-run/0271-build-json-float-refine` | changed | `tenth rounded up` now `ok` |

## Seen, not filed

- `agl test` generation (`forall.rs` `Bounds::with`, `float_in`) reads the IR bounds and follows
  with no change; no `test/` case pins a `Float32` refinement with an inexact bound.
- `.of` on `len` and `matching` refinements is still refused by `agl build`.
- `let x: Float32 = 3.4028235e38` (the shortest text of `Float32`'s largest value) is rejected as
  out of range: the value-literal range check compares the `Float` value with `f32::MAX`.

## Review

- spec-reviewer (design, uncommitted note): fix-then-ship — 5 MAJOR fixed in the note (single
  rounding by `parse::<f32>`, NaN under the total order, empty range by rounded ends, per-step
  `Float32` fold, a bound that rounds down), 2 MINOR folded into the note and BK-89
- spec-reviewer (review, 766cb2c9): fix-then-ship — 3 MAJOR (infinite bound, `Float32` constant
  under a `Float` range, recording) and 1 MINOR (message text) fixed in 6d987a45
- rust-reviewer (review, 766cb2c9): fix-then-ship — 2 MAJOR (unreached branches, note) and 3
  MINOR (one rounding helper, one literal-text reader, records) fixed in 6d987a45, 730f72eb and
  this commit
