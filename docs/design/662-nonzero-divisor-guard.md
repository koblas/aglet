# 662: a `!= 0` guard proves a divisor nonzero

**Implements:** DOC-SPEC 12 (interval rules, `a / b`; narrowing), ruling on #662 of 2026-12-10.
**Pitfalls:** none new. **Status:** built

## Scope

A divisor that is a local, read where a live guard says it is not zero, no longer gets
`contract-divisor-zero`. The guards are those narrowing already reads (`if`, `else`, `&&`, `||`,
`!`, and the rest of a block after an `if` whose block is `Never`), so these all clear it:

- `if count != 0 { total / count }`, `if 0 != count { … }`, `if !(count == 0) { … }`
- `if count == 0 { … } else { total / count }`
- `if count == 0 { return 0 }` followed by `total / count`, and the same with `||`

The ruling supersedes decision IV-17 for divisors only: the interval itself still has no gap, so a
refinement site (`contract-refinement-not-proved`) and the interval of `a / b` are unchanged.

A wildcard or binding `match` arm after an arm that matches 0 gets the same fact (NZ-3, from
DOC-SPEC 12's "narrow the same way"). Left out: a divisor that is not a bare local
(`total / (count + 0)`), and #645 (citing the guard in the diagnostic).

## Design

All in `crates/agl-check/src/types/infer/interval.rs`. `Fact::Not(0)` is already produced by
`compare` for `!= 0` and for `== 0` when false; `apply` drops it unless zero is an end. Keep it:

- Split `Prover::narrow` into `narrow_facts(n, id, var, trace) -> (Vec<Fact>, bool)`, which walks
  the guards exactly as today (the `var` liveness of design 612 included), and `narrow`, which
  applies them. No behaviour change.
- New `Prover::nonzero(d) -> bool`: `d` unparenthesized is a `NameExpr` resolving to a local that
  narrowing reads (immutable, or a `var`; a `mut` parameter is not narrowed, VN-5), and
  `narrow_facts` at `d` holds a `Fact::Not(0)`. Not memoized: it runs only for a divisor whose
  interval holds zero.
- `Prover::divisors` skips a divisor for which `nonzero` holds.
- `narrow`'s `match` step adds `Fact::Not(0)` for an arm with no pattern interval after an arm
  whose pattern holds 0 (`arm_skips_zero`); `nonzero` checks the same for a name bound by such an
  arm.
- A divisor's trace (`Trace::divisor`) cites a guard whose only fact is "not 0", so a fact that a
  change ended is explained as DOC-SPEC 12's diagnostic section asks.

Sound for the reason narrowing is: a live fact holds at the read, and a `var` fact dies at the next
change that can run before it.

The headline's suggested guard becomes `if <d> != 0 { … }`, the guard the `needed:` line asks
for, and only for a divisor that `guardable` accepts; otherwise it says to bind it with `let` and
guard that name.

## Errors and recovery

No new diagnostic. `contract-divisor-zero` is emitted at fewer sites, with the new headline and,
for a dead guard, one more `because:` line.

## Spec gaps

NZ-1 to NZ-3 in `docs/decisions.md`. NZ-1 amends DOC-SPEC 12's `a / b` row (spec text proposed in
the PR); IV-17 is left as written, superseded for divisors by NZ-1.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0154-divisor-nonzero-guard` | accepts | `!=`, flipped, `!(==)`, `else` of `==`, early return, `||` early return, `&&`, `%`, a `var` not changed, a `let`, a closure, `match` arms, zero at an end (IV-17) |
| `check/1524-divisor-nonzero-guard-lost` | rejects | another name, reassigned, `!= 1`, wrong branch, `mut` parameter, no `Positive`, loop, `defer`, `mut` pass, nested assignment, `&&` exit, shadowing, right of `||`, computed divisor |
| `check/1371-divisor-may-be-zero` | rejects | re-blessed: `not_zero` now accepted |

## Seen, not filed

- `while y != 0 { x % y }` is refused: a `while` condition is not a narrowing source (#689, ruling).
- `if d < 0 || d > 0 { a / d }` is still refused: `||` gives no fact in its true branch.
- `UPDATE_EXPECT=1 cargo test -p agl --test query_suite` writes a `stderr.txt` into query cases
  that never pinned one (`conformance/query/1005-interval-bad-place` and five more).

## Review

- spec-reviewer (design, 045ea291): fix-then-ship — 4 MAJOR fixed (trace citation, `match` arms,
  liveness cases, NZ-2 pin), 2 MINOR fixed (NZ-1 framing, headline). IV-17 row left unedited
  (add-only rule). Built in the main session, not `slice-builder`: a few lines in one module.
- spec-reviewer (review, 79b9949a): fix-then-ship — 2 MAJOR fixed (NZ-3 rejecting cases, operand
  citation), 3 MINOR fixed (always-zero headline, NZ-3 extends IV-4, explain text). `while`
  narrowing filed as ruling #689.
- rust-reviewer (review, 79b9949a): fix-then-ship — 1 MAJOR fixed (`and not 0` wording pinned by
  1524 `arm_ranged`), MINOR 2 and 4 fixed; MINOR 3 (memoize the skip-zero fact with `arm_trim`)
  not taken: three lines of duplication against a new memo field.
