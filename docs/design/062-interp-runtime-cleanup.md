# 062: interpreter runtime clean-up (spawn, natives, waits, release walk, pipes)

**Implements:** no new rule. Keeps DOC-SPEC 11 ("Scheduling"), 13 ("Streams", "Files and
network") and 9 ("Return traces") as built. **Pitfalls:** IMP-16 (one draw per decision),
IMP-20 (counted ends). **Invariants:** INV-10 (tests deterministic). **Decisions touched:** TK-9,
TK-13, NS-3, NS-4, ST-15, SD-2, TR-6, TR-7. **Issues:** #211, #205, #223, #266 (closed here or
re-homed to #289, #290), #201, #291. **Status:** built

## Scope

In, in `crates/agl-interp` and `conformance/`, plus two small lowering edits in `crates/agl-check`
and `crates/agl-ir` that the coordinator cleared (DF-12 and DF-13 work elsewhere there):

- **#211.1 Spawn without a spawner thread.** `run_as_test` opens the `std::thread::scope` and every
  task spawns its own thread through it; no helper thread, no `mpsc` round trip per spawn.
- **#211.2 Shared natives.** `natives: Arc<[Option<Native>]>`, cloned by count per task.
- **#211.3 Real waits only.** `Wait::Io` goes. `switch` takes the `Wait` a task blocks on;
  `yield_point` is the switch point that waits for nothing (the task stays `Ready`). The dead
  arms in `refresh` and `deadlock_report` go with it.
- **#205 (stream half).** One helper, `call_package`, for the package call of `Src::Package`
  (`fill`) and `Snk::Package` (`drain`, `finish`): take the value out, `call_out`, put the final
  `self` back.
- **#201 Stream makers as values.** `Expr::StdFunc` and `Callable::Std` carry `stream:
  Option<StreamImpl>`. Lowering resolves it with `std_stream` at the value's node, whose type
  arguments the checker records as for a call; calling the value sets `Interp::stream` around
  the native, as `Expr::Std` does. ST-15 now says they run.
- **#205 (lowering half, #291).** `cause_body`'s package and std arms share `named_shape`, which
  gives a named error type's fields per variant of a sum, or its own.
- **#223.1 Sweep cost.** `World` keeps `live_res`, the indexes of the slots that may still need
  the walk. `sweep` scans only those and keeps an index while its handle is held; once the
  handle is gone it frees the slot's resource, if any, and drops the index. A slot taken out for
  a call (`with_reader`, `with_writer`) has no resource while the call runs, so "holds one" would
  lose it: the handle decides. `put_back` re-adds an index whose handle went during the call.
  Slot ids and channel ids are still never reused (channel numbers appear in the deadlock
  report, TK-9).
- **#223.2 Pipe copies.** `Incoming` keeps an offset into its current chunk instead of
  `split_off`. Once half the chunk is read, the unread part moves to a buffer of its own size,
  so read bytes stop counting against the heap (NS-3, reworded: at most the unread bytes again
  are held for read ones) and each byte moves about twice. `Chan::bytes` is a pipe's running
  count of the bytes its chunks hold, changed only by `push_bytes` (in `Outgoing::drain`) and
  `pop_bytes` (in `Incoming::fill`); no abandon action clears a pipe, and task channels that
  carry `Bytes` leave it 0. `Outgoing::drain` reads it instead of summing.
- **#223.3 Layout.** `alloc`, `sweep`, `abandon` and `answers` move to `world.rs` beside
  `ResSlot`.
- **#223.4 Coverage.** A handler is `fn(Io, Request) -> Response` and cannot return `Err`, so
  the `Err(e) => Err(e)` arm of `served` is SM-11's stop that is not a trap: a rejecting case,
  a handler that calls `http.fetch`. It stops the test only while `http.fetch` is not built
  (#217); when it is, the case needs another stop.
- **#266 rest.** The `Show` row cannot happen: `Result` does not implement `Show` (E0240,
  `bound-not-met`), so `f"{r}"` on a traced `Err` is rejected at check time; `string.debug` of
  one is already pinned (`test/0045`). The `t.simulated(seed:)` pin moves to a new issue that
  builds the second world. Rev 471's two rulings (TR-6 `Trap.trace` innermost first, TR-7 a
  guard's `else` continues) are built: TR-6 is pinned by `test/0017`, `test/1008` and
  `test/1019`, TR-7 by `test/1025`.

Out:
- **#211.4 A spinning task starves the others.** A step budget for `agl test` changes behaviour
  (TL-9's `steps` is compile-time only): #290, to count steps, never time.
- `t.simulated(seed:)` keeping its own seed: #289, with the SD-2 row.

## Design

**Spawn (sched.rs).** `trait SpawnIn<'s>: Sync { fn spawn_task(&'s self, prog: &'s Program,
start: TaskStart<'s>) -> bool; }`, implemented for `std::thread::Scope<'s, 'e>` with
`Builder::spawn_scoped`. `TaskCtx<'s> { id, baton, threads: &'s dyn SpawnIn<'s> }`, so `Interp<'p>`
keeps one lifetime: its `task` is `Option<TaskCtx<'p>>`. The trait object makes `Interp`
invariant in `'p`, so the test's interpreter, made before the scope opens, moves in and out by
`Interp::rebind(self, prog) -> Interp<'q>`, which moves every field and drops `task` (it is
`None` before and after a test). A host that refuses a thread still traps `OutOfMemory` (TK-13).

**Release walk.** `sweep` loops: scan `live_res`; keep each index whose handle is held; for
the rest, free the slot's resource if it holds one and drop the index. Freed resources' abandon actions run
after the scan, as now, and a reader over a reader is freed the round after its owner.

## Errors and recovery

None new. Every changed path keeps its `internal(...)` failure on a broken invariant; nothing
panics.

## Spec gaps

None open. NS-3 gains the part-read chunk sentence (#223.2), and SD-2 points at #289.

The spawner thread's own allocations ran on another thread, beside the test's heap count; with
it gone, a test's heap figure no longer depends on that thread's timing. The `limits.rs` unit
tests that read the process heap now run one at a time: one holds 2 MiB, which pushed the
others past their 1 MiB limit when they ran together (a flake seen while building this).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0026-own-streams` (`stream_makers_as_values`) | accepts | ST-15: `Reader.over`, `sized` and `Writer.over` as values, over package and std streams |
| `test/1016-stream-maker-values` (renamed from `-not-built`) | rejects | ST-15: a value-made reader passes its package source's `Err` up, trace from the `read` |
| `test/1022-net-failures` (`a_handler_stop_passes_through`) | rejects | #223.4: a handler's stop that is not a trap passes through `served` and ends the test (SM-11) |
| `test/0051-part-read-chunk` | accepts | NS-3: a 1 MiB chunk read nearly through leaves room for 4 MiB under a 5 MiB heap |
| `test/1033-unread-chunk-heap` | rejects | NS-3: the same chunk mostly unread still counts: `OutOfMemory` |
| `test/0050-many-connections` | accepts | #223.1/2: 2,000 connect/accept/finish rounds and a 64 KiB chunk read in 8 KiB steps finish; counts work, no timing |
| unit tests (`stream.rs`, `net.rs`) | — | `live_res` keeps only what is live, a slot put back after its handle went is released; `Chan::bytes` equals the recomputed sum |
| all existing cases | unchanged | refactor: no existing expected file changes; `1022` gains one case |

## Review

- spec-reviewer (design, d458606): fix-then-ship — 3 MAJOR (walk rule by handle, part-read chunk heap with NS-3 reworded and cases 0051/1033, #223.4 as a rejecting case) and 3 MINOR (TR-6 pins, SD-2 → #289, `Chan::bytes` scope) fixed in the note and cases
- spec-reviewer (review, 21797c8): ship — 3 MINOR fixed in 7e65d2d (NS-3 as an upper bound, NS-5 cites 1022, #217 noted)
- rust-reviewer (review, 21797c8): ship — MINORs fixed in 186f1dc (whole-chunk take, note wording, 1022 comment); left: `pop_bytes` saturating (a debug assert would panic), the `heap_lock` residual, `kill_all`'s early break (pre-existing, unreachable from input)
- spec-reviewer (review round 2, 7e65d2d, #201/#205 delta): ship
- rust-reviewer (review round 2, 7e65d2d, #201/#205 delta): ship
