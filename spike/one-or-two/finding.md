# Experiment 2: the finding

> The first run. After #928 the outcome changed to "undecided": see [the second run](finding-2.md).

**The rule gives "two are needed".** Every compiled path misses the 1 s budget at 100,000 lines in one of the four package shapes. The interpreter misses it there too, for the same reason: checking that package takes over a second before any test runs. In the other three shapes the best compiled path meets both budgets and costs 2.3 times the interpreter on the G1 tasks, which alone would be "undecided".

## What was measured

Edit to first result: from starting the tool on a saved one-function edit to the first test's outcome. Ten runs a cell, paths interleaved at random, 6,280 runs in all, on an Apple M1 Max with 10 cores and 32 GB, macOS 27.2.1, LLVM 21.1.8. No reference machine is set. The definitions were written down after pilot runs and before this run, so they were not blind. The pilots had already shown the interpreter taking about 1.25 s on the `modules` shape at 100,000 lines, and a G1 ratio between two and three. Requiring all four shapes to meet a budget was chosen after seeing the first of those, and it decides the outcome.

The backend, the runtime and a compiled test mode on a simulated `Io` already existed (#866), so the spike uses them unchanged and adds only the way from IR to running code:

- `aot`: LLVM at `-O0` in process, up to eight threads, then Apple's `ld`.
- `aot-incr`: the same, but only the changed functions are generated, and linked over a cached base build.
- `jit`: the same objects as `aot`, linked in process by LLVM's ORC, each test in a fork.
- `jit-incr`: the same objects as `aot-incr`, linked by ORC.

A path through C and `tcc` was not tried. It needs a second emitter beside 6,300 lines of `emit.rs`, and C has no landing pads to unwind a trap through, so it is not cheap.

## Timings

Median / worst of ten in ms, warm, running the edited module's tests. The packages are the evaluation plan's four shapes.

| Lines | Shape | interp | aot | aot-incr | jit | jit-incr |
| --- | --- | --- | --- | --- | --- | --- |
| 1,000 | plain | 15 / 17 | 120 / 134 | 99 / 132 | 26 / 28 | 24 / 25 |
| 1,000 | templated | 19 / 22 | 128 / 216 | 118 / 141 | 33 / 37 | 29 / 31 |
| 1,000 | modules | 19 / 23 | 129 / 234 | 138 / 175 | 32 / 36 | 30 / 41 |
| 1,000 | wide | 19 / 24 | 146 / 175 | 129 / 137 | 38 / 43 | 35 / 36 |
| 10,000 | plain | 70 / 75 | 177 / 202 | 163 / 189 | 86 / 89 | 81 / 85 |
| 10,000 | templated | 106 / 147 | 216 / 285 | 226 / 247 | 112 / 151 | 117 / 155 |
| 10,000 | modules | 126 / 328 | 280 / 481 | 274 / 362 | 194 / 270 | 135 / 217 |
| 10,000 | wide | 79 / 82 | 191 / 200 | 181 / 193 | 98 / 100 | 95 / 104 |
| 100,000 | plain | 596 / 623 | 703 / 773 | 699 / 724 | 609 / 647 | 605 / 674 |
| 100,000 | templated | 801 / 854 | 909 / 1007 | 902 / 939 | 817 / 873 | 808 / 909 |
| 100,000 | modules | 1157 / 1232 | 1231 / 1375 | 1240 / 1352 | 1171 / 1330 | 1167 / 1208 |
| 100,000 | wide | 729 / 765 | 838 / 913 | 851 / 902 | 757 / 809 | 743 / 897 |

Where the time goes at 100,000 lines, slowest shape (`modules`), in ms:

| Path | Process start | Check | Code generation | Link or JIT | Start and run the first test |
| --- | --- | --- | --- | --- | --- |
| interp | 7 | 1151 | 0 | 0 | 0.1 |
| aot | 11 | 1111 | 4 | 28 | 78 |
| aot-incr | 11 | 1149 | 2 | 28 | 55 |
| jit | 11 | 1149 | 4 | 2 | 6 |
| jit-incr | 10 | 1145 | 2 | 2 | 6 |

With every test in the package compiled, not only the edited module's, the compiled paths fall behind at 100,000 lines:

| Shape | interp | aot | aot-incr | jit | jit-incr |
| --- | --- | --- | --- | --- | --- |
| plain | 593 | 883 | 764 | 819 | 715 |
| templated | 792 | 1279 | 1032 | 1267 | 993 |
| modules | 1155 | 2381 | 1512 | 2512 | 1590 |
| wide | 717 | 2220 | 1770 | 2238 | 1768 |

The emitter still writes the whole module after a one-function edit, which is most of what is left in `jit-incr`: 818 of 858 ms of code generation in `wide`.

G1 tasks 01 to 24, times the interpreter's (geometric mean of warm medians):

| Reading | aot | aot-incr | jit | jit-incr |
| --- | --- | --- | --- | --- |
| **Edit to first result (used by the rule)** | 10.3 | 9.7 | 2.7 | **2.3** |
| Edit to last result | 10.4 | 9.8 | 3.2 | 2.8 |
| Test run time alone | 166 | 160 | 28 | 25 |

In absolute terms that is about 11 ms interpreted and 26 ms with `jit-incr`. The run-time ratios are the cost of a process or fork for each test, about 1.3 ms in the JIT and 2.2 ms for an executable. The test bodies themselves run for a fraction of a millisecond, too short to compare reliably. Tasks 25 to 32, added after the issue counted 24, give 2.1 for `jit-incr`.

One long test, run time only, in ms:

| Loop steps | interp | aot | jit |
| --- | --- | --- | --- |
| 10,000 | 1.2 | 57 | 1.6 |
| 100,000 | 12 | 57 | 1.9 |
| 1,000,000 | 120 | 65 | 6.6 |
| 10,000,000 | 1209 | 116 | 53 |

JIT code runs faster from somewhere between 10,000 and 100,000 steps, and an executable from between 100,000 and 1,000,000. About 60 ms of every fresh executable's first run is not test time; a second run of the same file does not pay it, so it is probably macOS checking a new binary.

Peak memory with every test compiled at 100,000 lines: 160 to 186 MB interpreted, 218 to 373 MB for `jit-incr`, 277 to 661 MB for `jit`.

**Cold** means a freshly copied tool, which macOS validates on first run. It adds 120 to 155 ms to the interpreter and 365 to 460 ms to the compiled paths, mostly because the spike is a 49 MB binary with LLVM in it. The page cache was not dropped, since that needs root, so real cold starts are slower. The rule uses the warm figures.

**Size and effort:** 890 lines for the spike and 530 for generating, checking and measuring, in about an hour of agent time. That is not a guide to the cost of a real debug path, because the backend already existed.

## The rule applied

| Path | 10,000 lines, slowest shape (200 ms) | 100,000 lines, slowest shape (1 s) | G1 ratio | Outcome |
| --- | --- | --- | --- | --- |
| aot | 280, misses | 1231, misses | 10.3 | two are needed |
| aot-incr | 274, misses | 1240, misses | 9.7 | two are needed |
| jit | 194, meets | 1171, misses | 2.7 | two are needed |
| jit-incr | 135, meets | 1167, misses | 2.3 | two are needed |

Three readings of the rule were chosen before the run: a budget must be met in all four shapes; the tests are those of the edited module; and "the interpreter's time on the G1 tests" is edit to first result. With test run time alone as the G1 reading, the outcome is still "two are needed" (25 times). Without the `modules` shape it would be "undecided" for the edited module's tests. With every test compiled it would still be "two are needed", because `jit-incr` takes 1.8 s on `wide`.

**Where Claude, the author, disagrees with what the rule measures.** The deciding miss says nothing about compiling. `modules` has 4,007 modules of one function, and `agl` checks the whole package again after each edit, so the interpreter misses the budget as well. The best compiled path adds only 7 to 14 ms to the interpreter at 100,000 lines. So when an edit runs a small set of tests, the JIT is close to the interpreter and the choice should rest on the second question. That does not hold when every test is compiled: there `wide` takes 717 ms interpreted and 1768 ms with `jit-incr`, and that gap is compilation.

## The second question

Lines are of today's code. "Exists" means in the compiled runtime now.

| What the interpreter provides | Could a compiled runtime? | Rough size |
| --- | --- | --- |
| Simulated `Io`: virtual time, files, network | Exists, and matches the interpreter on the G1 tasks and conformance tests | Done: about 3,300 lines. Scripted hosts and programs (#899) and foreign stand-ins (#900) need the runtime to call back into AGL code: hundreds of lines each |
| Seeded scheduler and `--explore` | The scheduler exists and draws the same trace. The seed is fixed when the test is compiled, so `--explore` needs it passed at run time | Tens of lines |
| Replay from a seed | Same change. `t.simulated`, a second world inside one test, is refused (#895); it needs world state that is not global to the process | Hundreds of lines |
| Exact counts for `@budget` and `agl test --copies` | Partly. The runtime counts allocations and copies, but not bytes, cause or place. The interpreter does not provide `--copies` yet either | Hundreds of lines |
| Test cache | Yes. The key is the checked form, so it does not depend on how tests run. Neither side has it | The same work either way |
| Evaluating constants at compile time | No, this stays an evaluator. Pure code needs about a third of today's interpreter | About 8,000 of 23,700 lines as written |
| Always-copy reference mode (DOC-SPEC 15) | Not as a substitute. A compiled always-copy mode shares the emitter and the runtime, so it cannot catch their bugs. The interpreter's mode is not built yet | Hundreds of lines, but it loses the independent check |

Also missing from compiled tests: `t.forall` with its generators and shrinking (#895; 2,100 lines in the interpreter), the step budget (#901), the heap limit for values, and failure reports that show `got` and `want`.

Nothing in that list replaces the interpreter as an independent reference for the backend. On the cost of keeping two: 19 of the 21 commits that touched the interpreter since the backend landed on 11 December also touched the backend or its runtime. Many of those were building the backend, so that overstates the steady cost.

If the interpreter were removed, we would have to build callbacks for scripted handlers, `t.forall`, separate worlds, run-time seeds, limits, copy reports and value-printing failure reports, and keep a pure evaluator of some 8,000 lines, which I judge to be less work over time than keeping two implementations in step.

## What was skipped, and which way it biases the result

- **In the compiled code:** overflow checks, reference counting, contract checks, return traces and the real task scheduler. Nothing the 32 G1 tasks use was skipped.
- **Makes compiled look faster:** no heap limit on values and no step budget (cost not measured); a failed check reports its place but not its values; contract and law tests are left out on both sides. The harness picked the edited module's tests; a real tool would have to work out which tests an edit affects, and would also run tests in importing modules that reach the edited function. The incremental edit is close to the best case: it changes one function. Adding a line instead regenerated at most one more symbol, but an edit that adds a new string or type can renumber others, and that was not measured.
- **Makes compiled look slower:** one process or fork a test, and the emitter rewriting the whole module.
- **Agreement:** every path gave the interpreter's outcomes on 154 of the 160 packages that could run, the 32 G1 tasks among them. 89 were compared before and after an edit, and 65 unedited only. The other six differ in tests of the heap limit; there the comparison stopped at `aot`, so the other three paths were not compared.
- **Noise:** this was a working machine, with a load average between 5 and 197 (median 17). The 10,000-line `modules` row ran at a load near 60 and is the least reliable; the `jit` figure there, 194 ms, is too close to 200 to lean on. In the 100,000-line `modules` row, CPU time alone was over 1 s in every warm run, though load can raise CPU time too.

## Recommendation (Claude's own)

Keep both for now. The compiled path cannot yet run every test, and the interpreter is the only independent check on a backend whose memory safety rests on its own runtime. Drop the ordinary executable from the edit loop and treat the JIT as the candidate if this is asked again. Before asking again, make `agl check` incremental, since it takes nearly all of the edit loop on either path, and re-run this with the 200 ms and 1 s budgets confirmed.
