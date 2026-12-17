# 825: Float constants and their folds as Float32 range bounds

**Implements:** DOC-SPEC 4 (refinement bounds), ruling #825 (2026-12-17). **Pitfalls:** none;
decisions SR-20 (round once), BK-89, BK-90. **Status:** built

## Scope

The ruling: a `Float` constant, or a `+ - *` fold over `Float` constants and literals, may bound
a `Float32` range; its `Float` value is rounded once to `Float32`. A value past `Float32`'s range
stays `type-literal-unrepresentable`. Same in the checker, `.of`, `json.decode`, `agl run`, `agl
build`.

What main does today (measured at 984cb40c): the acceptance already holds. `same_root` lets any
float root stand for any float root, so `0.0..=m * 2.0` (`m: Float`) is accepted, not a
`type-value-mismatch` as the issue says. What differs is the meaning: `apply` folds the whole bound
at `Float32`, rounding `m`, each literal and each step to binary32. So `m * 3.0` with `m = 0.3`
folds to `0.90000004` (per step), where the ruling's `Float` value `0.9000000000000001` rounds once
to `0.89999998`. Literals inside such a fold are read as `Float32` too, so `m * 4.0e38 * 0.5`
(`2.0e38`, fits) is rejected today at `4.0e38`.

This slice changes the meaning to the ruling's. Not in scope: `Float` ranges (unchanged; a
`Float32` constant on one stays BK-89's lossless reading), `/` (not folded, IV-9).

## Design

All in `crates/agl-check/src/lower/mod.rs`; run and build take the checker's folded value
(`bound_value`, `lower/mod.rs`), so no change in `agl-interp` or `agl-llvm`.

- `reads_float_constant(env, unit, n) -> bool`: walks bound `n`'s own nodes (not into constant
  initializers) and is true when a `NameExpr`/`FieldExpr` resolves (`consts::bound_item`) to a
  constant whose root is `Float`.
- `bound_fold(env, unit, n, Float32)`: when that holds, the bound is a `Float` expression. Fold it
  with `want = Float` and a new `FoldAt` flag `for_float32: true`, then round the result once
  (`to_float32`) at the end, where the existing end-of-fold rounding already sits. Otherwise the
  BK-89 per-step `Float32` fold is unchanged (literal-only bounds, `Float32`-constant bounds).
- Under `for_float32`, literals are read as `Float` (their f64 value), steps are f64, and a step
  that is not finite is kept (as the `Float32` path keeps it) instead of folding to nothing, so the
  rounding gives an infinity and the BK-90 check rejects it at the bound. The flag passes into
  the initializers of the constants the bound reads, so `let big: Float = 1.0e308 * 10.0` read as
  the bound is infinite and rejected at the bound too (on its own, as a `Float`, it stays as is).
- Under `for_float32`, a literal whose text is past `Float`'s range (`1.0e999`) is the root
  cause: `type-literal-unrepresentable` at the literal naming `Float`, as BK-90 does for a
  `Float` bound.
- A bound that reads a `Float` constant but does not fold (`m / 2.0`, `m.max(2.0)`, `math.pi`,
  a call) is typed as a `Float` (the SR-G2b fallback with root `Float`, not `Float32`): it is
  accepted with no known value (IV-9), as on a `Float` range, so uses are not proved. A
  `Float32` constant in it (`k / m`) is then the ordinary typed mismatch at `k`. Narrower is
  raised only when the bound folds; a fold that gives up falls through to this typing.
- Under `for_float32`, a leaf constant of root `Float32` is a type error at that constant (new
  `Fault` variant or `Named` with a message saying the bound reads a `Float` constant): DOC-SPEC 4
  has no implicit widening, so `k * m` with `k: Float32`, `m: Float` is ill-typed as an expression.

## Errors and recovery

- `type-literal-unrepresentable` at the whole bound when the once-rounded value is infinite
  (`m * 4.0e38`, `m * 1.0e308 * 10.0`), naming `Float32`. `4.0e38` is a legal `Float` literal, so
  the literal is not the root cause here; BK-90's "at the literal" stays for `Float32` folds only.
- `type-value-mismatch` at a `Float32` constant read in a bound that reads a `Float` constant. One
  diagnostic per bound; the bound is then bad and its uses get none (as for any `Fold::Bad`).
- A `Float` constant with its own error stays a misfit: no second diagnostic.

## Spec gaps

1. Which bounds are `Float` expressions: those that read a `Float` constant (the ruling's "fold
   over `Float` constants and literals"). A bound of literals only stays `Float32` (BK-89).
2. Mixing `Float32` and `Float` constants in one `Float32` bound: `type-value-mismatch` at the
   `Float32` constant. The ruling is silent; this is the ordinary typing of `k * m`.
3. A `Float` step that overflows, in the bound or in a constant it reads, in such a bound: rejected at the bound, not left unfolded as
   TL-11f does for a `Float` range, because the ruling says a value past `Float32`'s range is
   `type-literal-unrepresentable`.

4. A bound that reads a `Float` constant and does not fold is typed as a `Float`, value unknown
   (IV-9), one diagnostic per root cause (`k2 / m` with both `Float`: none).
5. DOC-SPEC 4 says nothing converts implicitly; the ruling makes one exception, a `Float` bound
   value rounded to a `Float32` range. BK-91 names it as a DOC-SPEC 16 candidate, and names the
   asymmetry that a `Float` range still accepts `k * m` (#827).

Recorded as BK-91, amending TL-11f ("a constant of another root") and BK-90 ("pending #825").

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0296-float-constant-fold-float32-bound` | accepts | `0.0..=m`, `0.0..=m * 2.0`, `2.0 * m`, `-m..=m + 0.5`, `m * 4.0e38 * 0.5` (f64 literal, fits after rounding); a literal proven against the once-rounded bound |
| `check/1596-float-constant-fold-float32-bound-rejects` | rejects | `m * 4.0e38` and `m * 1.0e308 * 10.0` (`type-literal-unrepresentable` at the bound); `k * m` (`type-value-mismatch` at `k`); `0.0..=i`, `i: Int` (`type-value-mismatch`); `0.9` into `0.0..<m * 3.0` (not proved: once-rounded bound is `0.89999998`) |
| `check/0297-float-constant-type-name-float32-bound` | accepts | `Lim.third * 3.0` (an `impl` constant) folds the same way: `0.9` proved against `Lim.third * 3.0..` |
| `check/1597-float-constant-float32-bound-edges` | rejects | `0.9..<third * 3.0` (`type-refinement-range-empty`); `T in 0.0..=0.90000004` over `T = Float32 in 0.0..=third * 3.0` (outside `T`); `0.0..<Lim.third * 3.0` not proving `0.9`; `m * 1.0e999` (at the literal, naming `Float`); `big` with `big: Float = 1.0e308 * 10.0` (at the bound); `k / m` and `m / k` (`type-value-mismatch` at `k`, typed); NaN from `big2 * 10.0 - big2 * 10.0`; a `Float32` constant inside a `Float` initializer read by the bound; `huge = 1.0e999` read alone and in `huge * 2.0` (one diagnostic, at the constant) |
| `check/0298-float-constant-unfolded-float32-bound` | accepts | `m / 2.0`, `m.max(2.0)`, `math.pi`, `math.pi * 2.0`, `k2 / m` typed as `Float`, no value; `m * m * m` (held constant); `lim.third * 3.0` (`module.name`) proving `0.9` |
| `check/1598-float32-constant-chain-in-float-bound` | rejects | a `Float32` constant folded from another, read in a bound with a `Float` constant: one mismatch at it |
| `agl-run/0290-float-constant-fold-float32-bound` | runs | `.of` and `json.decode` on `0.0..=m * 3.0` at `0.90000004` (`None`) and `0.0..<m * 3.0` at `0.9` (`None`), in `agl run` and `agl build` |

`check/1595-float32-bound-past-float32`'s `X2` comment ("ruling pending, #825") is updated; its
diagnostic is unchanged (`f2` alone reads a `Float` constant; its value rounds to infinity).

## Seen, not filed

- A `Float` range accepting `k * m` is an unsound accept: filed as #827.
- `Float32 in 0.0..=math.pi * 4.0e38` is accepted with no known value (std constants do not fold, TL-11f); no value can be built under it.

## Review

- spec-reviewer (design, note draft): fix-then-ship — 5 MAJOR, 2 MINOR fixed in the note; one out-of-slice finding filed (#827)
- spec-reviewer (review, a914cd64): fix-then-ship — 4 MAJOR, 1 MINOR: unfolded bounds now typed as `Float` (gap 4 changed), cases added
- rust-reviewer (review, a914cd64): fix-then-ship — 1 MAJOR (untested branches, cases added), 2 MINOR fixed (dedicated fault variant, walk comment)
- spec-reviewer (review round 2, 9b6e6379): ship
