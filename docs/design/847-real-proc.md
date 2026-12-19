# 847: `Proc.run` under the real `Io`

**Implements:** DOC-SPEC 13 (`std.proc`: `run`, `Output`, `Error`), DOC-SPEC 11 (a blocking
operation returns `Err(Cancelled)` once its scope is cancelled). **Decisions:** AR-6, BK-4, BK-67,
AR-18…AR-22 (design 844), INV-11. **Status:** built

## Scope
`io.proc.run(program, args:, stdin:)` under the real `Io` in `agl run` (`agl-interp`) and
`agl build` (`agl-rt` + `agl-llvm` `emit/proc.rs`): start the program, feed `stdin`, collect
stdout and stderr, return `Output { status, stdout, stderr }`, all without blocking other tasks.
Simulated `Proc` (SM-8, BK-67) is untouched. Not here: a streaming form of `run` (DOC-SPEC 13
says it is not designed), environment or directory arguments (the spec has none).

## Design
One shape in both backends (BK-4), so the observable result is the same.

**Spawn.** The program is looked up in `PATH` when it has no `/`; the child inherits the
environment and working directory; its standard streams are three fresh pipes; every other
descriptor of ours is close-on-exec; `argv[0]` is `program` as given. Signals as Rust std's
`Command` leaves them: `SIGPIPE` reset to default, mask empty, every other disposition inherited
(changing more needs `pre_exec`, which is `unsafe`).
- `agl-interp`: `std::process::Command` (no `unsafe`, no libc: workspace rule) with
  `Stdio::piped()` ×3; the parent ends become `mio::unix::pipe::{Sender, Receiver}` (`From<Child*>`
  impls) set non-blocking. The `Child` stays on the worker thread.
- `agl-rt`: `posix_spawnp` with file actions `dup2` the child ends onto 0/1/2, attributes
  `POSIX_SPAWN_SETSIGDEF` (`SIGPIPE` only) and `POSIX_SPAWN_SETSIGMASK` (empty), matching std. `pipe` + `fcntl`
  `FD_CLOEXEC` on all six ends, `O_NONBLOCK` on the parent's three. The opaque
  `posix_spawn_file_actions_t` / `posix_spawnattr_t` are byte buffers sized per target
  (`#[cfg(target_os)]`), with a unit test of the size per platform, as `poll.rs` does for `kevent`.
- Both: a program or argument holding a NUL byte is refused **before** any spawn call (std's own
  NUL error has no `errno`, so the rule cannot be left to it).

**Pump.** The three parent ends are registered with the poller under **one token** (stdin for
write readiness, stdout and stderr for read). Loop: re-arm every open end (the level check of
design 844), park on `Wait::Host(HostWait::Fd(token))`; on wake (token taken or not), try every
open end non-blocking until `EAGAIN`: write the next chunk of `stdin` (close the end once all is
written, so `cat` sees end of input; `EPIPE` means the child stopped reading: close it and go
on), read stdout and stderr into their buffers in chunks of 64 KiB in both backends (0 bytes: close
that end). The loop ends when all
three ends are closed. No end is ever read or written blocking, so a child that fills one pipe
while we write another cannot deadlock us.
- `EPIPE` arrives without a signal in both: the interpreter (Rust std) and `agl-rt`
  (`lib.rs:1347`) already ignore `SIGPIPE` process-wide; no new code.
- Draws: each pump wake and each backoff step is a park, so a run costs a host-dependent number
  of scheduler draws when other tasks are ready. AR-22 already lets the ready set depend on the
  host; AR-39 states that the *number* of draws a host wait costs does too, so output interleaved
  with a running `Proc.run` and not ordered by a `join` or channel may differ between runs and
  between builds. Cases order such output.

**Exit.** After the pump: `try_wait` / `waitpid(pid, WNOHANG)`. A child that closed its streams
but has not exited yet is polled again after a clock park of 1 ms, doubling to 64 ms (a timer
wait, cut by cancellation like every wait). No helper thread reaps, so the pid is reaped only
where it is killed (no pid-reuse race), and no new poller kind is needed. `status`: the exit code;
killed by signal `n`: `128 + n`.

**Cancellation.** Proc is an io point (TK-3): a cancelled scope gives `Err(Cancelled)` before the
spawn. A park cut short by cancellation (`Wait::Host` and the clock park are ready when the scope
is cancelled, design 844): `SIGKILL` the child (`Child::kill` / `kill(pid, 9)`), blocking reap
(prompt after `SIGKILL`), close every end without draining (a grandchild may hold the pipes open
for ever), return `Err(Cancelled)`; output read so far is dropped. No zombie: every path that
spawned reaps before it returns.

**Errors.** Spawn failure by `errno`: `ENOENT` → `NotFound(program)`; `EACCES`, `EPERM` →
`Denied(program)`; an executable with no `#!` line follows the host's `posix_spawnp` (macOS runs it with
`/bin/sh`, which std's `Command` does too; not pinned); anything else →
`Failed("os error N")`; NUL byte → `Failed("argument holds a NUL byte")`. The same text in both backends: the interpreter takes `raw_os_error()`, never the
`io::Error` display. A pipe or poller failure after the spawn kills and reaps the child, then
`Failed("os error N")`.

**Wiring.** `agl-interp`: drop the `Proc` arm of `not_built_real` (`eval.rs`; the `Fs`/`Net` arms
belong to #846/#848); real path in `natives/sys.rs` next to `host_read_line`, host side in a new
`host/proc.rs`. `agl-rt`: new `proc.rs`, entry `agl_rt_proc_run(scope, program, args, stdin, out,
site) -> i32` (0 ok, 1 cancelled, 2 error record written). `agl-llvm` `emit/proc.rs`: the real
path replaces the refusal, in the `fs.rs` `read_line` shape, and its module doc no longer says
the real `Io` is refused; the `run` trace site stays 30.

**Changes to the #870 machinery (minimal, named in the PR).** Both pollers: register a descriptor
for **write** readiness and under an **existing token**; `unwatch` (or rely on close removing it)
for ends closed mid-run. The level check and one-shot `take_ready` rules are unchanged.

## Errors and recovery
No diagnostic. Every host failure is a `proc.Error` value; none stops the run, none is simulated
(INV-11). Front-end and checker untouched.

## Spec gaps (rows AR-35 … AR-40)
- AR-35: real `Proc.run` built in both modes; supersedes AR-6 for `Proc` only (and its pin
  `1010-proc-not-built`), BK-67's clause that the real `Io` is refused at emit, and the citations
  of 1010 in BK-67 and `build-skip` (now `0313-proc-cat-stdin`, 1012→0294 precedent). Old rows
  are not edited.
- AR-36: when each error is given (the `errno` table, the NUL rule above; `ENOEXEC` is the host's).
- AR-37: `PATH` lookup, `argv[0]` = `program`, inherited environment and directory,
  close-on-exec, signals as std's `Command` leaves them.
- AR-38: `status` is the exit code, or `128 + n` after signal `n`.
- AR-39: output is collected in 64 KiB reads until stdout and stderr reach end and the child has
  exited; a child that stops reading its input is not an error; the run never dies of `SIGPIPE`.
  Extends AR-22: how many draws a host wait costs depends on the host.
- AR-40: cancellation `SIGKILL`s the child alone (not its descendants), reaps it, drops its output,
  gives `Err(Cancelled)`.

## Conformance plan
`conformance/agl-run`, both suites; cases use only `cat`, `true`, `false`, `sh -c`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| 0313-proc-cat-stdin (was 1010) | accepts | the issue example: `0 2`; AR-35 |
| 0314-proc-exit-status | accepts | `true` 0, `false` 1, `sh -c 'exit 7'` 7, `sh -c 'kill -9 $$'` 137; AR-38 |
| 0315-proc-large-output | accepts | 1 MiB through `cat` and 1 MiB on stderr (`sh -c 'cat >&2'`): lengths only; no deadlock |
| 0316-proc-child-sees | accepts | `true` given 1 MiB of input: status 0 (AR-39); `sh -c 'echo "$0" "$1" $AGL_X; test -f agl.toml && echo cwd' a`: argv[0], env file, cwd (AR-37) |
| 0317-proc-errors-handled | accepts | each variant matched and printed: `NotFound("no-such-agl-prog")`, `Denied("/")`, `Failed("os error 20")` from `/etc/passwd/x`; AR-36 |
| 0318-proc-deadline-handled | accepts | `within(50 ms)` over a child that closed its streams and loops: the run gives `Err(Cancelled)` (else trap), `TimedOut`, status 0; AR-40 |
| 1265-proc-not-found-to-main | rejects | `NotFound` by `?` to `main`: AR-2 report and return trace, status 1 |
| 1266-proc-deadline-kills-child | rejects | `within(50 ms)` over a running loop: `Err(Cancelled)` (else trap), then `main` returns `Err(Cancelled)` after `TimedOut`: status 1; AR-40 |
| 1267-proc-nul-argument | rejects | `Failed("argument holds a NUL byte")` by `?`; AR-36 |
| 1268-proc-denied-to-main | rejects | `run("/")?`: `Denied("/")` to `main`, status 1; AR-36 |
| 1269-proc-cancelled-before-spawn | rejects | `run("no-such-agl-prog")` in a scope already cancelled gives `Cancelled`; any other result traps (TK-3) |

Unit tests: both backends, a cancelled run leaves no zombie (`waitpid` gives `ECHILD` after);
the backoff path (`sh -c 'exec >&- 2>&-; sleep 0.05'`); spawn-attr sizes per platform.
`run/0040-sim-proc-not-found` is unchanged.
- spec-reviewer (review, 2547fed1): fix-then-ship — 2 MAJOR fixed in 76fb7d28 (cancel mid-run and in the exit re-check pinned by trap in 1266/0318; 0316 prints argv[0], args, env, cwd, open fds; 0314 pins `SIGPIPE`), 3 MINOR fixed (NUL program in 0317, AR-36 names the poller-failure stop, Review record)
- rust-reviewer (review, 2547fed1): ship — 3 MINOR fixed in f9998989 (rt token 0 cleared on a failed register, unbounded test wait, poller tests for shared tokens and write interest) plus the `kill` binary in the zombie test

## Seen, not filed
- `pipe` + `fcntl(FD_CLOEXEC)` is racy under several workers; harmless under BK-35's one worker.
- A cancelled child's descendants keep running (AR-40); `process_group(0)` would allow a group kill if ruled.

## Departures in the build
- `ENOEXEC`: on macOS `posix_spawnp` (and so std's `Command`) runs a file with no `#!` through
  `/bin/sh`; the planned `Failed("os error 8")` cannot be had without `unsafe` in the interpreter.
  Left to the host (AR-36), dropped from 0317; on glibc the two builds may differ (seen, not filed).
- 0315/0316 build their input with `Bytes.zeroed`, since `agl build` does not compile `bytes.concat`.
- 1269 traps on any result but `Cancelled`, since `within` drops the body's value.

## Review
- spec-reviewer (design, note draft): fix-then-ship — 5 MAJOR fixed in the note (draw count recorded in AR-39 with fixed 64 KiB reads; agl-rt signals match std; a case for every variant both ways and for Cancelled before the spawn; AR-37 pinned by 0316; ENOEXEC planned for 0317, then left to the host: see Departures), 3 MINOR fixed (1266 wording, SIGPIPE already ignored in agl-rt, record updates)
- A built binary that dies through `internal`, a fault or `die` leaves a running child; `agl run` kills it in `Drop`. AR-40 covers cancellation only.
- An executable with no `#!` line: on glibc, std's `Command` and `posix_spawnp` may differ (AR-36 leaves it to the host).
- rt poller scans its descriptors linearly per park; the interp pump zero-fills 64 KiB per step.
- The run suite reads a stray `conformance/agl-run/.claude/.cc-writes` directory made by the harness as a case.
