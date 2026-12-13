# 715: run `main` under the simulated `Io` in both builds

**Implements:** DOC-SPEC 11 ("Scheduling", the Real/Simulated table), DOC-SPEC 15 ("Conformance
suite": `run/` cases). **Pitfalls:** IMP-16. **Status:** built

## Scope

Delivers the seeded `run/` suite of DOC-SPEC 15: a case's `main` receives a simulated `Io` seeded
with the case's seed, in the interpreter and in the compiled build, and stdout, stderr, status and
the trace must match the case's files in both.

- Interpreter: `main` under `World::new(seed)` instead of `World::real()`.
- Compiled: the simulated world over what `agl build` already compiles: `Console`, `Clock`, `Env`
  (`get`, `platform`), `Log`, sleeping, timers, tasks, channels, `select`, `Locked`, the scheduler.
- The trace, both builds; `conformance/run/` and its harness `crates/agl/tests/sim_suite.rs`.

Left out, one `deferred` issue: compiling `Fs`, `Net`, `Proc`, `Rand`, `Console.read_line`, `http`
and `rand.Secure` under the simulated `Io`. The backend does not compile these std APIs at all
today; that is a slice of its own. `agl build` keeps refusing them (BK-4), so a `run/` case that
reaches one is listed in `conformance/run/build-skip`. DOC-SPEC 15's `run/001-quotes` waits for it
if it needs `Net`.

`agl-run/1006` and `1009`–`1014` stay on `agl-run/build-skip`. They are real-`Io` cases (AR-7):
their expected output is `agl run`'s refusal of the real capability (AR-6, AR-8), which the
simulated `Io` does not change. Each line gets the deferred issue's number. The real `Io` of
#717–#735 is untouched: the simulated world is opt-in, and `build_suite` over `agl-run/` passing
unchanged is the proof.

## Design

**No command surface.** DOC-SPEC 14 says `agl run` runs `main` with the real `Io`, and AR-6
forbids a simulated stand-in there (INV-11). So no flag: the harness calls library entry points.

- `agl` gains `pub mod driver` (lib.rs): `load(root) -> Program` (package loading and lowering,
  moved from main.rs `lower_root` and its helpers; main.rs calls it), `link(prog, out, opts)`
  (moved from `build_cmd`). No CLI behaviour changes.
- `agl_interp::run_main_simulated(prog, args, limits, seed) -> SimEnd { status, stdout, stderr,
  trace }`, beside `run_main`. Same ending rules as `run_main` (AR-1, AR-2, AR-17, BK-37 text).
- `agl_llvm::Options { simulate: Option<Simulate { seed: u64, trace: String }> }`: the module
  emits `@agl_simulated = i8 1`, `@agl_seed = i64 n` and `@agl_trace_path` (a C string) beside
  `agl_stack_bytes`; real builds emit `0`, `0`, null. The binary reads nothing from its environment.

**The interpreter's world under a simulated `main`.** `World::new(seed)` plus `World::main = true`
(set by both `run_main`s). Every `world.real` branch, and what it keys on:

| Site | Keys on | Under simulated `main` |
| --- | --- | --- |
| sys.rs:34 `print`, :223 `log` | `real` | captured in `printed`/`log`; `SimEnd.stdout` = `printed`, `stderr` = `log` lines then the report |
| sys.rs:51 `Env.get`, :357 `platform` | `real` | the simulated map (empty) and Linux/X64 |
| eval.rs:2065 `not_built_real` | `real` | not reached: `Fs`, `Net`, `Proc`, `Rand`, stdin run simulated |
| sched.rs:893 deadlock subject | `main` (new) | `` `main` ``, as `agl-run/1008` and BK-37 |
| eval.rs:629 foreign call | `main` (new) | stops: "not built yet in the bootstrap interpreter: foreign fn `<f>` outside a test (decision AR-15)", exit 2; no stand-in, `testing` is test-only |

**The compiled simulated world** (`agl-rt`, branching on `agl_simulated`):
- `cap::agl_rt_clock_now`: the virtual `NOW`, starting at `EPOCH` (946,684,800 s in ns).
- `cap::sleep_until(t)`: `NOW = max(NOW, t)`, no `nanosleep`. `decide` reaches it only with no task
  ready (`Next::Wait`, `Next::Stuck` with a timer), so the clock moves only then (DOC-SPEC 11).
- `agl_rt_env_get`: absent. `agl_rt_platform`: Linux, X64.
- scheduler stream `SplitMix64::new(agl_seed)`; real stays 0 (AR-11).
- `agl_rt_preempt_flag` never set: the loop yield does nothing (DOC-SPEC 11).
- deadlock: BK-37; a pending timer is a clock jump, never a deadlock.
- `Rand`, `Fs`, `Net`, `Proc`, stdin: still refused by the backend (BK-4).

**The trace.** One record per draw of the scheduler's stream, in order:
- `{"kind":"task","at":<ns since EPOCH>,"ready":[<task ids, id order>],"ran":<id>}` (decide; `main` is 0)
- `{"kind":"select","at":<ns>,"arms":<ready arm count>,"took":<arm index in source order>}`

No draw (fewer than two candidates, TK-2) means no record. File form, the same text from both
builds: `[]` when empty, else `[`, newline, records joined by `,` + newline, newline, `]`, newline.
The interpreter appends at `sched.rs` 266 and 401 into `Sched.trace` only when `World::main` and
simulated. `agl-rt` appends at `sched.rs` 182 and 735 into a buffer when `agl_simulated`, and writes
the file in `die` and at normal exit, so `exit`, a trap (101), a deadlock (101) and AR-10's 2 all
write it. Task ids: the interpreter's and agl-rt's ids are both spawn order from 1 (BK-32); the
`ready` list makes a drift in either build's ready order show as a trace mismatch.

**The harness.** `crates/agl/tests/sim_suite.rs`, over `conformance/run/NNNN-name/` (`agl.toml`,
`src/`, `seed`, `stdout`, `stderr`, `status`, `trace.json`; optional `args`):
1. `driver::load`, then `run_main_simulated`: compare the four files; `UPDATE_EXPECT=1` blesses.
2. `driver::link` with `simulate`, run the binary (`env_clear`, stdin null), compare the same files
   (never blesses). `run/build-skip` as `agl-run/build-skip`: the link refuses with `is not
   compiled yet`.
clang missing fails the test (BK-8).

## Errors and recovery

No new diagnostic, no CLI change.

## Spec gaps

- **SIM-1 The trace** (DOC-SPEC 15 names `trace.json`, defines nothing; IMP-16 asks for the draw
  order). The records above. `ruling` issue #738: the format, and that the toolchain has no way for a
  user to run `main` simulated.
- **SIM-2 How each build is told "simulated, seed n"**: library entry points only, no flag. Keeps
  DOC-SPEC 14's `agl run` row and AR-6. Conflict for the ruling: DOC-SPEC 15 gives run cases a
  simulated `main` that no command offers.
- **SIM-3 Sinks of the simulated `main`**: `Console` is stdout, `Log` stderr, DOC-SPEC 13
  ("Log output is one JSON object per line on standard error"); sources simulated.
- **SIM-4 Case layout**: DOC-SPEC 15's files plus `stderr`, four-digit numbers (C-4).
- **SIM-5 Amends**: AR-11 (seed 0) holds for `agl run`; `run/` cases use their own seed. BK-9:
  `run/` cases now join the compiled comparison. AR-4 applies to the simulated `main` too (SIM-3).
- **SIM-6 Foreign call under simulated `main`**: stops, as above.
- **`run/001-quotes`**: the brief's example is a module fragment (`Money`, `Sku`, `Deps` "defined
  elsewhere"), with tests and no `main`, and uses `within` (#734). Not built here; in the ruling.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0001-sim-clock-sleep` | accepts | `Clock.now` starts at EPOCH; `sleep(2s)` moves it exactly 2,000 ms |
| `run/0002-seeded-tasks` | accepts | three tasks interleave per seed 7; `task` records |
| `run/0003-seeded-tasks-other-seed` | accepts | same program, seed 1: different lines and trace |
| `run/0004-sim-env-platform` | accepts | `Env.get("PATH")` is `None`; platform Linux/X64 |
| `run/0005-select-timeout` | accepts | `after` arms fire in virtual time; `select` records |
| `run/0006-sim-log` | accepts | `Log` JSON lines on stderr |
| `run/0007-clock-waits-for-ready-tasks` | accepts | a sleeper beside a task looping over switch points: `now` does not move until no task is ready |
| `run/0008-timer-pending-jumps` | accepts | `main` waits on a channel fed after a sleep: the clock jumps, no deadlock |
| `run/0009-loop-no-yield` | accepts | `agl-run/0058`'s busy loop at seed 3: no preemption yield, the output is the simulated one |
| `run/0010-timers-same-instant` | accepts | two timers due together: the clock jumps once, the scheduler draws among them (TK-16; IMP-17's order is not observable) |
| `run/0011-cancel-wakes-sleeper` | accepts | a sleeper cancelled at group end wakes at the cancel instant |
| `run/1001-sim-deadlock` | rejects | no timer pending: BK-37 report naming `main`, 101, trace up to it |
| `run/1002-sim-main-err` | rejects | AR-2 report, exit 1 |
| `run/1003-sim-trap` | rejects | AR-17 report, 101, trace written |
| `run/1004-sim-fs-not-built` | rejects (build) | interpreter runs the in-memory `Fs`; link refuses (`run/build-skip`) |
| `run/1005-sim-foreign-not-built` | rejects | SIM-6 text, exit 2; link refuses (`run/build-skip`) |
| `agl-run/` suites | accepts | the real `Io` unchanged |

Deferred, one issue each: #736 compiling `Fs`/`Net`/`Proc`/`Rand`/stdin/`http`/`Secure` under the
simulated `Io` (also names `agl-run/1006`, `1009`–`1014`, which stay skipped as real-`Io` cases);
#737 running `conformance/examples` 025 and 026 (EX-5, `simulated-time`) in both builds, which needs
single-file loading in the harness.

## Seen, not filed

- `test/1032-trace-heap-errors`: its OutOfMemory trap column depends on the interpreter's own struct sizes (moved 8:11 to 8:16 when `World` grew).
- `sim_suite.rs` runs the interpreter in process with no deadline; a looping case hangs instead of timing out.
- `output_within` and `DEADLINE` are copied between `build_suite.rs` and `sim_suite.rs`.
- A native stack fault while the trace buffer is being regrown could read the freed block; narrow window, the process is already dying.
- Simulated binaries still read `AGL_RT_STATS` (stats file only).

## Review

- spec-reviewer (design, dd6c5ce2): fix-then-ship — 7 MAJOR fixed in c044cd53
- spec-reviewer (design round 2, c044cd53): ship
- spec-reviewer (review, 1afbea45): fix-then-ship — 4 MAJOR fixed in b523235a and records; 1 MINOR fixed in records
- rust-reviewer (review, 1afbea45): fix-then-ship — 1 MAJOR, 2 MINOR fixed in b523235a; 1 MINOR (on_fault) fixed
