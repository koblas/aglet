# 866: Compiled tests on a simulated `Io` (part 2)

**Implements:** DOC-SPEC 12 "Tests" (`t.io`, l.845) and the `std.testing` functions (l.2056-2068),
for the internal compiled test mode of design 866 part 1. **Pitfalls:** none specific.
**Status:** built

## Scope

Part 2 of #866. In the harness-only compiled test mode (BK-100, BK-101) these compile, on a fresh
simulated world per test, with the behaviour `agl test` gives them:

- `t.io`;
- `testing.file`, `testing.stdin`, `testing.stdin_failure`, `testing.advance`,
  `testing.printed`, `testing.log_lines`, `testing.env`, `testing.platform`.

`g1/build-skip` loses tasks 17 to 24 and 32, unless one is refused for a cause outside this list,
which then gets its own issue. Every `conformance/test` root that builds after this slice leaves
`conformance/test/build-skip`.

Left out, each refused with `is not compiled yet` (BK-4) and moved in `build-skip` to a
`deferred` issue grouped by cause. Both causes need the runtime to call back into compiled AGL
or foreign code, a mechanism of its own:

- `testing.host` and `testing.program`: scripted handlers, AGL closures the runtime would call
  (roots `0019`, `0033`-`0035`, `1008`, `1021`, `1022`).
- `testing.stand_in` and `testing.handle`: foreign functions and resources (roots `0037`,
  `0052`, `0077`, `0079`, `1011`, `1066`).

Measured on `conformance/test/build-skip` at 439559bc: 56 roots are listed `#866 t.io`. 13 use a
left-out call; the other 43 use only `t.io` and this slice's calls, and leave the list unless the
build refuses them for another cause, which then gets its own issue. `t.simulated` and
`t.forall` stay on #895.

## Design

**Fresh world.** One process per test (BK-101) already gives each test a fresh world with seed 0.
Nothing carries between tests, so no reset is needed.

**`t.io`.** `Expr::Field { name: "io" }` on a `ValTy::Test` compiles to
`call ptr @agl_rt_root()`, typed `ValTy::Io`: the same root scope compiled `main` gets. Any other
field on a `Test` stays refused.

**A test build is a simulated build.** Today `link_tests` passes `simulate: None`, and every
emit-time gate (`emit/fs.rs` 265, `emit/net.rs` 92/222/278/459, `emit/proc.rs` 22,
`emit/http.rs` 268/436) tests `opts.simulate.is_none()`, so a test's `io.proc.run` or
`net.listen` would reach the host. `agl_llvm::Options` gains `fn simulated(&self) -> bool`,
`simulate.is_some() || tests`, and every such gate reads it. Pinned in 0089 by an unscripted
`proc.run` giving `Err(NotFound)` and a `net.listen` on the simulated net.

**Test-world flag.** A test build emits `@agl_simulated = 2` where a simulated program build
emits `1`; no new symbol, so program builds are byte-identical. `simulated()` stays `!= 0`, and a
new `agl-rt` `testing()` is `== 2`. It changes two sinks, only in a test build:

- `agl_rt_print` appends the line to a runtime list `PRINTED` instead of writing fd 1. This is
  what `agl test` does (`natives/sys.rs` `Console.print`: a non-real world pushes to
  `world.printed`). It also keeps the outcome protocol on stdout clean: a test that prints
  `end ok` cannot forge an outcome.
- Every log sink appends the JSON line (SM-7 shape, no newline) to a runtime list `LOG` instead
  of writing fd 2: `agl_rt_log` and `cap.rs` `log_pairs` (the simulated net's lines, mirroring
  `agl-interp` `natives/net.rs:630`). `Line` flushes in 512-byte pieces, so in a test build
  `log_line` writes into a growable buffer instead, and the whole line becomes one entry. Pinned
  by a 600-byte message giving one `log_lines` entry.

`agl run` and `agl build` of a program are unchanged.

The scheduler is M:1 on one thread (`sched.rs`), so the buffers and the queue need no locking.

**Scripted stdin.** `agl-rt` gains a queue of scripted entries, each a line or a failure reason.
Today the simulated `Console.read_line` is decided at emit time (`emit/fs.rs` 249-296, always end
of input); it becomes a runtime call for every simulated build, reusing the failure `Err`
construction of the real `stdin.rs` path but carrying the queued reason verbatim, the empty
string included (AR-76), not the real path's constant reasons. Under the simulated `Io` it takes the front entry: a line is `Ok(Some(line))`,
a failure is the same `Err` value `agl test` gives (AR-75, AR-76), and an empty queue is
`Ok(None)`, as today. A program build never fills the queue, so its behaviour is unchanged
(SIM-3, SIM-14). A cancelled read consumes nothing (AR-19).

**`std.testing` natives.** New `agl-rt` entry points, called from `std_on` arms
`("testing", _)`:

| Call | Runtime | Behaviour, as `agl-interp` `natives/sys.rs` |
| --- | --- | --- |
| `file(io, path, content)` | `agl_rt_testing_file` | Resolve `path` against the root (SM-9); put the file, making parents, timestamped `now`. A path above the root, a directory, or a file in the way ends the test as `t.fail` does, with `testing.file: \`<path>\` <why>` |
| `stdin(io, lines)` | `agl_rt_testing_stdin` | Push each line on the queue |
| `stdin_failure(io, reason)` | `agl_rt_testing_stdin_failure` | Push the reason, verbatim |
| `advance(io, span)` | `agl_rt_testing_advance` | Negative span traps `Contract` with `agl test`'s message (SM-12). Past `Instant`'s range traps as the clock overflow does. Otherwise `NOW` becomes `max(NOW, now + span)` and nothing else: as in `World::advance`, which only sets `now`, it is not a switch point, and due timers and deadlines fire at the next scheduler decision, as they already do (`sched.rs` `fire_timers`) |
| `env(io, name, value)` | `agl_rt_testing_env` | Set `name` in a simulated environment map that the simulated `Env.get` (`cap.rs` `agl_rt_env_get`, now always unset) reads. Under the simulated `Io` the map is looked up before `bad_name`, as `agl test` looks up any name: `env(io, "", "x")` then `get("")` is `Some("x")` |
| `platform(io, p)` | `agl_rt_testing_platform` | Set the `(os, arch)` codes the simulated `agl_rt_platform` gives |
| `printed(io)` | `agl_rt_testing_printed` | A new `List<String>` of `PRINTED` |
| `log_lines(io)` | `agl_rt_testing_log_lines` | A new `List<String>` of `LOG` |

"Ends the test as `t.fail` does" uses part 1's path: stderr line, `end fail`, exit 1. That matches
the interpreter's `Stop::Fail`, which `run_tests` reports as `FailureKind::Fail`.

The runtime stays `no_std` with no dependencies. The two buffers and the queue use the runtime's
own allocation, and their strings are counted as any other, so `count::serial()` tests cover them.

**Deadlock.** Part 1's review left the deadlock outcome to this part, and `t.io` makes it
reachable. A compiled deadlock exits 101 with no `end` line, which the harness reads as `trap`;
the interpreter's `FailureKind::Deadlock` is also read as `trap` (part 1). Pinned by
`test/1075`.

**Limits the compiled build does not enforce.** A compiled test has no step budget (TL-13) and
does not read a package's heap limits. A root whose test depends on one builds and differs:
`1035-step-budget` (`for {}` stopped as `Steps`), and possibly `1030-pipe-heap` and
`1033-unread-chunk-heap` (`OutOfMemory`). BK-102 lists only refused roots. **BK-107:**
`build-skip` also takes `name #issue limit <what>` for such a root; the harness skips it without
building or running it, and the issue tracks the missing limit. Only a root whose difference is
an interpreter `Steps` or a package-limit `OutOfMemory` may take that form; the builder confirms
each by its outcomes, and any other difference stays a miscompile.

**Harness.** `test_build_suite.rs` is unchanged except the skip lists and the `limit` form. The comparison stays
outcome-only (BK-101). `sim_suite` (SIM-3, SIM-14) must stay green, since the stdin change reaches
simulated program builds.

## Errors and recovery

No diagnostics, no front-end change. A deferred `testing.*` call is refused by the existing
fallthrough, `` `testing.<name>` is not compiled yet``.

## Spec gaps

- **BK-104.** Amends SIM-3 for compiled test builds: `Console.print` and `Log` go into the
  test world's `printed` and `log_lines` lists, never to the process's stdout or stderr, as
  `agl test` keeps them. A test build is a simulated build at every emit-time gate. The protocol on stdout carries only the harness's lines.
- **BK-105.** A program build and a test build share one scripted-stdin path: the queue is empty
  unless `testing.stdin` or `testing.stdin_failure` filled it (SM-14, AR-75, AR-76), so a
  simulated program still reads end of input (SIM-3, SIM-14).
- **BK-106.** Which `std.testing` functions compile: the eight above. The rest are refused (BK-4)
  and tracked by cause.
- **BK-107**, **BK-108.** The `limit` form of `build-skip`, above; BK-108 records that it amends BK-102. Only `1035-step-budget` takes it (#901);
  `1030` and `1033` match compiled.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0089-compiled-test-world` | accepts | `t.io`; `testing.file` then a read; `stdin` lines read in order, then end of input; `printed` after prints, including a printed `end ok` and `check` line that the protocol ignores; `log_lines` after `Log` calls; `advance` moving `Clock.now` and `elapsed`; `env` then `Env.get`, the empty name included; `platform`; a 600-byte log message as one entry; an unscripted `proc.run` giving `Err(NotFound)`; a `net.listen` on the simulated net. Log order pinned for: a task sleeps 1s and logs, the test advances 2s, logs, then yields; both modes give the same `log_lines` (BK-104, BK-105) |
| `test/0090-compiled-test-fresh-world` | accepts | Two tests that each write a file, print and log, then check the world holds only their own; the second runs after the first in both modes (fresh world per test) |
| `test/1074-compiled-test-world-failures` | rejects | Each in its own test: `testing.file` above the root, under a file, over a directory, and at `"/"` (outcome `fail`); `advance` with a negative span (trap `Contract`) and past `Instant`'s range (clock-overflow trap); failing `t.equal`s on `printed`, `log_lines`, `Env.get` after `env`, and the platform after `platform`; `stdin_failure("")` read as `Err` carrying the empty reason, then a failing check; `t.io.isolate` around a negative `advance` giving `Err` with a `Contract` trap, then a failing check on it (a compiled trap unwinds, not exits) |
| `test/1075-compiled-test-deadlock` | rejects | A test under `t.io` whose task waits on a channel nobody sends on: outcome `trap` in both modes, then a passing test |
| Existing `t.io` cases leaving `conformance/test/build-skip` | either | Each compared in both modes |
| G1 17-24, 32 leaving `g1/build-skip` | accept | Band 3 compiled |
| Roots still refused | refused | Re-pointed in `build-skip` to the deferred issue for their cause |

## Review

- spec-reviewer (review, 20319232): fix-then-ship — 1 MAJOR (`log_pairs` sink unpinned) fixed in 7cdaeb75; 3 MINOR: exact stdin-failure and Windows pins added in 7cdaeb75, BK-105/BK-107 pins named and BK-108 added
- rust-reviewer (review, 20319232): fix-then-ship — 1 MAJOR (quadratic `for` over a temporary list) fixed in 7cdaeb75; 2 MINOR (platform order hoisted, clamp test) fixed in 7cdaeb75
- spec-reviewer (design, uncommitted note): fix-then-ship — 1 BLOCKER (test build not simulated at emit gates), 3 MAJOR (log chunking, step-budget roots, lost rejecting pins), 3 MINOR all fixed in the note

## Departures

- Deferred roots are tracked by cause: #899 (`testing.host`, `testing.program`), #900
  (`testing.stand_in`, `testing.handle`), #901 (step budget, BK-107). `0052`, `0079` and `1066`
  are first refused by a lowering gap and moved to #896; `0017` and `1019` to #896, `0022` to #890.
- `0028-channels`, unlisted, exposed a compiled miscompile older than this slice: a `for` over a
  list released its elements only after the loop, so a `Sender` a pass held last never closed
  (SH-12). Fixed here: `agl-rt` `list.rs` `agl_rt_list_passed`, called from `emit/list.rs`
  `each`'s step block when the loop holds the list alone; pinned for `agl build` by
  `agl-run/0167-build-for-releases-each-pass` (an accepting case, so not the reserved `1311`).
- The per-pass release runs only for element types whose release is observable (`Module::release_observable`: channels, `Locked`, streams, `Memory`, listeners, connections, `Fn`, `Seq`, or a type holding one); for any other a `for` stays linear. A `for` over a temporary list of such elements still moves the tail each pass, quadratic in its length; pinned linear for `String` by `agl-run/0168-for-over-a-temporary-list-stays-linear`.
- The negative `advance` trap uses the interpreter's message with the span value.

## Seen, not filed

- The `--seed`/`--explore` roots (`0046`, `0047`, `1026`-`1029`, `1031`) are compared at seed 0
  on both sides; the harness ignores their `args`, so they pin nothing about seeds compiled.
- `for` over a `Set` or `Map` may need the same per-pass release (SH-12) compiled; not checked.
