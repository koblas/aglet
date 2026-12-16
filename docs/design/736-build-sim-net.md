# 736: compile the simulated network (`Net`, `net.serve`)

**Implements:** DOC-SPEC 8 "Simulation", 9 (isolation), 13 `std.net`, 15 (BK-35). **Pitfalls:** IMP-20. **Status:** built

## Scope
`agl build` compiles, for simulated builds only, `Net.listen`, `Net.connect`, `Listener.accept`,
`Conn.split`, `Conn.reader`, the `Incoming` reader and `Outgoing` writer under every compiled
`Reader`/`Writer` member, and `net.serve`. Each matches `agl run` in stdout, stderr, status and
trace.json. Part 3b of #736 (3a, `Proc`, is BK-59).
- **Not here:** `Net.only` (#791: a compiled capability is a bare scope pointer with no room for a
  host list; it stays refused, `run/0044-sim-net-only` on build-skip). `http.*` is part 3c, the next
  PR. `http.json` waits for compiled JSON.
- **Real `Io`:** every `Net`, `Listener`, `Conn` and `net.serve` call is refused at emit time when
  `opts.simulate` is `None` (BK-4, AR-6; as BK-59 does for `Proc`). `agl-run/1009-net-not-built`
  stays on build-skip and gains a `build-stderr`.

## Design
The interpreter is the reference: `crates/agl-interp/src/natives/net.rs` (entries, `pipe`, `connect`,
`open_listener`, `accept`, `serve`, `served`, `Incoming::fill`, `Outgoing::drain`/`finish`) and the
NS rows (NS-1..NS-11). The build copies its order of checks, its error values and its switch points.

**Runtime, new module `crates/agl-rt/src/sim/net.rs`** (no change to `chan.rs`'s rules):
- *Pipe*: one `agl-rt` `Chan` of byte chunks with no bound (NS-3), one per direction. The net reader
  and writer read the channel's `senders`/`receivers` counts for NS-4: closed and empty is the end of
  input; no sender left and not closed is `Reset`; a write with no receiver left is `Reset`.
- *Listener table*: in the simulated world, keyed by (lowercased host, port), each entry the backlog
  `Chan` of not-yet-accepted connections and an `http` flag (part 3c sets it). Releasing a `Listener`
  removes its entry and drops its queued connections, whose peers then read `Reset` (NS-7).
- *Conn*: a counted resource object holding the two pipe ends. `connect` makes both pipes, queues the
  server's `Conn` on the backlog, returns the client's. `split` gives `(Reader<Incoming>,
  Writer<Outgoing>)`; `reader` closes the outgoing pipe first (its peer reads the end of input).
- *Calls*: `agl_rt_net_listen/connect/accept` return a code (`OK`, `CANCELLED`, `REFUSED`,
  `UNREACHABLE`, `FAILED` with a reason string written out; `DENIED` unused until #791) and the
  object. `connect` follows the interpreter's lookup: bad host name `Failed`, a raw listener at
  (host, port) connects, a host listening at another port is `Refused`, else `Unreachable` (NS-2).
  `Failed "address in use: <host>:<port>"` spells the host as the caller wrote it (NS-1). Host checks
  (`host_name`) are ported as pure Rust with the interpreter's unit tests.
- *Channel ids*: allocated in the interpreter's order — the backlog at `listen`, then at `connect`
  the up pipe, then the down pipe — so later "channel N" in deadlock reports matches.
- *Waits* (NS-8): a new `chan::Wait::Net(kind, chan)` with kinds `Accept` and `Read` (and `Http`
  in part 3c), matching the interpreter's `Wait::Net`: `Accept` is ready when the backlog is
  non-empty, `Read` when the pipe has a chunk, is closed, or has no sender left; both when the wait's
  scope is blocked. The deadlock report says "to accept a connection" / "to read from a connection".
  The backlog has no sender, so plain `recv` readiness (`no_sender`) must not be used for it.
- *Switch points* (NS-8): the blocking check's switch point (`agl_rt_io_point` semantics) first in
  `listen`, `connect`, `accept`, every refill (also one served from the part-read chunk held from
  an earlier read), every drain (even an empty one) and every `finish`; `accept` and a refill switch
  again each time they wait. A buffered `write`, `split` and `reader` are not switch points.
- *Scope of each wait* (TK-3, BK-48): `connect`, `listen` — the capability's scope; `accept`, refill,
  drain, finish — the running task's `runs_in`, else its own scope, as `agl_rt_join` reads it (so a
  read inside `io.within` times out); `net.serve`'s accept — `io`'s scope.
- *Reader and writer*: the runtime's own `Fill`/drain/finish functions over a pipe, plugged in as a
  package source and sink (`agl_rt_reader_package`, `agl_rt_writer_package`). The runtime never
  builds a sum: when the reader or writer is made, the emitter builds the two error values the pipe
  can give — `stream.Net(net.Reset)` and `Cancelled`, each as the member's `stream.Error | Cancelled`
  — and hands their bytes (no counted fields) to the runtime, which copies the right one to the
  member's `err` and returns `ERR`. The existing member code turns that into the `Err`.
- *Release*: a `Conn` dropped unsplit, a writer dropped without `finish`, a reader dropped: the peer
  sees `Reset` (NS-4). A listener released drops its queued connections (their peers read `Reset`).
  A pipe nobody reads grows without bound: the interpreter traps `OutOfMemory` at its heap limit, the
  build never does (BK-24); no case reaches it.

**Emitter, new module `crates/agl-llvm/src/emit/net.rs`** (`net_member`), one dispatch arm for
`("Net" | "Listener" | "Conn", _) | ("net", "serve")` in `emit.rs`:
- builds `net.Error` values from the codes (variants by name from the std table, like
  `stream_err`/`proc_member`), wraps them in `Result` with return-trace sites `connect`, `listen`,
  `accept` (new `Site` kinds appended in one block at the end of `SITE_LABELS`);
- adds the calls to the switch points in `emit/task.rs` where the interpreter switches.

**`net.serve`** (DOC-SPEC 9, NS-5, NS-7, NS-10): emitted inline as the interpreter runs it — a
group opened in `io`'s scope at the serve call's site; a loop of `accept` in `io`'s scope, each
connection spawned as one task (spawn site: the serve call) whose entry thunk calls the handler with
the task's own `Io` (a child of serve's group) and the `Conn`; cancelled, it ends the group (waiting
for running handlers), then releases the listener (a connection queued meanwhile is reset), and
returns `Err(Cancelled)`. That `Err` gets no return-trace site: NS-7 says it never reaches `main`.
No helper task the interpreter does not have: task ids and every `ready` list depend on it. The
connection task's thunk catches a trap itself, as `isolate` does (`agl_rt_caught`): it leaves BK-27's
pending flag clear, restores `runs_in`, releases the `take`n `Conn` once (the unwind already
released it if the handler owned it), writes through `agl_rt_log` the line
`{"level":"error","message":"the handler trapped","trap":"<Kind>: <message>","at":"<file:line:col>"}`
(keys in that order, the interpreter's escaping), and returns normally so the group is not
cancelled. A trap in a task that is not a serve handler keeps the compiled order unchanged (NS-10,
IMP-21): the trapping task's frames unwind first (its writer is abandoned), then its group is
cancelled; a peer woken by both checks cancellation first and sees `Cancelled`, not `Reset`.

## Errors and recovery
No new diagnostic. Build refusals: "`<Owner>.<name>` under the real `Io` is not compiled yet"; and
`Net.only` stays "`Net.only` is not compiled yet" (#791).

## Spec gaps
None open in the spec: DOC-SPEC 13 and the NS rows fix the simulated behaviour. Recorded as BK rows
(BK-68, which also records the build's departures: `ValTy::Listener`/`Conn`, `net.Port` lowered to `Int`, the trap line logged by the runtime's `agl_rt_handler_trapped`): the compiled form (runtime pipes on `Chan` with `Wait::Net`, emitter-built errors, serve
isolation in the task thunk, real `Io` refused at emit time), amending SIM-5 and BK-31 for `Net`;
that `net.serve`'s handler `Io` is the handler task's scope under serve's group (NS-11 says so for
`http.serve` only); and BK-24's departure for a pipe nobody reads.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0042-sim-net-loopback` | accepts: listen twice `Failed`, raw accept in a task, split both ways, `Conn.reader`, end of input, released listener `Unreachable`, bad host `Failed` | NS-1, NS-3, NS-4, trace draws |
| `run/0045-sim-net-edges` | accepts: `Failed` spelled as written, other port `Refused`, closed reader → writer `Reset`, unsplit `Conn` dropped → `Reset`, read under `within` times out, released listener resets a queued connection | NS-1, NS-2, NS-4, NS-8 scope |
| `run/0043-sim-net-serve` | accepts: `net.serve` echo, trapping handler logged and its client `Reset`, next served, cancel, address free after | DOC-SPEC 9, NS-5, NS-7 |
| `run/0046-sim-net-serve-edges` | accepts: trap inside `Locked.with` poisons, isolated; cancel waits for a handler whose `finish` sees the cancel; a connection queued meanwhile is reset | NS-5, NS-7 |
| `run/1021-sim-net-error` | rejects: `connect` `Unreachable` through `?` to `main`, exit 1, trace `connect`, `?` | error value, return trace |
| `run/1022-sim-net-accept-deadlock` | rejects: deadlock "to accept a connection", 101 | NS-8 |
| `run/1023-sim-net-read-deadlock` | rejects: deadlock "to read from a connection", 101 | NS-8 |
| `run/0047-sim-net-big-chunk` | accepts: one 32 KiB write read in parts by a reader with an 8 KiB buffer while another task is ready; refills from the part-read chunk are switch points | NS-8, SIM-1 draws |
| `run/1024-sim-net-trap-peer` | rejects: a task traps holding the writer its peer reads; the peer logs `read cancelled`, not `reset`; 101 | NS-10 |
| `run/0048-sim-net-match-drop` | accepts: an arm that binds nothing releases the accepted `Conn` as it starts; the peer reads `Reset` | NS-9 |
| `run/0049-sim-net-serve-trap-unsplit`, `0060-sim-net-serve-trap-reader` | accepts: a handler traps while it owns an unsplit `Conn` / after `reader`; logged, released once | NS-4, NS-5 |
| `run/0061-sim-net-cancelled-calls`, `0062-sim-net-cancelled-drain` | accepts: every net call in a cancelled task gives `Cancelled`; a drain stopped by a cancel leaves the peer `Reset` | NS-4, NS-8 |
| `run/1025-sim-net-call-limit` | rejects: two tasks hit `calls = 3` with net halves live; `StackOverflow` trap report, no fault | BK-11, unwind |
| `run/0044-sim-net-only` | stays on build-skip (#791) | refusal |
| `agl-run/1009-net-not-built` | rejects: real `Io` `connect` refused by `agl build`, `build-stderr` | AR-6, BK-4 |
| `agl-run/1150-net-listen-real-io-not-built` | rejects: real `Io` `listen` refused by `agl build`, `build-stderr` | AR-6, BK-4 |

## Seen, not filed
- A partly bound `match` scrutinee is released at the end of the `match` under the build (#797, deferred).
- `on_fault` labels any SIGSEGV as a native stack overflow, which hid the cleanup-pad bug fixed here.

## Review
- spec-reviewer (design, working tree): fix-then-ship — 6 MAJOR (wait kinds, wait scopes, `Cancelled` through the pipe, switch points, case coverage, serve sites) and 3 MINOR fixed in this note and the cases
- spec-reviewer (design round 2, 1cc9794f): fix-then-ship — 2 MAJOR (NS-10 case and wording, part-read chunk unpinned) fixed: run/1024 rewritten, run/0047 added
- spec-reviewer (review, d4a4168a): fix-then-ship — 1 MAJOR (NS-9 arm release) fixed in eb985226; partial binds deferred (#797); 1 MINOR (record) fixed as BK-68
- rust-reviewer (review, d4a4168a): fix-then-ship — 1 BLOCKER (cleanup pad shared by a reused slot of another type) fixed in a29953a1; 3 MAJOR (leak check in sim_suite, two test gaps) fixed; 2 MINOR fixed
- spec-reviewer (review round 2, fe902a2e): ship
