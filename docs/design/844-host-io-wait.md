# 844: Waiting on host I/O, and `Console.read_line` under the real `Io`

**Implements:** DOC-SPEC 11 (Scheduling, Cancellation and deadlines), the `Console` table
(`fn read_line(self) -> Result<Option<String>, Cancelled>  // None at end of input`).
**Pitfalls:** IMP-18. **Decisions:** AR-8, AR-11, AR-14, BK-4, BK-32/35, BK-40. **Status:** built

## Scope
Both one-thread schedulers (`agl-interp` `sched.rs`/`world.rs`/`host.rs`; `agl-rt` `sched.rs`/`cap.rs`)
learn to park a task on host I/O: a descriptor's readiness, or a job on a helper thread. The idle
wait (today a sleep to the next timer) becomes a wait on the host poller, bounded by that timer. Built
on it: `Console.read_line` under the real `Io`, in `agl run` and `agl build`. Later: files #846,
processes #847, network #848 use the same API; #845 needs none of it. Simulated `Io` is untouched.

## Design
**Poller.** One per run, made on first use under the real `Io`: `kqueue` on macOS, `epoll` on Linux,
plus one wake descriptor (a pipe, read end registered) that helper threads write to.
- `agl-interp`: new module `host/poll.rs` on the `mio` crate (safe API over kqueue/epoll; `Waker`
  is the wake descriptor), since the workspace forbids `unsafe` outside `agl-rt`. One new
  dependency, justified in the commit body.
- `agl-rt` (no_std, no deps): new module `poll.rs` declaring `kqueue`/`kevent`, `epoll_create1`/
  `epoll_ctl`/`epoll_wait`, `pipe`, `pthread_create` itself, `#[cfg(target_os)]` per layout.
  Layouts: `struct epoll_event` is `#[repr(C, packed)]` on x86_64 Linux and not packed on aarch64;
  `struct kevent` per macOS `<sys/event.h>` (64-bit `ident`, 16-bit `filter`/`flags`). A unit test
  per platform pins size and offsets, since CI is Linux and development is macOS.

API, the same shape in both (names from `agl-rt`):
- `watch(fd, Interest::{Read,Write}) -> Token` / `unwatch(Token)`: register a descriptor.
- `submit(job) -> JobId`: run `job` on a new detached helper thread. A job owns everything it
  touches (moved in); it never sees an AGL value or the AGL heap. Its result is an owned host
  value (`agl-interp`: `Box<dyn Any + Send>` over an `mpsc::Sender`, then `Waker::wake`;
  `agl-rt`: the helper writes one pointer-sized word, the `malloc`ed result record, to the wake
  pipe, an atomic write under `PIPE_BUF`). **No lock, no shared mutable state**: the only thing two
  threads share is the channel or pipe. A helper never touches the AGL heap, a task, a scope or the
  scheduler's `world()`; it uses libc `malloc` (thread-safe) and its own moved-in state, and writes
  one word. The worker thread alone turns a result into an AGL value.
- `wait(until: Option<instant>)`: block in `kevent`/`epoll_wait` until a watched descriptor is
  ready, a job finishes, or `until`. Called by the idle step of `decide` in place of `sleep_until`;
  Both backends keep a count of tasks parked on the host. Only while it is above 0 does `decide`
  poll with timeout 0 once per round (so a job that finished while tasks ran is seen) and does the
  idle step call `wait`; at 0 the idle step is today's `sleep_until` and the deadlock report is
  today's, so programs that never wait on the host keep their timing and syscalls exactly.
- `ready(Token) -> bool`, `take(JobId) -> Option<result>`.

**Parking.** New wait kind `Wait::Host(HostWait)` with `HostWait::{Fd(Token), Job(JobId)}`
(`agl-interp` `sched::Wait`; `agl-rt` `chan::Wait`, state `Chan`). `refresh` (interp) and the ready
test of `decide` (rt) make it ready when the poller reported it, **or when its scope is cancelled**
(as a channel wait does), so a `within` deadline or a group's cancellation cuts the wait short and
the call returns `Err(Cancelled)` (DOC-SPEC 11, IMP-18). `next_timer` already offers every blocked
task's scope deadline (BK-40); with no timer and a host wait pending, `decide` waits with no bound
instead of reporting a deadlock; with no host wait pending the deadlock report is unchanged.
Order: ready tasks are drawn exactly as today (AR-11); only *when* a host wait becomes ready
depends on the host.

**Trigger mode.** mio registers edge-triggered (`EPOLLET`, `EV_CLEAR`) and descriptor 0 stays
blocking, so a backend cannot drain to `EAGAIN`. No wakeup is lost because **every park first
re-registers** the descriptor (`reregister`, `EPOLL_CTL_MOD` / `EV_ADD`), and both kernels report
it at once when it is readable then: a re-arm before each park is a level check. agl-rt's poller
uses the same flags and the same re-arm rule (BK-4). Readiness is a one-shot token:
`take_ready(Token)` consumes it, so of several tasks woken by one event only the first to run
reads; the rest find no token and no line, re-arm and park again. No task ever calls `read(0)`
without a token in hand, so no read blocks the thread.

**`Console.read_line`.** State on the world (interp) / runtime (rt): `Stdin { buf: bytes read not
yet returned, mode: Fd(Token) | Helper { reader, pending: Option<JobId> }, eof: bool }`, made on
the first call. The mode comes from `fstat(0)`: a FIFO, socket or character device that `watch`
accepts is **Fd**; a regular file, anything `watch` refuses (`epoll` gives `EPERM` for `/dev/null`
and regular files), or an `fstat` failure is **Helper**. So the mode is the same on macOS and Linux
for each harness input: `stdin` file → Helper, `stdin-hold` pipe → Fd, none (`/dev/null`) → Fd on
macOS if kqueue accepts it, else Helper; both give end of input at once.
- **Fd:** until `buf` holds a `\n` or `eof`: re-arm, park on `HostWait::Fd`; on wake, if
  `take_ready` gives the token, one `read(0)` of up to 64 KiB (0 bytes: `eof`); else re-park.
- **Helper:** if no job pending, submit one that moves the reader in, reads one line, hands back
  (reader, line or end or error); park on `HostWait::Job`. The first task to run after it finishes
  takes the result; others re-check `buf`/`eof` and, if still nothing, submit the next job.
A call is an io point first (a cancelled scope gives `Err(Cancelled)` before a buffered line), then:
a whole line in `buf` is split off and returned; `eof` with empty `buf` gives `Ok(None)`; `eof` with
bytes left gives them as the last line. Cut short while parked: `Err(Cancelled)`, nothing consumed;
`buf` keeps what was read and a pending job stays pending for the next call (AR-19).

Done when 1 is reached by cases through the Fd mode; Done when 2 through the Helper mode (0293,
0299). Unit tests in both backends force each mode, including a cancelled wait with a job pending
that the next call adopts, and a level check after a partial read of a long line.

## Errors and recovery
No diagnostic. A host read error ends input (`Ok(None)`, sticky; unit test only, no harness
input makes `read(0)` fail). Poller set-up failure stops the
run with the existing internal-error path (status 2), never a simulated stand-in (INV-11).

## Spec gaps (rows AR-18 … AR-22 in docs/decisions.md; rows that cite 1012 are not edited)
- AR-18: real `Console.read_line` is built. Supersedes AR-8, the part of SIM-13 by which a
  real-`Io` build refuses it, and SIM-14's and build-skip's citations of `1012-stdin-not-built`
  (now `0294-stdin-end-of-input`). Bytes read past a line stay in the program's buffer.
- AR-19: a call cut short by cancellation consumes nothing; the next `read_line` gets the line.
- AR-20 (interim; ruled on #867 2026-12-19 to return `Err` as ST-7 does, built in a later slice): lines split as ST-7/SR-6. ST-7 gives `Err(Failed)`
  for bytes that are not UTF-8, but `Console.read_line` declares only `Cancelled`; until ruled (#867),
  each bad sequence decodes as U+FFFD and a host read error is a sticky end of input.
- AR-21: harness (`run_suite.rs` and `build_suite.rs` alike): a case's `stdin` file is given as
  standard input, a regular file; `stdin-hold` is written to a pipe held open until the program
  exits (spawn, write, keep `ChildStdin`, drain stdout/stderr on threads, wait, then drop). None:
  `/dev/null`, as today. Both suites kill a case after 30 s, so a lost wakeup fails, not hangs.
- AR-22: extends BK-32's "holds up to host timing": once a task waits on the host, when it becomes
  ready, and so the ready set a draw sees, depends on the host. Draws themselves are unchanged.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| agl-run/0293-stdin-read-lines | accepts | `stdin` file (Helper): lines, `\r\n`, last line without `\n`, then `None` (AR-20) |
| agl-run/0294-stdin-end-of-input | accepts | `/dev/null`: `before`, `end of input`; `1012-stdin-not-built` renamed, as earlier flips were (#831) |
| agl-run/0295-stdin-within-cut-short | accepts | `stdin-hold` empty; `within(300ms)` body swallows the read's `Err(Cancelled)` and returns a value; `within` still yields `TimedOut` (IMP-18) |
| agl-run/0296-stdin-other-task-runs | accepts | `stdin-hold` empty; a task waits on a read in `within(400ms)` while another prints three lines 10ms apart; then `timed out`. No duration printed |
| agl-run/0297-stdin-pipe-lines | accepts | `stdin-hold` `a\nb\r\n` (Fd): two lines, then a third read under `within(300ms)` → `timed out` |
| agl-run/0298-stdin-cancelled-read-keeps-line | accepts | `stdin` `a\nb\n`: read `a`; in `within(10ms)`: `let _ = sleep(50ms)`, then `read_line` → `Err(Cancelled)` before a buffered line; then read `b` (AR-19) |
| agl-run/0299-stdin-not-utf8 | accepts | `stdin` file `0xFF` `x\n`: prints `\u{FFFD}x` (AR-20) |
| agl-run/1249-stdin-task-wait-cut-by-deadline | rejects | `stdin-hold` empty; `within(50ms)` over a group whose reader task is parked; `join` gets the reader's `Err(Cancelled)` in time; `TimedOut`, then `main` returns `Err(Cancelled)`, exit 1 |
| agl-run/1250-stdin-reader-task-cancelled | rejects | `stdin-hold` empty; `cancel()` on a parked reader task, which reports from a `shielded` scope before the body prints; the group then returns `Err(Cancelled)`, exit 1 |
| agl-run/1252-stdin-wait-cancelled-by-trap | rejects | `stdin-hold` empty; a sibling's trap cancels the group and cuts the parked read; trap report, exit 101 |
| agl-run/1251-stdin-two-readers | rejects | `stdin-hold` `a\n`; two tasks each read in `within(300ms)`: one token, one `read(0)`, no hang; main prints lines 1, timed out 1; which reader loses shows in the return trace and holds up to host timing (AR-22), then returns the `Err(Cancelled)` the loser's read gave, exit 1 |
`1012-stdin-not-built` leaves `build-skip`; every case above also runs under `agl
build` (BK-4). Rust unit tests: both pollers park on a pipe's read end and wake on readiness, on a
deadline, on a job (Done when 1–2; no AGL surface reaches a bare descriptor before #846).

## Review
- spec-reviewer (design, draft): fix-then-ship — 7 MAJOR fixed in the note (trigger mode and re-arm, one-shot readiness token, fstat mode choice, cases 0298/0299/1249-1251, AR-20 ruling, AR-22); 3 MINOR fixed (0295 IMP-18 form, 30 s kill, superseded rows listed)

- spec-reviewer (review, 4cc923e7): fix-then-ship — 1 MAJOR (failed-read unit test) and 3 MINOR (trap case back as 1252, 1250 pins `cancel`, AR-19 pins) fixed in 6abaccb6 / 8ad0c0cc
- rust-reviewer (review, 4cc923e7): fix-then-ship — 2 MAJOR (build_suite stdin default, error-path tests) and 3 MINOR (EAGAIN, stale idle check, CLOEXEC) fixed in 6abaccb6

## Departures in the build
- No host-wait counter: a decision scans live tasks for a host wait, gated on a poller existing, so a killed parked task cannot leak a count.
- A helper job reads until a `\n` or the end; bytes past the line stay in `buf`.
- 1249 became a deadline over a group with `join`; the trap form moved to 1252, and 1250's reader reports from a `shielded` scope, since a cancelled scope cannot print.
- Amended by AR-82 (#911): built code polls with timeout 0 once 32 decisions or about 1 ms have passed while tasks are ready, not at every decision, and drains a full batch of events.

## Seen, not filed
- agl-rt `stream::tests` (`a_top_up_over_one_byte_fills_is_linear_and_in_order`, `a_stepped_reader_dropped_mid_member_leaves_nothing_live`) fail on Linux in Docker when run with the whole crate, also on 81f624f5; each passes alone (shared count stats across parallel tests).
- A readiness token left by a cancelled waiter is used later for a `read(0)`; on a terminal whose input was flushed in between, that read would block the thread. Input: tty, a read cut short after readiness, then `tcflush`.
