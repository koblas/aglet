# 1091: Generated integers from the whole range and the code's constants

**Implements:** DOC-SPEC 12, "Generated integers" (16, rule 36). **Revises:** designs 037 and 427, decisions TS-21, TG-2. **Status:** built

## Scope
How `t.forall`, contract tests and law tests choose integers, and trying every argument set when
there are few. Not here: `agl query contracts`, `agl oracle-diff` (#1092), floats, lengths, text.

## Design
All in `crates/agl-interp/src/forall.rs`, but the walk for constants, which is a new module
`crates/agl-interp/src/constants.rs`.

- **`constants::of(prog, func) -> Vec<i128>`**, sorted and distinct: each integer constant `c` in
  `func`'s body, lambdas inside it, and `requires`/`ensures`/`old` clauses, and the same for each
  package function it names directly (`Expr::Call`, `Expr::Func`; one level), with `c - 1` and
  `c + 1`. Constants are `Expr::Int`, the integers of `Pat::Int` and `Pat::Range`, and the value of
  a named constant, which the interpreter computes (`Interp::constant`; only one whose value is an integer
  counts, one that stops gives nothing, and the steps and reports it made are put back, as in `keeps`). `known(e)` folds
  `Int`, `Const`, unary minus, `+`, `-` and `*` in `i128`, checked, to a fixed depth; anything else is `None`. So `60 * 60` gives 60 and 3600. The walk uses
  `agl_ir::walk::children` with an explicit stack.
- **The function walked** is `ContractTest::func`, or the running test function for `t.forall`. The
  interpreter keeps that id where it starts a test.
- **`Gen`** gains `consts: &[i128]` and `near: bool`.
- **`Gen::int_in`**: edge runs as now. Else, in this order: 1 in 10 an end or zero (as now); unless
  `near`, half of the rest one of `consts` within `lo..=hi`, if any is; unless `near`, half of what is
  left `wide`; else the window. With `o` the integer of the range nearest zero, the window is
  `o ± (s² + s)` cut to the range (now it starts at `lo` for a range below zero). `wide` picks a side of `o`
  that has room, then a bit count from 0 to that of the side's length, then a distance of that many bits.
- **`near`** keeps what the old rule could satisfy satisfiable. It is set, and stays set for everything
  drawn inside, in `distinct` after the first duplicate; in `holding` after the first `FAR_DRAWS = 10` redraws
  (those keep the record's size `s`; then come the `RECORD_DRAWS` of today, unchanged but for `near`); and in `contract` in a second
  round. Round one is today's: up to `DRAWS` sets. When it ends with fewer than `RUNS` accepted, round two draws
  up to `DRAWS` more, at the same sizes from 0 up (no edge runs), all near, and counts from 0 again. A near
  integer is drawn exactly as before this design: an end, or the window of `s² + s` around zero, or above `lo` when that misses the range.
- **Few values.** `Few::new(prog, codec) -> Option<Few>` gives the count, when at most `FEW = 1000`, and
  `nth(i)`. `Unit`, `Bool`, `Int`, `Instant` and `Duration` (with their bounds), `Tuple`, `Record`, `Newtype`, `Option`,
  `Sum`, `Union`, and integer `Refine` chains qualify. Every other codec, and a type deeper than
  `MAX_DEPTH`, does not. Counts multiply and add with a stop at the limit, so a wide type costs nothing.
  Order: mixed radix, the last field fastest, a sum's variants in declaration order, integers up.
- **`Interp::forall` and `contract`** run over `0..count` when there are few, and as now when not. A record
  whose invariant is false is skipped; the count is taken before that. Every run still draws its world's seed, so `--seed` still decides what `Rand`
  gives the body. Shrinking tries each candidate as a far run, with a tenth of the budget for all of them: one that
  is too slow is passed over, so it can't hide the failure already found. A type whose count is 0 is not few.
- **Steps.** An outermost run of a `t.forall` body has the test's step budget to itself, as each call of a contract test has:
  1,000 runs could not share what 100 did. A `t.forall` inside one shares that run's budget. After an outermost
  run the test is charged a `FEW`th of what it spent, rounded up, so a test still ends.
- **Far runs are cheap or given up.** An integer that is not near can make a correct function slow: `requires n <= 1_000_000_000`
  is now a value drawn. The far sets of one test (drawn sets that are neither edge runs nor near) share an allowance of a
  tenth of the step budget. One that runs out of it is given up, counted as neither accepted nor refused, and
  every later set is near. Edge runs, near sets and few-valued sets keep the whole budget, and fail when it ends, as now.

## Errors and recovery
No new code. E0830 (`test-inputs-unsatisfiable`) and a prose law's overflow message keep their form. Sampled: as
now, when over 90% are refused, but of each round taken alone; the numbers are round two's (`… of 1000`). When every set is tried, refusing most of
them hides nothing, so both are reported only when no set is accepted; the number is that of the sets
tried, skipped records left out. A function with no parameter is the case of one argument set. A type whose every value breaks its invariant stops as now (`no value of … found`).

## Measured
The eight functions and 82 wrong versions of the proof trial, each with an exact contract, 20 seeds: `agl test`
stopped 55.7 on average before (48 to 63) and 80.25 after (77 to 82). No correct version failed.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| GI-1 | What is an integer constant? | A literal, a pattern's literal or range bound, a named constant, and `-`, `+`, `-`, `*` of these. Not a refinement's bounds: they are the ends already |
| GI-2 | Which functions does one name directly? | Those called or used as a value in its body, lambdas and clauses; not a method reached through an interface or a type parameter that is not settled |
| GI-3 | What of a refused draw? | A record gets 10 more draws of every kind, then draws near zero. A contract or law test that accepted under 100 of 1,000 sets draws 1,000 more by the old rule, and fails when that round too refuses over 90%. So nothing the old rule could satisfy fails |
| GI-4 | E0830, and a prose law's overflows, when every set is tried | Only when none is accepted |
| GI-5 | Does the count include records that break their invariant? | Yes: 1,000 sets before any is skipped |
| GI-6 | Does `t.forall<Bool>` still run 100 times? | No, twice. A body that also uses `Rand` sees two seeds; `t.simulated` in a body over more values gives others |
| GI-7 | Steps of a `t.forall` | The budget is for each outermost run. One inside another shares its run's, and a thousandth of each run is charged to the test |
| GI-8 | A function too slow for a large value it accepts | A far set that runs out of a tenth of the budget is given up, and the rest are near. A stack overflow or a trap still fails: the clause admits the value. So a mistake beside a constant that is slow to reach can be missed, as it was before |
| GI-9 | May a `Set`, a `Map` or a `Char` be few? | No, as for a list |

INV-3 and INV-10 hold: the choice depends on the program and the seed alone.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0108-generated-integers` | accepts | The correct versions of `1083` and `1084`, a `requires` true for one value of 100 (GI-4), no parameters, records drawn again for an invariant (`Pair`), a few-valued record with one (GI-5) |
| `test/0109-generated-law-integers` | accepts | `Mat3.Mul` associative, which needs round two; a few-valued `Add` law where some sets overflow (GI-4) |
| `test/0110-forall-step-budget` | accepts | GI-7, with a low `steps` limit that 1,000 runs together exceed; GI-8, a loop to a large `requires` bound |
| `test/1090-slow-shrink` | rejects | GI-8: the failure found is reported though smaller values are too slow to try |
| `test/1088-nested-forall-steps` | rejects | GI-7: a `t.forall` that calls itself 40 deep stops at the budget |
| `test/1083-few-values-all-tried` | rejects | One wrong value of 1,000; one wrong pair of an enum and a `Bool`; a record with an invariant; `t.forall`; a law |
| `test/1084-constants-and-range` | rejects | Wrong at one value beside a literal, a named constant (one made by `/`), a product, a sum, a difference, a negative number, a match range, and the constant of a callee, called or passed as a value; wrong only in the middle of a range, above zero and below |
| `test/1085-few-values-none-accepted` | rejects | GI-4: `requires` false for every set |
| `test/1086-few-values-none-holds` | rejects | A few-valued record whose every value breaks its invariant: no value found |
| `test/1087-few-values-all-overflow` | rejects | GI-4: a prose law whose every set overflows |
| `test/1089-endless-for-every-value` | rejects | GI-8: a loop that never ends still fails at a near value |
| `test/1046-contract-e0830` | rejects, changed | `fiftieth`, `only_seven` and `not_three_but_big` may now find 100 sets, since constants meet their clauses. Each keeps its point with a clause no constant meets |

Unit tests: shares and range of `int_in`, `wide` at the ends of every integer type, `Few` counts (1,000 is few, 1,001 is not) and order, the
constants of a function (not those two calls away, GI-2), `near` inside a nested record.

## Seen, not filed
None.

## Review
- spec-reviewer (design, 8c58332b): fix-then-ship. 6 MAJOR and 2 MINOR, all settled above (GI-3 to GI-7, constants by value, `1046`, the added cases)
- rust-reviewer (review, 2c70b747): fix-then-ship. 1 BLOCKER, GI-7 left a test with no bound: fixed in the fix pass
- spec-reviewer (review, 2c70b747): fix-then-ship. 4 MAJOR: a near draw below zero, GI-8, the 90% limit (fixed in the fix pass), GI-9 (row and spec text). MINOR: a law wrong at a constant (case added); no case counts the runs of a few-valued test (the unit tests of `Few` do)
- rust-reviewer (round two, 2bd914ad): ship
- spec-reviewer (round two, 2bd914ad): fix-then-ship. 1 MAJOR, a slow shrink candidate hid the failure: fixed, `test/1090`
