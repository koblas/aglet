# 736: compile `Proc` under the simulated `Io`

**Implements:** DOC-SPEC 8 "Simulation", 13 `std.proc`, 15 (BK-35). **Pitfalls:** none new. **Status:** built

## Scope
`agl build` compiles `Proc.run` when the build is simulated (`Options::simulate` is `Some`), so a
seeded `run/` case that runs a program matches `agl run`. Part 3a of #736; net and http (part 3b)
come in a later PR, fs, stdin and rand in parallel sessions. Under the real `Io` `Proc.run` stays
refused at build time (BK-4, AR-6: `agl-run/1010-proc-not-built` stays on build-skip).

## Design
- In `agl run --simulate` the interpreter's `Proc.run` (natives/sys.rs:74) is an I/O point, then
  looks the program up in `world.programs`, which only `testing.program` fills. `testing` is
  test-only (`test-simulation-forbidden`, SIM-6), so a seeded `main` never has a scripted program:
  every call is `Err(proc.NotFound(program))`. The compiled build emits exactly that; it has no
  table of programs and no way to run a handler.
- New module `crates/agl-llvm/src/emit/proc.rs`, `proc_member(owner, name, vals, loc)`, reached
  from the std dispatch in `emit.rs` by a `("Proc", _)` arm. For `run`:
  1. `self.opts.simulate.is_none()` → `no("`Proc.run` under the real `Io`")`, the BK-4 refusal,
     decided at emit time (not on the `@agl_simulated` runtime flag), so a real-`Io` program
     never links.
  2. `@agl_rt_io_point(io)`, as `Console.print` does; a cancelled scope gives `Err(Cancelled)`
     and makes the same scheduler draw the interpreter makes (SIM-1, trace.json).
  3. Otherwise `Err(proc.NotFound(program))`, built from the program's `proc.Error` type info
     the way `stream_err` builds a `stream.Error`, coerced to `proc.Error | Cancelled` in the
     call's `Result<Output, …>`.
  4. `Proc.run` joins the switch points in `emit/task.rs` `switches`: TK-3 lists `Proc` as an
     I/O point. `args` and `stdin` are read only; the caller holds and releases both, as for
     any std call; the error value does not depend on the program naming
     `proc.Error` (it may never import `std.proc`): the type comes from the std table.
- No runtime function. `agl-rt` only gains the return-trace label `run` (`SITE_LABELS`, `SITE_KINDS` 23), and the emitter `Site::Run`; `args: []` gets an expected type `List<String>`, as `Log`'s fields do.
- Return trace: the `Err` starts at the call (`src/main.agl:L:C  run`), as the interpreter
  reports; the builder matches whatever the existing std-error origin (stream) does.

## Errors and recovery
No new diagnostic. The build refusal is BK-4's existing line, now with the "under the real `Io`"
wording for `Proc.run`.

## Spec gaps
- None open: SM-8 (an unscripted program is `Err(NotFound)`) with SIM-6 (`testing` is
  test-only) settles it. A BK row records the compiled form (I/O point, then `NotFound`, real
  `Io` refused at emit time) and amends SIM-5's "waits for #736" for `Proc`; its pins are the
  four cases below. The agl-run build-skip reason for 1010 changes to point at run/0027.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0027-sim-proc-not-found` | accepts: matches `NotFound`, prints, `is_err` | NotFound in both builds |
| `run/1006-sim-proc-error` | rejects: `?` hands `NotFound("make")` to `main`, exit 1 with return trace | error value and trace match |
| `run/0028-seeded-proc-tasks` | accepts: three tasks, `Proc.run` as switch point (trace draws), no `import std.proc`, `args` reused after the call, a cancelled task gets `Err(Cancelled)` | SIM-1, TK-3, borrow |
| `agl-run/1010-proc-not-built` | rejects: real `Io` still refused by `agl build`; gets a `build-stderr` pinning the refusal line | AR-6, BK-4 |

## Seen, not filed

## Review
- spec-reviewer (design, 45213e7c): fix-then-ship — 3 MAJOR (case coverage) fixed in 45213e7c (run/0028, 1010 build-stderr)
- spec-reviewer (review, 346f7952): fix-then-ship — 1 MAJOR (decision row) fixed as BK-59; 1 MINOR (stale note) fixed
- rust-reviewer (review, 346f7952): ship — 3 MINOR: stale note fixed; cancelled-path trace site unobservable, no case; hint helper when a third arm comes
