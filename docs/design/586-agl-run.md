# 586: `agl run [-- args]`

**Implements:** DOC-SPEC 14 (`agl run`, exit status), 12 (remaining clauses checked at run time),
9 (trap at `main`), 8 (capabilities), 3 (entry point). **Pitfalls:** INV-11 (no silent
stand-in), IMP-18 (`within` and a passed deadline). **Status:** built

## Scope
`agl run [-- args]` in a package directory: check and lower the package exactly as `agl test`
does (dependencies included, decision LK-52), then call the root module's `pub fn main(io, args)`
in the interpreter with a real `Io`. G1 needs stdout, stderr, arguments and exit status; this
slice also gives the real clock, environment, platform and `Log`. `Console.read_line`, `Fs`,
`Net`, `Proc` and `Rand` stay unbuilt under the real `Io` (AR-6, AR-8). The spec's §15 `run/`
cases (seed, `trace.json`, simulated `Io`, EX-5) are not this slice and keep `conformance/run/`.

## Design
- **CLI** (`crates/agl/src/main.rs`): `Command::Run { args }` (already parsed, `last = true`)
  gets `run_cmd(root, &args, json)`. Same prologue as `test_cmd`: no `agl.toml` → usage, 2;
  `read_package`, `load_with_dependencies`, `lower_build`. No program (any diagnostic) →
  `print_report(&report, json)` (stdout, §14 JSON with `--json`), exit 1, nothing runs. Then
  `agl_interp::run_main(&program, &args, limits)` returns the exit status and the CLI exits with it.
- **Entry** (`agl-ir`): `Program.main: Option<FuncId>`, set by lowering to the root module's
  `pub fn main` (E0195 already rejects any other shape, so a clean build's root `main` has the §3
  shape). None → stderr ``agl: no `pub fn main` in the root module``, exit 2 (AR-1).
- **Real world** (`agl-interp/src/world.rs`): `World` gets `real: bool`; `World::real()` sets
  `now`/`start` from `SystemTime` and seeds the scheduler with 0 (AR-11). Natives branch on it:
  - `Console.print`: the line plus `\n` to the process's stdout, flushed. A failed write (closed
    pipe) stops the run: stderr `agl: standard output closed`, exit 2 (AR-10).
  - Clock: under `real`, `World::sync()` sets `now = max(now, wall)`. It runs at every
    `io_point` (so a busy body that calls `checkpoint` sees its deadline, and deadline checks in
    `World::blocked` compare against wall time), in `Clock.now`/`elapsed`, and when a `within`
    body returns, before its `Finished`/`TimedOut` choice (IMP-18). `World::advance(span)` under
    `real` sleeps the host thread until the wall clock reaches the target, then syncs, so
    `sleep`, timers and deadlines take real time. Pure code with no I/O point is not interrupted
    (§11), as under simulation.
  - `Env.get`: `std::env::var_os`; unset → `None`; set but not UTF-8 → stop, stderr names the
    variable, exit 2 (AR-9: never `None` for a set variable). `Env.platform`: host `os`/`arch`
    from `cfg!`; a host outside `Os`/`Arch` stops as not built.
  - `Log.*`: the JSON line the simulated log records, to stderr (AR-4).
  - `Console.read_line`, `Fs.*`, `Net.*`, `Proc.run`, `Rand.bytes`: `Stop::Unsupported("not built
    yet in the bootstrap interpreter: <Cap>.<method> under the real Io (decision AR-6)")` (AR-8 for `read_line`, AR-15 for foreign
    functions, AR-16 for an unknown platform); the
    capability values themselves (`io.fs`) still exist.
- **Run** (`agl-interp`): `pub fn run_main(prog, args, limits) -> u8` beside `run_tests_in`,
  through `Interp::run_main` mirroring `run_test` (fresh frames, `World::real()`, the
  `sched::run_as_test` driver) calling `main` with the root `Io` value and `args` as
  `List<String>`. Limits: the package's calls/stack/heap, the test step budget off (AR-3).
  Contracts: the build is the same as `agl test`'s, so every clause it keeps is checked (§12).
- **Outcome → exit** (AR-2, AR-5): `Ok(())` → 0. `Err(e)` → stderr `error: <e shown>`, then
  `  return trace:` and its lines (§9), exit 1. Trap → stderr the trap lines
  `agl test` prints (`trap <Kind>: <what>`, location, trace), exit 101. Deadlock → stderr
  `deadlock: no task can run` and its report, exit 101. Not built / internal → stderr its text,
  exit 2. Stdout holds only what the program printed. Runtime reports are plain text even with
  `--json` (AR-12).
- **Suite** (AR-7): `conformance/agl-run/NNNN-name/` holds a package, optional `args` (one a
  line, after `--`), optional `env` (`K=V` a line), and `stdout`, `stderr`, `status`, all
  compared exactly. Harness `crates/agl/tests/run_suite.rs` runs `agl run` in the case with a
  cleared environment plus `env` (and `PATH`), stdin closed. All expected files are blessed.

## Errors and recovery
No new diagnostic. A package that fails to check prints its diagnostics and exits 1 before any
code runs. Every run-time stop maps to one stderr block and one exit status; nothing panics.

## Spec gaps
| Id | Question | Reading | Why |
| --- | --- | --- | --- |
| AR-1 | `agl run` with no root `main` | Usage error, exit 2 | A library with no `main` checks clean (§3 constrains only a `main` that exists); the command is wrong, not the code |
| AR-2 | What `main` returning `Err` prints | §9 is not silent: `error: <Show>`, then `  return trace:` and the trace, on stderr; exit 1 (§14) | Fixed in review: the draft's `main returned Err(…)` contradicted §9 |
| AR-3 | Step budget under `agl run` | Off; `[bootstrap.limits] steps` (TL-9, TL-13) bounds tests only; call depth, stack, heap stay | A program runs as long as it runs; the budget stops a hung test |
| AR-4 | Where real `Log` goes | stderr, one JSON object a line, the format §13 gives for simulated log output; `Console` is stdout only | §8: `Console` is standard input and output; no stderr capability exists |
| AR-5 | Deadlock under `agl run` | Report on stderr, exit 101 | Ends the program abnormally; 2 is for usage/internal. A compiled build would hang instead: the interpreter and the compiled build differ here until §15 says otherwise |
| AR-6 | Real `Fs`, `Net`, `Proc`, `Rand` | Not built: stop, report, exit 2 | INV-11: no simulated files or seeded randomness behind a real `Io`. Out of G1 scope |
| AR-7 | Suite for real-`Io` runs | `conformance/agl-run/`, apart from §15's `run/` | §15 and EX-5 give `run/` to seeded, simulated cases |
| AR-8 | Real `Console.read_line` | Not built, as AR-6 | A blocking host read would ignore deadlines and starve other tasks in the one-thread interpreter; out of G1 scope |
| AR-9 | A non-UTF-8 env value or argument | Env value: stop, report, exit 2. Argument: usage error from the argument parser, exit 2 | `String` is UTF-8; `None` for a set variable would be a silent stand-in |
| AR-10 | `print` to a closed stdout | Stop, `agl: standard output closed`, exit 2 | Returning `Ok` would loop forever on `| head`; not a trap, not the program's error |
| AR-11 | Scheduler seed under `agl run` | 0 | Deterministic interleaving; no seed flag for `run` in §14 |
| AR-12 | `agl --json run` | Check failures print §14 JSON diagnostics; run-time reports stay plain text | The program owns stdout; §14's JSON shape is for diagnostics |
| AR-13 | LK-52 says `agl run` is not built | Superseded by this slice for `run`; `run` lowers as `test` does | Row kept (file merges by union) |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0001-main-ok` | accepts, 0 | stdout lines, `Ok(())` → 0, empty stderr |
| `agl-run/0002-args-after-dashdash` | accepts, 0 | `args` in order; a space, a flag-like word, an empty word |
| `agl-run/0003-env-log-clock` | accepts, 0 | `Env.get` set/unset, `Log.info` JSON on stderr (AR-4), `sleep` then elapsed ≥ span |
| `agl-run/0004-no-step-budget` | accepts, 0 | AR-3 with `steps = 16000`; an `ensures` that holds |
| `agl-run/1001-main-returns-err` | rejects, 1 | AR-2 text; stdout before the `Err` kept |
| `agl-run/1002-main-traps` | rejects, 101 | §9 trap report on stderr; stdout before it kept |
| `agl-run/1003-requires-violated` | rejects, 101 | §12 `requires` → `Contract` trap |
| `agl-run/1004-fails-check` | rejects, 1 | diagnostic on stdout, "ran" never printed |
| `agl-run/1005-no-main` | rejects, 2 | AR-1 |
| `agl-run/1006..1012` | rejects, 2/101 | 1006 Fs, 1009 Net, 1010 Proc, 1011 Rand, 1012 stdin not built (AR-6, AR-8); 1007 `ensures` violated → 101; 1008 deadlock → 101 (AR-5) |
| `cli.rs` tests | — | AR-9 (non-UTF-8 env), AR-10 (closed stdout), AR-12 (`--json` on 1004), a busy `within` body with `checkpoint` → `TimedOut` (IMP-18 on the wall clock), `Env.platform` is the host's |

## Seen, not filed
- `agl-interp` now touches the process (stdout, stderr, env, clock, sleep), confined to `host.rs`; the `rust-compiler` skill's "no crate below `agl` touches the process" wants a line allowing that one module (workflow text, not this slice).

## Review
- spec-reviewer (design, note draft): fix-then-ship — 6 MAJOR, 3 MINOR, all taken into this revision
- spec-reviewer (review, d9ea54f0): fix-then-ship — 5 MAJOR, 3 MINOR; all fixed in the fix pass
- rust-reviewer (review, d9ea54f0): fix-then-ship — 4 MAJOR, 2 MINOR; all fixed in the fix pass (decisions rows committed with the slice)
