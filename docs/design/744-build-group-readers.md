# 744: `g.lines` and `g.chunks` under `agl build`

**Implements:** DOC-SPEC 11 "Groups" (`lines`, `chunks`) and "Blocking I/O goes behind a channel"
(rev841 lines 1173-1175, 1277); DOC-SPEC 13 "Streams". Decisions TK-3, TK-13, TK-19, TK-20,
TK-9, TK-21, TR-4, ST-1, ST-7, BK-32, BK-35, BK-36, BK-37. **Pitfalls:** IMP-12 (`?` abandons), IMP-21 (trap
unwinding), IMP-27 (storage crossing tasks). **Status:** built

## Scope

`agl build` compiles `g.lines(take reader)` and `g.chunks(take reader, max: n)` for a reader
design 743 compiles (`Reader<Memory>`, `Reader<P>` for a package source `P`), with output, status
and seeded trace equal to `agl run`. Today `task_member` refuses both (`emit/task.rs:123`).

A reader over another std source is still refused at `Reader.over` (#749), and a file reader with
#736, so neither reaches `lines`.

## Design

**Start (`emit/task.rs`, arms `("Group", "lines" | "chunks")`).** As `agl run`'s `start_pump`
(`natives/task.rs:258`): make a channel of capacity 1 (TK-19) with `agl_rt_channel`, item type
`Result<String, stream.Error>` or `Result<Bytes, stream.Error>`; spawn one task of the group with
`agl_rt_spawn` at the call's site (the deadlock report's "spawned at", TK-9/BK-37), its environment holding the reader (moved in, design 729's `taken` field) and the
`Sender` end; return the `Receiver`. Not a switch point (TK-3), as `spawn`. When the spawn fails
(`OutOfMemory`, TK-13's 1,024 tasks), the environment drop runs with `taken == 0`: the reader is
abandoned (closed, ST-1) in the opener and the trap goes on, as `start_pump` closes it.

**Pump (emitted, one task entry per reader type and kind, `emit/stream.rs` `pump`).** The task
entry loads the reader and the sender and loops as `pump` (`natives/task.rs:168`, TK-20):

1. Read one item by calling design 743's runtime entry directly, not 743's `reader_read` member
   code (which pushes a `read_line` frame and builds its own `Err`): `agl_rt_reader_read_line` for `lines`,
   `agl_rt_reader_read(max)` for `chunks` (TK-21). Reads are not switch points (ST-6 for these
   sources), so a package `fill` runs inside the task as it does in `agl run`.
2. `Ok(None)` → stop. `Err(Cancelled)` → stop, send nothing. `Ok(Some(v))` → send `Ok(v)`.
   Another `Err(e)` (the source's own error, `Failed("not UTF-8 text")`, contract) → narrow `e`
   from `stream.Error | Cancelled` to `stream.Error`, build a fresh `Err(e)` whose return trace starts at the call's `lines`/`chunks` site (TR-4;
   two new site kinds, as 743 added `read_line`); a trace begun inside `fill` is not kept. Send it,
   stop.
3. The send is `agl_rt_send` at the call's site (where a deadlock report says the task waits, TK-9),
   a switch point (BK-36): `CANCELLED` or `CLOSED` → stop, the item is
   released (lost).
4. On stopping: close the reader (abandon, ST-1) and the sender end, so the receiver sees `None`
   after the buffered item.

A trap in a package `fill` unwinds the task through 743's thunk and pending flag; the task's own
landing pad abandons the reader through its frame, and the trap reaches the group as any task's
trap does (DOC-SPEC 9). The report's frames are the `fill` site and one frame at the call: the
task entry pushes that frame once, and the thunk's `site` is not pushed again for it. Group end cancels the task and waits (existing `agl_rt_group_end`); its
blocked `send` returns `CANCELLED`, step 3.

**Ownership.** The reader is owned by the pump's frame after its first step, as any taken capture
(design 729). The sender end is counted; dropping it at stop closes the channel for its receiver.
Items cross tasks through the channel as other sends do (`mark`, GT-7). The environment, and
through it the reader's source box and buffer, is marked crossing by 729's `cross_env` when the task
is spawned (IMP-27, GT-8).

## Errors and recovery

No diagnostics. A trap inside `fill` gives `agl run`'s report and status 101.

## Spec gaps

None new: TK-19, TK-20, TK-21 and TR-4 settle each point. Order of the task's ids and draws
follows BK-32 because start is a spawn.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0124-build-group-lines-memory` | accepts | `lines` over memory drained; two readers drained in turn; `chunks` with `max:` over a package source and over `sized(buffer: 10)` (4, 4, 2; TK-21); `lines`/`chunks` not a switch point (TK-3) |
| `agl-run/0125-build-group-lines-stops` | accepts | an `Err` (source `Ended`) sent, then the channel closes; a not-UTF-8 line sent as `Err`, the next never read (ST-7); `Err(Cancelled)` from a read sends nothing (TK-20); no receiver left: the reader stops (`Closed`) |
| `agl-run/1092-build-group-lines-error-trace` | accepts (status 1) | a reading task's `Err` reaching `main` by `?` reports a trace starting at `lines` (TR-4) |
| `agl-run/1093-build-group-lines-fill-traps` | accepts (status 101) | a trap in a package `fill` inside the reading task reaches the opener |
| `agl-run/1095-build-group-lines-too-many` | accepts (status 101) | the 1,025th reading task traps `OutOfMemory` (TK-13) |
| `agl-run/1096-build-group-chunks-error-trace` | accepts (status 1) | a `chunks` task's `Err` starts its trace at `chunks`, the trace from inside `fill` dropped (TR-4) |
| `agl-run/1097-build-group-lines-deadlock` | accepts (status 101) | the deadlock report names the reading task spawned and waiting at the `lines` call (TK-9) |
| `agl-run/0127-build-group-lines-after-group` | accepts | group end cancels the reading task; the item it holds is lost and the channel closes (DOC-SPEC 11) |
| `agl-run/0128-build-group-lines-select` | accepts | DOC-SPEC 11's program, with `show` taking `Io` because a `Console` value is not compiled yet (#730): a `select` over two `lines` channels with guards and an idle arm |
| `agl-run/0126-build-group-readers-fill-contract` | accepts | a `fill` breaking its contract (empty, longer than `max`) under `lines` and `chunks`: `Err` sent, then the channel closes (ST-5, TK-20); an `Err` held in `send` at group end |
| `agl-run/0129-build-group-lines-held-item-lost` | accepts | one switch point in the group, then a drain after it: the item in the channel arrives, the one held in `send` is lost (DOC-SPEC 11) |
| `agl-run/1098-build-group-lines-nested-fill-traps` | accepts (status 101) | a trap in a nested package `fill` under `lines` reaches the opener |
| `run/0024-seeded-group-lines-slow-consumer` | accepts, seeded, trace | a consumer taking one line then ending the group, with switch points between: the reader refilled at most three times (the line taken, one in the channel, one held in `send`; a fourth would trap, TK-19); trace equal under both builds |
| `run/0025-seeded-group-chunks` | accepts, seeded, trace | two `chunks` readers and a consumer under a non-zero seed; trace equal |

## Review

- spec-reviewer (design, draft): fix-then-ship — 4 MAJOR (no `chunks` error trace, sites of spawn
  and send unnamed, no group-end cancel case, no `select` case) and 3 MINOR fixed in the note and
  cases before build.
- spec-reviewer (review, 675844cd): ship — 3 MINOR (held item, contract under the pump, a `lines`
  trap) fixed in 46b1bbb4.
- rust-reviewer (review, 675844cd): fix-then-ship — 1 MAJOR (pump `contract` arm unpinned) and 2 MINOR
  (unreachable `pumpdeep`, reason strings twice) fixed in 46b1bbb4.

## Seen, not filed

- The pump's stop path does not pop the call frame; depth is kept per task, so nothing shows.
- An `Err` lost in `send` at group end cannot be observed apart from one never sent.

- No refusal is new here: `lines` over a reader of a reader is refused at `Reader.over`
  (`agl-run/0120-build-stream-reader-over-reader-not-built`).
