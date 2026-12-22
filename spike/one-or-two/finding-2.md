# Experiment 2, second run: the finding

**The rule now gives "undecided".** With the incremental check from #928, both JIT paths meet both budgets in all four package shapes. The best one, `jit-incr`, still takes 2.26 times as long as the interpreter on the G1 tasks, between the rule's limits of 2 and 5. The first run gave "two are needed" because checking alone took over a second; that is gone.

## What changed since the first run

The same rule, tasks, package shapes and machine (Apple M1 Max, 10 cores, 32 GB, macOS 27.2.1), on `main` at 8d1c1594. Ten runs a cell, 4,680 runs in all. The points below were written down before the run, but not blind: the first run's numbers and #928's own timings were known, and "undecided" was expected.

- **Warm** now includes the check results `agl` keeps from its last run, as it does by default. The rule uses these figures.
- **Scratch** is new: the same tool with the check cache off.
- Every run gets an edit no other run had, and each path has its own check cache, so no run finds its edit already checked.
- Dropped, since no finding used them: cold runs of the G1 tasks and of every test in a package.

## The rule applied

Median ms from a one-function edit to the first result, slowest shape, running the edited module's tests:

| Path | 10,000 lines (200 ms) | 100,000 lines (1 s) | G1 ratio | Outcome | First run |
| --- | --- | --- | --- | --- | --- |
| interp | 65, meets | 610, meets | 1 | - | - |
| aot | 167, meets | 677, meets | 13.0 | two are needed | two are needed |
| aot-incr | 170, meets | 658, meets | 12.6 | two are needed | two are needed |
| jit | 62, meets | 540, meets | 2.60 | undecided | two are needed |
| jit-incr | 74, meets | 568, meets | 2.26 | **undecided** | two are needed |

**With the check cache off** the outcomes are the same, but closer: `jit-incr` takes 105 and 953 ms, and some single runs went over 1 s (the slowest took 1,165 ms). So the module-path fix in #928 was enough to change the outcome, and the cache gives it room.

**With every test compiled**, not only the edited module's, `jit-incr` still misses 1 s at 100,000 lines: 1,325 ms on `wide`, against 262 ms interpreted. Read that way the rule would still say "two are needed". As in the first run, the rule was applied to the edited module's tests, which was my reading and was fixed before that run.

## Timings at 100,000 lines

Median / worst of ten in ms:

| Shape | interp | aot | aot-incr | jit | jit-incr | First run: interp | First run: jit-incr |
| --- | --- | --- | --- | --- | --- | --- | --- |
| plain | 241 / 245 | 356 / 382 | 358 / 390 | 261 / 274 | 253 / 263 | 596 | 605 |
| templated | 264 / 272 | 388 / 511 | 379 / 391 | 288 / 299 | 273 / 292 | 801 | 808 |
| modules | 610 / 644 | 677 / 777 | 658 / 722 | 540 / 655 | 568 / 663 | 1157 | 1167 |
| wide | 262 / 272 | 394 / 421 | 389 / 405 | 286 / 292 | 281 / 332 | 729 | 743 |

With every test in the package compiled, medians:

| Shape | interp | aot | aot-incr | jit | jit-incr |
| --- | --- | --- | --- | --- | --- |
| plain | 243 | 540 | 429 | 465 | 354 |
| templated | 270 | 775 | 534 | 710 | 473 |
| modules | 588 | 1813 | 898 | 1897 | 970 |
| wide | 262 | 1811 | 1360 | 1788 | 1325 |

Checking is still over 90% of the wait for `jit-incr` with the edited module's tests. With every test compiled, code generation is now the larger part on `wide`: 868 of 1,325 ms, mostly the emitter writing the whole module again.

## What would move the outcome

- **To "one is enough on speed":** cut about 3 ms from `jit-incr` on a G1 task, which now takes about 24 ms against the interpreter's 11 ms. Close to 4 ms of the gap is process start alone, because the spike's binary has LLVM linked in; without that gap the ratio would be 1.9. Loading LLVM later or keeping a process alive might do it. Neither was tried. The other 9 ms or so is generating code and linking it.
- **To "two are needed":** hold the budgets to every test in a package, as above.
- **Neither is a difference a person would notice** on tasks this small: 24 ms and 11 ms both feel instant.

"One is enough" would only ever be about speed. It would not answer the second question.

## The second question

Nothing in the first run's answers has changed. A compiled runtime still cannot run `t.forall`, scripted handlers, foreign stand-ins or `t.simulated`; it does not enforce the heap limit on values or the step budget; and nothing in it replaces the interpreter as an independent check on the backend.

## Limits of this run

- **Agreement:** all five paths gave the interpreter's outcomes on 155 of the 161 packages that could run, the 32 G1 tasks among them; 90 were compared before and after an edit, 65 unedited only. The other six are the same heap-limit tests as before, where the comparison stopped at `aot`.
- **Noise:** a quieter machine than last time (load average median 10, range 3 to 18, against a median of 17 and a peak of 197), so part of any gain over the first run may be that. In the `modules` rows, runs fall into two groups about 15 ms apart at 10,000 lines and up to 100 ms apart at 100,000, on every path. That is why `jit` appears to beat the interpreter there. It does not; read those columns as equal.
- **Executables:** the G1 ratio of `aot` rose from 10 to 13 because the first run of a new executable took about 87 ms instead of 63. The cause was not looked into. It does not affect the outcome.
- **G1 tasks** are below the size at which the check cache starts, so #928 does not change their ratio.
- The limits of the first run still hold: synthetic packages, small edits, tests picked by the harness, contract and law tests left out on both sides, and budgets not yet confirmed.

## Recommendation (Claude's own)

Keep both, as before. Speed is no longer a reason against a single implementation when an edit runs few tests, so the choice now rests on the second question, and there the compiled side still has the gaps above. More work on speed would not settle it. If one implementation is still wanted, the next step is to close those gaps and decide what would check the backend in place of the interpreter.
