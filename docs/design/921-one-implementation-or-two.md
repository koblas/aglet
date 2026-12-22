# 921: Experiment 2, one implementation or two

**Answers:** issue #921. **Status:** measured; the finding is in
[`spike/one-or-two/finding.md`](../../spike/one-or-two/finding.md). Nothing here ships: the spike is
its own Cargo workspace, no crate changes, and `agl` behaves the same.

## What already existed

The issue asks for a thin lowering to LLVM IR and a minimal runtime. Since it was planned, the
backend (`agl-llvm`), the runtime (`agl-rt`) and a compiled test mode on a simulated `Io` (design
866) have landed. The spike uses them unchanged through `agl_llvm::emit` with `tests: true`, so
overflow checks, counting, contract checks, traces and the task scheduler are the real ones. What
is new is only the way from IR text to running code.

## Paths

| Path | From IR to running code |
| --- | --- |
| `interp` | None: `agl_interp::run_tests_in`, in a build that does not link LLVM |
| `aot` | Split the module into units, generate each at `-O0` in process, one thread a unit, link with Apple's `ld`, run |
| `aot-incr` | The same, but only functions whose text changed are generated; they are linked before a cached base build whose symbols are weak |
| `jit` | The same objects as `aot`, linked in process by ORC (JITLink), each test in a fork |
| `jit-incr` | The same objects as `aot-incr`, linked by ORC |

No non-LLVM path: `tcc` is not in the environment, and C output would be a second emitter beside
6,300 lines of `emit.rs`, with no landing pads to unwind a trap through. That is not cheap to try.

## Definitions, fixed before the measured run

Written after pilot runs (to debug the harness and choose the unit size and static LLVM) and before
the campaign the finding reports. The pilots had
shown a G1 ratio between two and three, and the interpreter at about 1.25 s on the `modules` shape
at 100,000 lines, so definition 4 was not chosen blind.

1. **Edit to first result**: from the moment the edited file is saved and the tool is started to
   the first test's outcome. Phases: `start` (process start), `check` (read, check, lower),
   codegen (`emit`, `split`, `codegen`), `link` (or JIT), `first` (start the test's process and
   run it).
2. **Edit**: a new integer literal of the same length in a small function of the middle module; in
   a G1 task, a statement added to the solution's first function. A second edit, a line added, is
   run for the incremental paths, since it moves every later source location.
3. **Which tests.** The rule uses the tests of the edited module (`affected`), as the evaluation
   plan's row says "until the affected tests report". A run with every test as a root (`all`) is
   reported beside it.
4. **Packages.** The evaluation plan's four shapes at 1,000, 10,000 and 100,000 lines
   (`gen.py`). A path meets a budget when its warm median does in all four shapes.
5. **"The interpreter's time on the G1 tests"** is edit to first result, the measure the rule's
   first clause names: the ratio of warm medians per task, then the geometric mean over tasks 01
   to 24. Two other readings are reported and do not decide: edit to last result, and test run
   time alone. Tasks 25 to 32 were added after the issue's count of 24 and are listed apart.
6. **Warm**: the tool and package are in the page cache, and the incremental paths have a base
   build. **Cold**: a fresh copy of the tool, so macOS validates and maps it anew. The page cache
   is not dropped, which needs root; so cold is a lower bound.
7. **Best compiled path**: one path, the same for every clause.
8. Ten runs a cell, paths interleaved in random order, wall time, with CPU time and load recorded.

## The second run, after #928

The first run's deciding miss came from checking, and #928 made checking incremental. The second run repeats
everything on `main` at 8d1c1594 with the same rule and the same definitions. These points were written before
it, but not blind: the first run's numbers and #928's own timings were known, and "undecided" was expected.

- **Warm** now includes the kept check results of that path's own last run. The tool keeps them by default, so
  the rule is applied to these figures.
- **Scratch** is new: a warm tool with the check cache off. It is the reading closest to the first run, and shows
  what the module-path fix does alone.
- **Cold** is a fresh copy of the tool and an empty check cache.
- Every run gets an edit no other run had, and every path has its own check cache, so no run finds its edit
  already checked. The first run reused edits, which did not matter without a cache.
- Dropped to save time, since no finding used them: cold runs of the G1 tasks and of every test in a package.
- G1 tasks are under the 64 KiB of source at which the cache starts, so it does not touch their ratio.
