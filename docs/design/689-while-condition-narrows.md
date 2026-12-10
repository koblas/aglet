# 689: a `while` condition narrows its body

**Implements:** DOC-SPEC 12 (narrowing), ruling on #689. **Pitfalls:** IMP-13. **Status:** built

## Scope

The ruling on #689 adds a narrowing source: a `while` condition narrows its loop body the way an
`if` condition narrows its `then` branch. For a `var`, the fact ends at the first thing in the body
that can change the `var`, by the liveness rule of design 612. Euclid's GCD (`while y != 0 { x % y
… }`), `while y > 0` on a `Natural` and `while d != 0 && t < 3 { a / d }` are accepted.

Depends on #691 (design 662): the "not zero" fact that `!= 0` gives a divisor. The cases that use
it are written after #691 is on `main`.

The brief asked for `while i < n { xs[i] }`-style index bounds. AGL has no indexing (DOC-SPEC 6:
`xs.get(i)` returns an `Option`) and the checker tracks no relation between two names (DOC-SPEC
12), so `while i < xs.len()` proves nothing about `i`. The interval case is instead a `Natural`
counter guarded by a literal bound and passed to a refined type (`Int in 0..=9`).

Out of scope: `while let` (a pattern, not a condition; IMP-22 keeps it to `Some`), facts after the
loop (see *Spec gaps*), `loop` and `for`.

## Design

One change, in `Prover::narrow` (`crates/agl-check/src/types/infer/interval.rs`), the arm for
`WhileStmt`:

- When the walk reaches a `WhileStmt` from its body (`child` is the last child, the condition is
  the first), call `guard(cond, true, "the loop condition")` first, exactly as the `IfExpr` arm does
  for its `then` branch. This applies to every narrowed name: immutable parameters, `let`s and
  `var`s. `mut` parameters stay un-narrowed (VN-5: the early return before `narrow`). So it is a
  new arm or a split of today's arm, which is gated on `var`: only the stop below stays
  `var`-gated. `cond` already gives `&&` both sides when true, nothing for `||` when true,
  and `!` swapped; intervals from `<`, `<=`, `>`, `>=`, `==`, and `Fact::Not(0)` from `!= 0`
  (design 662).
- Then keep today's rule, for **any** child, the condition included: when the loop changes the
  `var` anywhere, stop the walk (`changed_in`), so no fact from outside the loop reaches the read.
  A read in an inner loop's condition must stop there too: in
  `while y != 0 { while x % y > 0 { y = 0 } }` the second inner pass sees `y = 0`. The condition's own fact was
  taken before the stop.
- A `mut` call on the `var` inside its own condition (`while y != 0 && clear(mut y)`) is already
  `call-arguments-overlapping`, so no case pins a condition that changes the name.
- A read in the condition itself (`child` is the condition) gets no fact from its own loop.
- The `DeferStmt` arm stays as it is and is met first on the walk from a deferred read, so
  `while y != 0 { defer use(x % y); y = y - 1 }` stays refused.

Liveness needs no new code. `live(cond)` compares the condition's start against the last change
that `last_change(u, id)` finds, and that function counts only changes whose point is before the
read in the text, minus those that cannot run on the way (VN-9). So:

- a change later in the body (`x % y` then `y = t`) does not end the fact: the condition runs again
  before the next pass reads `y`;
- a change before the read in the body, or inside the condition (a `mut` call on the right of
  `&&`), ends it;
- a read inside a nested loop that changes the `var` stops the walk at the inner loop, so the outer
  condition is never reached.

This is sound because each pass enters the body only after the condition held, and from the start
of the body to the read nothing changed the `var` (`continue` goes back through the condition).
A non-`var` name (parameter, `let`) cannot change at all.

The why-trace cites the condition like an `if` guard: "the loop condition on line N proved …", and
"… ended it" for a dead one, through the existing `trace_guard`.

## Errors and recovery

No new code. Fewer `contract-divisor-zero` and `contract-refinement-not-proved` reports; none new.

## Spec gaps

- **WN-1.** DOC-SPEC 12 lists no `while` source and leaves the `while c { }` row of the loop table
  empty. Ruling #689: the condition narrows the body, true side, ended by a change as for a `var`
  guard (612). Supersedes NZ-4.
- **WN-2.** Nothing is learned after the loop, not even the negated condition. A `break` leaves
  with the condition true, and the spec gives no rule; IMP-13 says use the full range when no rule
  applies. Conservative; a later ruling can add it.
- **WN-3.** `||` in a `while` condition narrows nothing in the body (the `||` rule gives facts only
  when false, DOC-SPEC 12).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0NNN-while-condition-narrows` | accepts | WN-1: GCD (`y != 0` proves `x % y`, change after read); `while y > 0` on `Natural` (`s / y`, `y - 1` into `Natural`); `while d != 0 && t < 3 { a / d }` on a parameter; `var i: Natural` counter with `while i < 10 { need(i) … }` into `Int in 0..=9`; `!` swap; a change in the other branch of an `if` before the read (VN-9); `if f { y = 0; continue }` before the read (never-guard) |
| `check/1NNN-while-condition-fact-ends` | rejects | WN-1: change before the read in the body (divisor and refinement); read in a nested loop that changes the `var`. WN-2: read after the loop. WN-3: `||` condition. A condition on another name. NZ-2: `while y != 0 { need_positive(y) }` stays refused (the fact proves only a divisor) |
| `check/0NNN-while-condition-narrows` (same case) | accepts | an inner loop that does not change the name passes the outer fact through, in its body and in its condition; `defer` on a parameter |
| `check/1NNN-while-condition-fact-ends` (same case) | rejects | read in an inner loop's body and in its condition when the inner loop changes the `var`; read in the loop's own condition (`while x / y > 0 && y != 0`, parameter); `mut` parameter (VN-5); `defer` reading a `var` the body changes (VN-8); shadowing `let y` in the body; the why-trace for a body change cites the loop condition and the assignment |
| `check/1524-divisor-nonzero-guard-lost` (#691) | rejects | drop `gcd` and its NZ-4 comment, now accepted (moves to the accepting case); NZ-4 row amended to "superseded by WN-1", no case; design 612's "while conditions still give no facts" line updated |

## Seen, not filed

- `docs/language/contracts.md` lists only `if`, a `Never` `if` and `match` as narrowing sources;
  `&&`/`||`/`!` and `var` narrowing are missing. Fixed in this slice's docs update.

## Review

- spec-reviewer (design, 526737ec): fix-then-ship — 4 MAJOR (stop for any child, nested-loop and own-condition twins, VN-5 mut param, VN-8 defer) and 3 MINOR (NZ-4 amend, trace, shadowing) folded into the note
- spec-reviewer (review, 46dc4899): ship — 3 MINOR: live-condition trace pinned in 544ce40e, accepting twins for WN-3 and own condition added in 544ce40e, rev 816 header kept (rev 816 changes only constructor text)
- rust-reviewer (review, 46dc4899): fix-then-ship — 1 MAJOR (two trace outcomes unpinned) fixed in 544ce40e, 1 MINOR (snapshot comment) fixed in 544ce40e, 1 MINOR (loop line after a live condition) kept as pinned wording
