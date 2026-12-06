# 044: Streams, `defer` and self-release at run time

**Implements:** DOC-SPEC (rev 423) 10 (Resources rules 2, 3 and 5; Defer; a package's own
resource types), 13 (Streams, `std.stream`, `std.fs`'s `open` and `create`), 12 (simulation).
Builds on 037 (the simulated world), 041 (the stream signatures, SL-34) and 043 (the resource
checks, RS-13, RS-17, RS-18). **Pitfalls:** IMP-12, IMP-23. **Issues:** #175 (STD-1d4), part of
#156. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| `stream.memory`, `Reader.over`, `Reader.sized`, `Writer.over`, every `Reader` and `Writer` method of §13's listing | `Clock.after`, `Receiver.recv`, `select`, tasks (#157) |
| `Reader.fill`, `Memory.fill`, `Writer.drain` and `Writer.finish` through their impl lines | `fs.File`'s and `Boxed`'s impl-line methods: no program can hold a bare `File` or `Boxed` (`open` gives a `Reader<File>`, `boxed()` a `Reader<Boxed>`), so they stay not built |
| `Fs.open`, `Fs.create`, with the SM-10 view rules moved onto them | `Conn.split`, `Conn.reader`, `http` streaming (#159) |
| `defer`: normal exits only, reverse order, a trailing `?` | A std member used as a value whose argument is a package stream (`let f = stream.Reader.over`): not built (#201) |
| Abandon on every path, a package resource type's included | `copy_to`'s kernel path (G2) |
| A package's own `Source` and `Sink` (`fill`, `drain`, `finish`) | `Io.shielded`, which §10's cleanup after a failure uses (#157); a release walk for abandon actions with effects (#204) |
| `find_cause` through a std error's fields (`stream.Error.File`) | |

## Design

**Flow.** `?` today leaves through `Flow::Return`, so a block cannot tell it from `return`. A new
`Flow::Leave(Value)` carries a `?` exit. Every place that ends a body (`body`, `closure_body`,
`run_test`, `constant`) treats it as `Return`; nothing else catches it.

**`defer` (IR `Stmt::Defer(Expr)`).** Lowering turns a `DeferStmt` into `Stmt::Defer` of its call,
the trailing `?` included, in place of the not-built node (RS-9). `Expr::Block` keeps the calls
its statements defer, in order, in a list made only when the first one is met. When the block
ends:
- by its end (after the tail is evaluated), `Return`, `Break` or `Continue`: the deferred calls
  run, last first, each evaluated then and there (RS-17), its value dropped (RS-18). Then the
  block yields its value or passes its flow on.
- by `Leave` (a `?`) or `Fail` (a trap, a failed check, a not-built stop): none runs.
- A deferred call that itself leaves (`Leave` from its `?`, a `return` in an argument, a trap)
  ends the walk: the calls deferred before it do not run, and its flow replaces the block's. So
  `defer out.finish()?` that gives `Err(e)` makes `Err(e)` the function's result, over a
  `return Ok(..)` in flight. This is the walk RS-13 and RS-17 check, so E0500 and the run time
  agree. Cancellation arrives as `Err(Cancelled)` through `?`: a `Leave`.
- A loop body is a block, so each iteration defers and runs its own.

**The running scope.** A resource's calls follow the scope the running code is in (DOC-SPEC 8,
"Scope": "a resource can be lent to an inner scope, and its calls then follow the inner scope").
`Interp::scope` is that scope: 0 for the test, and the child scope while a `within` or `isolate`
body runs, restored on every path. A file source or sink checks it (ST-6).

**Resources as values.** `Value::Res(u32)`, an index into `World::res: Vec<Option<Res>>`. The
checker makes resources linear, so one index is never live in two owners that both use it.
Finishing (`close`, `finish`) empties the slot; a use of an empty slot is an internal error. The
world, and so every slot, is replaced at each test's start.

```rust
enum Res { Reader(Reader), Writer(Writer), Memory(Memory) }
struct Reader { src: Src, buf: Vec<u8>, at: usize, size: usize, ended: bool }
struct Writer { sink: Sink, buf: Vec<u8>, size: usize }
enum Src  { File(FileIn), Memory(Memory), Reader(u32), Package { value: Value, fill: FuncId } }
enum Sink { File(FileOut), Writer(u32), Package { value: Value, drain: FuncId, finish: FuncId } }
// Src::File holds the content at `open`; Snk::File the canonical path, the path as written, and
// the staged bytes. Neither keeps a scope: they check the running one.
```

`boxed()` gives the same index back: at run time a boxed reader is the reader. A package
resource type is a record or sum `Value::Data` whose fields may hold `Value::Res`.

**Abandon (rules 2, 3, 5).** In the simulation every abandon action discards only what was not
committed, and none runs package code:
- a reader, a `Memory`: nothing to do;
- a writer: closes without flushing. Its buffer and its `File`'s staged bytes are dropped, and
  nothing reaches the file system, which only `finish` touches (ST-2);
- a package resource type: its resource fields, in reverse order, each by its own action.
  Since none of these runs code or touches the world, an unfinished slot is simply never read
  again and the order cannot be seen.

So the abandon action is the slot being left as it is, on every path: end of scope, `?`, a trap
(also inside `isolate`), cancellation, `break` and `continue`. No scope-exit machinery is
needed; the cases pin the observable half, that nothing is published, on each path. When an
abandon action that runs I/O arrives (a `sql.Tx` dropping its connection, a socket in #159),
that slice adds a release walk at frame exit; this note records the hook (ST-1).

**Natives.** A new `natives/stream.rs`; `Fs.open` and `Fs.create` join `natives/fs.rs`.
- `open` resolves the path under the view (SM-9), reads the file (`NotFound`, `Denied`,
  `Failed("is a directory")`), and makes a reader over a snapshot of its content, in the
  `Fs`'s scope.
- `create` checks at once what `write_bytes` checks (a writable view, a parent directory, not a
  directory) and makes a writer; it does not touch the file (ST-2).
- Reading refills the buffer from the source only when it is empty (§13), asking the source for
  `size` bytes (ST-3); `peek` is the exception (ST-10, ruling #202). A `File` source checks
  `World::blocked(i.scope)` at each fill, and a `File` sink at each drain and at `finish`, so a
  stream in a cancelled scope gives `Err(Cancelled)` (ST-6).
- No buffer is sized from a count: allocation follows the data (ST-16). `finish` publishes the staged bytes as `write_bytes` does: an `fs.Error` there is
  `stream.Error.File(cause:)`.
- Errors are `stream.Error` values built by `std_value`; `Cancelled` stays bare.

**Package streams.** Dispatch is chosen at lowering (design 034). At a call of `Reader.over`,
`Reader.sized` or `Writer.over` whose type argument is a package type, lowering resolves
`stream.Source.fill`, or `stream.Sink.drain` and `finish`, for it with `mono::resolve` and puts
the functions on the call: `Expr::Std` gains `stream: Option<ir::StreamImpl>`, set by the
evaluator into `Interp::stream` around the native as `ord` and `codec` are. With a std type
argument (`Memory`, `Reader<..>`, `Writer<..>`) it is `None`: the native sees the value's
variant. The native stores the function with the value in the slot.

Calling a package `fill(mut self, buffer: mut Bytes; max)` needs the final values of its `mut`
parameters, which `call` today writes only to places. A new `Interp::call_out(func, args)`
returns the result and each parameter's final value; `call` uses it. The native takes the
`Src` out of the slot before the call and puts it back after, on every path, so a package
`fill` that reads its own inner reader (a native on another slot) borrows nothing twice.

## Errors and recovery

No diagnostics. A native never panics. A fault in simulated I/O is a value; the traps are the
package's own (a package `fill` that traps traps the read). A package `fill` that breaks its
contract is a `stream.Error.Failed` value, not a trap (ST-5).

## Spec gaps (decisions ST-1 to ST-19)

The rows are in `docs/decisions.md`, "Stream runtime". In short:
- ST-1 abandon is leaving the slot alone, sound because of ST-2 and because a resource type holds
  no capability; #204 brings a release walk when an abandon action has an effect.
- ST-2 a file writer touches the file system only at `finish`; supersedes SM-10's "create empties
  at once".
- ST-3 to ST-12 and ST-16 the reader's and writer's arithmetic, each pinned.
- ST-10 is a spec defect (W-2): `peek` must refill a buffer that is not empty. Ruling #202.
- ST-13 SM-10's view rules, moved to `create` and `open`.
- ST-14 a deferred call that leaves ends its block's walk only; the checker ends the whole walk
  and is stricter (#203).
- ST-15 stream makers as values are not built (#201).
- ST-17 a failed drain breaks the writer; ST-18 a cancellation passed on by `return` runs the deferred calls; ST-19 refinement arguments out of range stop as not built (#106). All three came from code review.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `test/0024-streams` | accepts | every `Reader` and `Writer` member over `stream.memory` and files; `sized`; a reader over a reader, a writer over a writer; `boxed`; `fill`/`drain` through impl lines; §10's `copy_file` and `save`; `find_cause` back to `fs.Error`; ST-3, ST-4, ST-7 to ST-12 |
| `test/0025-defer` | accepts | reverse order (seen through `log`); at end, `return`, `break`, `continue`, per iteration, in an inner block; a tail evaluated before the calls; arguments evaluated at exit (RS-17); not on `?`, a trap (`isolate`) or cancellation (`within`); a deferred `Err` with `?` becoming the result over `return Ok` and skipping the earlier calls |
| `test/0026-own-streams` | accepts | a package `Source` (§13's decoder shape) and `Sink`, read and written through `Reader.over`/`Writer.over`; §10's `Upload requires finish` finished by a `take self` method and abandoned unpublished; a generic `Wrap<S>`; a package `fill`'s field changes kept between calls |
| `test/0018-sim-fs` (changed) | accepts | SM-10's rules back, on readers and writers (above), and ST-2 |
| `test/0021-sim-cancelled` (changed) | accepts | a reader and a writer made in a scope that is then cancelled; a reader lent into a cancelled `within` (ST-6) |
| `test/1018-stream-failures` | rejects | `read_exact` → `Ended` returned as the test's `Err`; `read_all` past `max`; `finish` over a directory; a deferred `finish()?` failing the test; a deferred check failing at the block's end; a package `fill` that traps; ST-5's broken `fill`; a broken writer and a refused `finish` (ST-17); a `Byte` out of range (ST-19) |
| `test/1016-select-not-built` (renamed) | rejects | `select`, `Clock.after` and `Receiver.recv` still not built; a stream maker as a value (ST-15). Its deferred check moved to `1018` (`a_deferred_check_fails`) |
| `test/1017-streams-not-built` | — | removed |
| unit tests | — | `std_natives` both ways; the reader's buffer arithmetic |

`Value::Res` never reaches `==`, `Show` or a codec: the checker keeps resources out of `Data`.

## Size

The design review proposed three PRs (`defer`; std streams; package streams). Kept as one: the
code was written when the review came back, the three share `Flow::Leave`, `World::res` and the
cases (`copy_file` and `save` need `defer` and streams; `Upload` needs package types and
`defer`'s abandon), and `1016`/`1017` retire together. The diff is about 1,000 lines of Rust
and 600 of cases.

## Review

- spec-reviewer (design, 7edb429): fix-then-ship. MAJORs folded in before review of code:
  - streams follow the running scope, not the scope of the `Fs` that made them (ST-6; `0021`'s
    lent reader);
  - a deferred `return` runs the outer blocks' calls; the stricter checker is #203 (ST-14);
  - `peek` against "only when empty" is a ruling, #202 (ST-10);
  - ST-3 pinned through a package source and sink that report each `max` and drain (`0026`);
  - ST-13 records SM-10's moved view rules;
  - the largest counts allocate by the data (ST-16, `the_largest_counts`).
  MINORs folded in: `break`/`continue` in a deferred call, ST-5's open cases and why it is a
  value, ST-2's pins and the backend's rename, a character split across refills, the not-UTF-8
  case in `1018`, the release walk (#204), `shielded` in the scope table. Not taken: the split
  (above).

- spec-reviewer (review, 058e7ed): fix-then-ship. 2 MAJOR fixed in the fix pass: a failed drain no
  longer drops buffered bytes (ST-17, `a_broken_writer_stays_broken`, `a_cancelled_flush_is_not_dropped`);
  ST-15 is pinned (`1016`, `a_stream_maker_as_a_value`). MINORs fixed: writers abandoned by a trap
  and by cancellation, a cancellation passed on by `return` (ST-18), ST-5's empty buffer, sink
  `drain`/`finish` errors, the `1017` pins in SL-34 and SM-10, this note's `1016` row.
- rust-reviewer (review, 058e7ed): fix-then-ship. 2 MAJOR fixed: `call_out` collects final values
  only for `mut` parameters; `block` no longer builds a closure per block. MINORs fixed: a `Byte`
  delimiter and a `Positive` count out of range stop as not built (ST-19), `close` closes an inner
  reader, `read_into`/`fill` and `write`/`drain` share one native, the uncovered branches have
  cases (`a_source_that_fails`, `a_sink_that_refuses_to_finish`). Deferred: the package call
  helper and the `cause_body` arms (#205). No second round: the fix pass changed no design.
