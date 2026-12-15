# 757: Compile stream writers and `copy_to` with `agl build`

**Implements:** DOC-SPEC 13 ("Streams": `Sink`, `Writer`, `copy_to`, `boxed`). **Decisions:** ST-1,
ST-3, ST-12, ST-17, BK-4, BK-35, BK-49, BK-51. **Status:** reviewed

## Scope

`agl build` compiles, matching `agl run` byte for byte (BK-35): `Writer.over` over a package sink
or over another `Writer`; `write`, `write_string`, `drain` (the `Sink` member, same as `write`),
`flush`, `finish`, `Writer.boxed`; `Reader.copy_to` from any compiled reader into any compiled
writer; a boxed `Writer` as a field of a package sink; generic code over `K: Sink` taking a
`Writer<K>` with `K` a package sink (`K` itself a writer is rejected by the checker,
`resource-storage-forbidden`).

Rules not reachable here: ST-17's second sentence (a cancelled flush of a file writer) and ST-6
(switch points) concern std sinks only; ST-16 has no visible output and is followed, not pinned.

Left out: std sinks (file, net) cannot reach `Writer.over` under build, since their
capabilities are refused at the member call first (AR-6, `build-skip` rows 1006/1009, #736).
`Writer.over`'s refusal arm for any other sink is defensive and has no case of its own; BK-4 is
pinned by those rows. Makers as values stay #758 (0121); direct package calls stay #759.

## Design

**Runtime (`crates/agl-rt/src/stream.rs`).** A `Writer { count, buf: Vec<u8>, size, snk: Snk,
broken flag }` with the kept error stored inline after the struct in the same block (`over`
passes the error's size and its retain and release helpers), one pointer, laid out as the runtime `Reader` with its `count`
header first (so `retain`, `EnvDrop` and field walks treat it alike), behaving as the
interpreter's (`natives/stream.rs:53`, `:558-620`).

- `Snk = Package { box, box_drop, drain, finish } | Writer(owned *Writer)`. The package sink sits
  in a counted box `{count, value}` as a package source does (design 743).
- Thunks, emitted one per sink type from `StreamImpl::Sink { drain, finish }`, as the fill thunk:
  `DrainFn(value, data: *const Str, err, site) -> i64` and `FinishFn(value, err, site) -> i64`,
  `0` = `Ok(())`, `-2` = `Err` stored at `err`, `-3` = trap pending (landing pad,
  `agl_rt_set_pending`). `FinishFn` takes the payload: the box is freed without its drop.
- Codes: `0` ok; `2` the sink's error moved into `err` (only from `finish`'s own `FinishFn`, the
  writer then being gone); `3`, `5` as design 743 (from the reader in `copy_to`; `5` also a
  sink trap); `8` = the writer's kept error copied into `err`: the caller retains it, the writer
  keeps its own owner. A failed drain stores the error (the writer is broken, ST-17) and returns
  `8`; every later `write`, `drain`, `flush`, `finish` and `copy_to` into it returns `8` again.
  Through a writer over a writer, the inner writer's `8` is a failed drain for the outer one:
  the outer writer keeps its own owner of the error (retained), so both are broken and each
  drops its copy. A trap (`5`) breaks nothing: the program ends.
- `write` as `Writer::write` (ST-3): only if `buf + data > size` (strict), flush, then drain
  `data` directly when `data >= size`; otherwise append. So an exact 8,192-byte write into an
  empty buffer is buffered (ST-30). Every member checks `broken` first: a `flush` of a broken writer
  with an empty buffer still gives the kept error. `flush` drains the buffer when not empty. `finish` = flush
  (a failure gives `8` and abandons the writer), then the sink's finish (package: `FinishFn`;
  nested: the inner writer's finish), then empties the buffer; the writer itself goes with its last owner, as `Reader.close` (the receiver is still released by its count). A nested sink's drain is the inner
  writer's `write`.
- `agl_rt_copy_to(r, w, out *i64, err, site)`: loop `agl_rt_reader_read(r, BUFFER)`; `None` →
  `0` with the total; a reader code passes through; each chunk goes to `write`. As `agl run`, a
  chunk is read before the writer is asked, so a broken writer costs one chunk and an empty
  reader into a broken writer gives `Ok(0)` (ST-29). No flush, no finish (ST-12).
- Abandon (`agl_rt_writer_drop`): buffer and kept error dropped (the error's drop is a helper
  passed at `over`), the sink abandoned through `box_drop` or the inner writer's drop (ST-1).
- Allocation follows the data (ST-16).

**Emitter (`crates/agl-llvm/src/emit/stream.rs`).** `ValTy::Writer`, one pointer, drop
`agl_rt_writer_drop`, used wherever `ValTy::Reader`'s drop is (frame ends, `?` exits, landing
pads, `EnvDrop`, field walks). `stream_member` gains `Writer.over` (package or `Writer` sink;
anything else refused, never read as a package), the members above mapping codes to
`Result<(), stream.Error | Cancelled>` (`copy_to`: `Result<Natural, …>`) as `reader_read` does,
and `boxed` = identity plus one owner, as `Reader.boxed` (BK-51). New return-trace site kinds,
in both `SITE_LABELS` and `Site`: `write`, `write_string`, `drain`, `flush`, `finish`,
`copy_to` (`SITE_KINDS` 16 → 22). Each failing member call appends its own site to the error's
trace, as `agl run`'s `native` appends `SiteKind::Std`; a kept error is given with the trace it
had (none) plus this call's site (ST-28). No member is a switch point (BK-35, ST-6).

## Errors and recovery

No diagnostics. A writer over a sink not listed above keeps BK-4's "is not compiled yet", status 2.

## Spec gaps

- **ST-28** (new): a kept error's trace. A package sink's `Err(…)` site is not carried (the
  error is taken out of its `Result`, as for `fill`: `1107` shows only `fill` and `?`), so each
  giving of a kept error, the first included, starts its trace at that member call alone:
  `1108`'s `finish` shows `finish`, then `?`. Pinned by `1108`.
- **ST-29** (new): `copy_to` into a broken writer reads one chunk first, which is lost; from an
  empty reader it gives `Ok(0)`. `agl run`'s order, pinned by `1111`.
- **ST-30** (new): ST-3's "drains a write at least as large as the buffer directly" applies
  only when the write would pass the buffer (`buf + data > size`); an exact-size write into an
  empty buffer is buffered, as `agl run` does. Pinned by `0147`'s `Picky` sink, which refuses
  exactly 8,192 bytes: the write gives `ok`, the `flush` the refusal.
- **BK-52** (new): a package sink's `drain` and `finish` go through thunks, one indirect call per
  drain, as BK-49 for `fill` (#759 covers both); `Writer<Boxed>` shares `Writer<K>`'s form.

## Conformance plan

All `agl-run`, blessed from `agl run`. A sink makes its drains visible by naming them in a
`stream.Failed(reason)` from `finish` (or `drain`), which `main` prints.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0145-build-stream-writer` (renamed from `-not-built`, leaves `build-skip`) | accepts | issue example |
| `0147-build-stream-writer-buffering` | accepts | drain sizes for small writes and a write passing the 8,192 buffer (`8100,103`); an exact 8,192 write into an empty buffer is buffered (`8192,1`); a large write after a small one is drained directly (`10,9000,5`) (ST-3); an exact-size write gives `ok`, its `flush` the refusal (ST-30); `flush`, empty `flush` drains nothing; `write_string`; `Writer.drain`; writer over writer; a package sink holding a boxed writer; `put<K: Sink>(w: Writer<K>)` |
| `0148-build-stream-copy-to` | accepts | `copy_to` from a memory reader, a `sized` reader and a package reader; the count; nothing drained before `finish` (ST-12) |
| `0149-build-stream-writer-abandoned` | accepts | writers left on `?` exits run no sink code (ST-1): a writer over a writer buffered in both, a package sink holding a boxed writer, a broken writer after its kept error; each sink traps if drained or finished |
| `1108-build-stream-broken-writer` | accepts (status 1) | a writer over a broken writer breaks too, both keep the error; drain fails; later `write`, `flush`, `drain`, `copy_to`, `finish` give the same error (ST-17); `main`'s `?` shows `finish`, `?` (ST-28) |
| `1112-build-stream-flush-cancelled` | accepts (status 1) | a drain giving `Cancelled`; its first giving, through `flush`, traces `flush`, `?` (ST-28) |
| `1113-build-stream-kept-error-drain` | accepts (status 1) | kept error through `Writer.drain`: traces `drain` |
| `1114-build-stream-direct-drain-fails` | accepts (status 1) | a 9,000-byte write drained directly fails: traces `write` |
| `1115-build-stream-kept-error-write-string` | accepts (status 1) | kept error through `write_string`: traces `write_string` |
| `1116-build-stream-finish-traps` | accepts (trap) | a package `finish` trapping (`FinishFn` `-3`, payload already taken) |
| `1117-build-stream-copy-to-traps` | accepts (trap) | a package `drain` trapping inside `copy_to` through a writer over a writer |
| `1118-build-stream-nested-drain-traps` | accepts (trap) | a package `drain` trapping under a writer over a writer, a write drained directly at both levels |
| `1119-build-stream-nested-finish-flush-fails` | accepts (status 1) | added in build: `finish` of a healthy writer over a writer whose own flush fails there; the inner kept error outlives the inner writer until retained |
| `0150-build-stream-copy-to-contract` | accepts | added at code review: a package `fill` breaking its contract under `copy_to` gives `Failed("fill broke its contract")`, then `0` (ST-5 through `copy_to`) |
| `1120-build-stream-drain-call-limit` | accepts (trap) | added at code review: a `drain` thunk at `calls = 5` traps StackOverflow at `flush` |
| `1121-build-stream-finish-call-limit` | accepts (trap) | added at code review: a `finish` thunk at `calls = 5` traps StackOverflow at `finish` (the shallow branch releases the sink) |
| `1109-build-stream-sink-finish-fails` | accepts (status 1) | `finish` of a package sink fails, through a writer over a writer, to `main`'s `?` |
| `1110-build-stream-drain-traps` | accepts (trap) | a package `drain` trapping through `flush`: status 101, same report (code 5) |
| `1111-build-stream-copy-to-fails` | accepts (status 1) | a package source failing mid-`copy_to` (writer still usable, then finished); `copy_to` into a broken writer loses one chunk (`left 4` of `1;2;3;`), from an empty reader gives `Ok(0)` (ST-29); its last error's trace names `copy_to` |

## Review

- spec-reviewer (design, draft): fix-then-ship — 6 MAJOR (abandon unpinned, nested broken
  writer, site kinds unpinned, trap paths, generic `Writer<K>`, ST-3 exact-size) and 1 MINOR
  (rules left out unnamed), all fixed in the note and cases before build.
- spec-reviewer (review, 948040a5): fix-then-ship — 2 MAJOR (copy_to contract path and thunk
  call-limit path unpinned: cases 0150, 1120, 1121 added) and 1 MINOR (record drift: note,
  ST-28 pins, ST-29 cross-reference) fixed in the fix pass.
- rust-reviewer (review, 948040a5): ship — 3 MINOR (thunk-code decode in three places, runtime
  code/`COPY_CHUNK` pins, no unit test of a failing sink `finish`) fixed in the fix pass.

## Seen, not filed
