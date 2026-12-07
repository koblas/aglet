# 436: drop a `requires` check a call proves, and E0701 for std clauses

**Implements:** DOC-SPEC 12 (Contracts: "Certainly true removes the run-time check. Anything else
is checked at run time"); DOC-SPEC 13 (std.rand `int`: "requires low <= high"). **Pitfalls:**
IMP-13 (sound).
**Issues:** #436 (IV-23), #440 (IV-25). **Builds on:** design 286. **Status:** built

## Scope

- **#436.** A call whose argument intervals make a `requires` clause of its callee true, and safe
  to evaluate, at every value they allow skips that clause at run time. Only `requires`: the spec
  names no elision for `ensures`, and none is built (no ruling sought).
- **#440.** `Seeded.int` and `Secure.int`, the std functions DOC-SPEC 13 gives a `requires`, are
  judged for E0701 like a package function.
- Left: `agl api` `traps` still reports `Contract` for every contract (over-reports, which is
  sound); its precision is #458. Overflow elision stays #437. Whether a clause that may overflow
  counts as "certainly true" was ruling #457: it keeps its check (DOC-SPEC 12, rev 516).

## Design

**A strict proof** (`interval.rs`, `fn proved(c, args) -> bool`). The judge's `True` was built to
be sound for `False` only, and is not enough to drop a check: `eval` meets each result with the
root range, so `requires n * 2 >= 0` with `n` in `0..=Int.max_value` reads as true, yet traps
`Overflow` at run time for large `n`; and Kleene `Unknown || True` is `True`, yet the left side
runs first and may trap. A clause is proved only when, recursively, with no Kleene shortcut:
- `Bool(true)`; a `Cmp` whose two terms evaluate **strictly** and compare `True`; `Not(x)` with
  `x` strictly `False`; `And`/`Or` whose both sides are strictly decided and combine to `True`.
- Strict term evaluation: every operation's unclipped result lies inside the root range (no meet
  that cuts), no divisor holds zero, `abs`/`neg` of a range that holds the root minimum is not
  strict; a parameter without an interval is not strict.
- Any `Clause::Unknown` part, a tainted argument (IV-19b) or an empty interval (RQ-5) makes the
  clause not proved. Proved implies the judge's `True`, never the reverse.

**Per-call result.** `Prover::requires` already walks each `ReqSite` clause by clause. For a judged
site it now also records, in the checker's facts keyed by the call node (the node lowering's
`call(n)` receives; per unit, like the other facts), a `Vec<bool>` with one entry per `requires`
clause of the callee in declaration order, counted on the same basis lowering's `contract()` uses
(a clause with no expression is skipped by both). A site skipped (an `Unknown` argument, a covered
argument) is recorded as nothing; a clause not proved is `false`.

**IR.** `Expr::Call` gains `proved: Box<[bool]>`, empty when nothing is proved (no allocation).
Only the lowering of a direct call to a package function (`body.rs` `call(n)`) fills it; every other
constructor (`run`, `find_cause`, `mono.rs`) passes empty. `CallValue`, dispatch through an
interface, the `forall` generator (`requires_fail`) and the generated `.contract` tests never carry
one, so they keep every check.

**Interpreter.** `eval.rs` passes the call's `proved` into `contracted(body, c, proved, loc)`;
clause `i` is skipped iff `proved.len() == c.requires.len()` and `proved[i]`. A length mismatch
checks every clause (never a guessed index). Each `requires` clause evaluated adds one to a
`requires_checked` count held on the run, returned with the run's results (not a process-wide
static, so parallel tests do not share it).

**Std clauses (#440)** (`member.rs`, beside `STD_CONTRACTS`). Std ASTs are dropped after lowering,
so a std callee has no syntax to summarise. A table `STD_REQUIRES` maps `rand.Seeded.int` and
`rand.Secure.int` to a hand-built `Summary`: parameters `self` (no interval), `low`, `high` (Int
range), one clause, text `requires low <= high`, `Cmp(Le, Param(low), Param(high), Int)`. A unit
test checks the table names exactly the functions of `STD_CONTRACTS`. `ReqSite.item` becomes
`callee: Callee { Fn(Item) | Std(&'static str) }`; the std branch of `value_member` records the
site, mapping labelled arguments `low`/`high` by name and the receiver as `self`. The summary memo
keys on the callee. A std call is never elided: the native checks `low <= high` itself
(`natives/rand.rs` `draw_int`, SM-15), and lowering builds `Expr::Std`, not `Expr::Call`.

## Errors and recovery

- **E0701** at a std call, same text shape as 286: ``this call makes `requires low <= high` of
  `Seeded.int` false: `low` is 10 and `high` is 1 here; ...``. Same skips as 286 (argument typed
  `Unknown`, argument with its own error). One per call (RQ-4). No new code.
- Elision emits nothing. A proof that fails just keeps the check. Never panics: proof walks the
  same capped clause tree.

## Spec gaps

Rows in `docs/decisions.md`: RQ-1 amended (std functions judged, #440), RQ-2 amended (a std
callee's clause is hand-summarised, RQ-8), IN-6 amended (`requires` proved at a call is elided),
API-6 amended (`traps` still lists every contract, #458); new:
- **RQ-6, what "certainly true" must mean to drop a check.** The strict proof above: true at every
  allowed value *and* evaluating without a trap. A clause true but able to overflow keeps its check,
  so elision never removes a trap the program would raise. Ruled in #457; DOC-SPEC 12 (rev 516)
  now says so.
- **RQ-7, where elision applies.** Per clause, per direct call to a package function; a call
  through a function value, an interface dispatch, a generated contract test and the `forall`
  generator check every clause. Only `requires`.
- **RQ-8, std `requires`.** Judged from a hand-written summary of DOC-SPEC's clause text; never
  elided, since the native checks the condition itself.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0092-std-requires-proved-or-unknown` | accepts | `Seeded.int`, `Secure.int` with `low < high`, `low == high`, negative bounds, narrowed (`if a <= b`), unknown arguments, a call in a lambda and in a test file (RQ-1, RQ-8) |
| `check/1287-std-requires-certainly-false` | rejects | E0701 for `Seeded.int(low: 10, high: 1)`, `Secure.int` literals, a narrowed else branch (`a > 5` against `5`), negative bounds, a test-file call; one E0201 and no E0701 for an out-of-range literal argument; one E0199 for an unknown name; one E0201 and no E0701 for an argument whose refinement bound has an error (IV-19b). A std call in a clause cannot be written (`mut self` receiver, capability) |
| `test/0067-requires-proved-calls-run` | accepts | Proved calls run and give their results: literal, narrowed, refined (`Positive`), a refinement `self` receiver, a two-clause callee with one clause proved (RQ-6, RQ-7) |
| `test/1051-requires-unproved-still-trap` | rejects | `Contract` traps at an unknown argument, through a function value, at an unproved second clause, in a generic callee; `Overflow` traps for clauses true but able to overflow: `n * 2 >= 0`, Kleene `n * 2 > 0 \|\| n >= 0`, `n.abs()` at `Int8.min_value`, `n / -1` at `Int.min_value` (RQ-6) |

The test cases pass or fail the same with or without elision (elision is unobservable in output
until #458). The elision itself is pinned by an `agl-check` test that compiles source, runs it and
reads `requires_checked`: a proved call checks 0 clauses; an unknown call 1; the same proved
arguments through a function value 1; each RQ-6 overflow shape 1; a two-clause callee with one
proved 1; a std call 0 (natives are not clauses).

## Review

- spec-reviewer (design, a9a45889): fix-then-ship — 6 MAJOR fixed in the note and cases (ruling
  #457 opened, API-6/IN-6 amended and #458 opened, relational narrowing case, cases now compile,
  RQ-6 shapes pinned, std recovery cases), 3 MINOR fixed (receiver on a refinement, DOC-SPEC 13
  cited, mask counted as lowering counts)
- spec-reviewer (review, 15027711): fix-then-ship — 1 MAJOR (no divisor pin) fixed in 98a88f9d,
  3 MINOR fixed in 98a88f9d and RQ-6/RQ-7 rows (both-sides rule recorded as a choice, generic,
  receiver, refined and module calls pinned)
- rust-reviewer (review, 15027711): ship — 3 MINOR fixed in 98a88f9d (decide/truth grid test,
  receiver and module pins, misaligned-mask test)
