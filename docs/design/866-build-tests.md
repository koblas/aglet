# 866: Tests run compiled, and the G1 tasks under `agl build` (part 1)

**Implements:** DOC-SPEC 12 "Tests" (the `Test` API), DOC-SPEC 15 (compiled mode), for a
harness only. **Pitfalls:** none specific. **Status:** built

## Scope

Part 1 of #866 (the issue's body splits it in two). Delivers:

- An internal compiled test mode: a package's `test_` functions compiled into one executable
  that runs one test per process. `t.equal`, `t.not_equal`, `t.check` and `t.fail` compile, and so
  does a test that returns `Result<(), E>`. The tests are its `test_` functions and its doc
  examples, which lowering makes ordinary `Program::tests` entries (DOC-SPEC 12: an example
  "passes and fails the way a test does").
- A cargo test, `crates/agl/tests/test_build_suite.rs`, that runs every `conformance/test/` case
  and every G1 task's reference solution with its hidden tests compiled, and requires the same
  pass or fail per test as `agl test`.
- Skip lists `conformance/test/build-skip` and `g1/build-skip`.

Left to part 2 (#866): `t.io`, `std.testing` (`file`, `printed`, `stdin`, `log_lines`, `advance`)
and a fresh simulated world per test, which are the band 3 tasks. `t.forall` and `t.simulated` are
refused with `is not compiled yet`. Contract and law tests (`Program::contract_tests` and
`law_tests`) are not compiled and not compared: both sides compare only the non-integration
`Program::tests` (BK-101). A later slice can add them. The solution-level gaps are #890 (`Int.parse`), #891 (string patterns), #892
(`Int.checked_div`) and #893 (`for` over a `Map`).

## Design

**No user surface.** `agl build` is unchanged: it still links only from `pub fn main`, and test
files never reach its output (DOC-SPEC 12, "left out of builds"). There is no `agl test` flag.
The mode is reached only through the library, as `Options::simulate` already is (design 715).

- `agl_llvm::Options` gains `tests: bool`. When it is set, the roots of the reachable walk are
  every non-integration `Program::tests` entry, in order, rather than `main`. The emitted native
  `main` reads `argv[1]` as a test index. It calls that test with the `Test` token, a
  pointer-sized constant that is never counted, as BK-31's `Io` token is. A bad or missing index
  exits 2. The build is simulated with seed 0, `agl test`'s default. Part 1 cannot observe this,
  because `t.io` is refused; it is there for part 2. The limits are
  `driver::options(Limits::DEFAULT)`, the `calls` limit `run_tests` uses, so a `StackOverflow`
  traps at the same depth.
- **Outcome protocol.** The executable writes one stdout line `check` for each failed
  `t.equal`, `t.not_equal` or `t.check`, as it fails. When the test ends it writes one line:
  `end ok` (exit 0), `end fail` (`t.fail`, exit 1), `end returned-err` (exit 1) or `end checks`
  (only checks failed, exit 1). A trap or deadlock exits 101 with no `end` line.
- `Expr::Test` lowering:
  - `Equal` and `NotEqual` use the build's existing `==` for the `Data` type.
  - `Check` tests its `Bool`.
  - Each failure calls `agl_rt_test_failed(site, what)`. That call writes
    `<file>:<line>:<col>: t.equal: the values differ` (or the `not_equal` or `check: <reason>`
    line) to stderr and `check` to stdout, then sets a flag. The test goes on, as in `agl test`.
  - `Fail` writes its line and `end fail`, then exits 1.
  - `Simulated`, `Forall` and the field `io` of a `Test` are refused (BK-4).
- A test returning `Err` writes `end returned-err`. A trap ends the process with status 101.
  One process per test means a trap needs no in-process recovery, and the world never leaks
  between tests (INV-7, INV-10).
- `agl::driver::link_tests(prog, out, opts)`: like `link`, but with no `main` required. It is
  library-only.

**Harness.** `test_build_suite.rs`, one test per root:

1. Load the package (`driver::load`).
2. Run `agl_interp::run_tests` in-process, giving each `TestFn`'s pass or fail.
3. `link_tests` once, then run the binary per index with a timeout. Standard input is closed and
   the environment holds only `PATH`, as `sim_suite` runs it.
4. Compare an outcome per test name. An outcome is the number of failed checks plus how the
   test ended: `ok`, `fail`, `returned-err`, `checks` or `trap`. On the interpreter side it comes
   from `TestResult::failures`: `Check` failures are counted, and the last failure's kind gives
   the end (`Fail`, `ReturnedErr`, and `Trap` or `Deadlock`). Any other interpreter kind (`Steps`,
   `NotBuilt`, `Misuse` and the rest) is a difference. So is any compiled result outside the
   protocol: a timeout, a signal, another status, or a missing `end` line on exit 0 or 1. None of
   these ever counts as a failed test.

`build-skip` (`name #issue reason`, one a line, BK-7's shape) lists roots the build refuses. A
listed root must be refused with `is not compiled yet`, and one that builds fails the test. A
root that builds and differs is a miscompile. It fails the suite, and is fixed in this slice or
stopped on. It never goes on a list. Without clang the test fails (BK-8). CI: it is a cargo test, so it
runs in `rust.yml`, where clang is set up. `g1.yml` is unchanged. `g1/check.py` is unchanged.

**What is compared.** The outcome per test, never the report text. `agl test`'s failure
report (`got:`/`want:` values, traces) is not ported.

## Errors and recovery

No new diagnostics. The refusals use the existing BK-4 path, `agl: <site>: <what> is not
compiled yet`: `` `t.io` ``, `` `t.forall` ``, and `` `t.simulated` ``. A package with no tests
compares two empty sets. The front end is untouched.

## Spec gaps

- **BK-100.** A compiled test mode against DOC-SPEC 12's "[test files] are left out of builds".
  It is internal to the harness, and `agl build`'s output never holds a test. The spec's rule
  governs builds a user makes, and the harness builds a separate executable that no command
  writes. It adds no surface the spec lacks: no flag, no `agl test` mode.
- **BK-101.** The compiled test executable: one test per process, selected by index, using the
  outcome protocol above. Failure text goes to stderr, without values. The comparison against
  `agl test` covers non-integration `Program::tests` only (test functions and doc examples). It
  compares failed-check counts and the end. Contract and law tests are left out on both sides.
- **BK-102.** `conformance/test/build-skip` and `g1/build-skip` follow BK-7 unchanged: a listed
  root must be refused, and must name an issue.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0088-compiled-test-ops` | accepts | `t.equal` on records, enums, lists, maps and options; `t.not_equal`; `t.check`; a test returning `Ok(())`. All pass in both modes (BK-101) |
| `test/1068-compiled-test-failures` | rejects | Two failing `t.equal`s in one test, so the count of 2 shows it runs on. Also a failing `t.not_equal`, a failing `t.check`, a failing check then `t.fail` (count 1 plus end `fail`), a test returning `Err`, a trapping test, and a passing test after them. Outcomes are equal in both modes (BK-101) |
| Existing cases using `t.forall`, `t.simulated`, `t.io` | refused | Listed in `conformance/test/build-skip`, each naming the refusal it pins (BK-4) |
| G1 roots 01, 04, 06–09, 16, 25–31 | accept | Real programs, compiled |
| `g1/build-skip`: 02 03 05 10–15 (#890–#893), 17–24 32 (#866) | refused | BK-102 |
| Existing `conformance/test/*` | either | Every case compiled, refused ones listed (BK-102). A case that builds and differs is a miscompile. Fix it here if the fix is local; if more than about five differ, stop and report |

## Review

- spec-reviewer (design, e2e33b1f): fix-then-ship. 6 MAJOR fixed in the note: comparison domain, doc examples, skip list refusal-only, outcome classes, timeout and signal handling, rejecting cases per op. 3 MINOR: limits and seed addressed; BK-100..102 are reserved for this slice.

- spec-reviewer (review, 14696b41): fix-then-ship. 1 MAJOR (`tree.rs` comment claimed a non-symmetric `cmp` matches) fixed in dd66ebc7 with BK-103 and `agl-run/1310`; the divergence itself is deferred (#897). 3 MINOR: deadlock outcome left to part 2; check-then-trap case added; skip reasons now verified.
- rust-reviewer (review, 14696b41): fix-then-ship. 4 MAJOR fixed in dd66ebc7 (ETXTBSY retry, contract branch cases, load failures counted, stale skip reasons). 3 MINOR: shared helper and `Program::unit_tests` done; `run/` case for `Widen` not added, since `test/0040` pins it.

## Departures

- `ValTy::Test` in `agl-ir` (one arm in `agl-check` `lower/valty.rs`, one in `emit.rs` `print`): the handle needs a type of its own, or `t.io` would compile as `Io`.
- `Module::anchor` holds constant initialisers and helpers: `main`, else the first test, because test packages often have no `main`.
- Two compiled bugs the harness found are fixed here: `tree.rs` passed `cmp(key, stored)` (BK-103), and `Expr::Widen` emitted `sext` for a narrower refinement (now `trunc`, pinned by `test/0040`).
- Load failures: roots that do not check are listed in the harness's `NOT_CHECKING`.
- Follow-ups filed: #890–#893 (G1 refusals), #895 (`t.forall`, `t.simulated`), #896 (other `conformance/test` refusals), #897 (unlawful `cmp`).

## Seen, not filed

- `sim_suite.rs` keeps its own `output_within` and spawns without the ETXTBSY retry.
