# 759: Call a package stream fill directly in compiled readers

**Implements:** DOC-SPEC 13, "Streams" ("compiled for each source, with no indirect call";
`boxed()` "hides the source type behind one indirect call for each refill"). **Amends:** BK-49,
BK-51, BK-52. **Status:** built

## Scope

Under `agl build`, a reader whose source type is known calls its package `fill` directly, generic
code included. Only a `Reader<Boxed>` keeps one indirect call per refill. Output, status and trace
stay those of `agl run`. Writers (`drain`, `finish`) keep their thunk pointers; they move to a new
`deferred` issue, and BK-52 is re-pointed there.

## Design

Lowering already makes one instance per set of type arguments (`agl-check` `lower/mono.rs`), so
every reader member call sits where `S` is concrete. The indirect call is in `agl-rt`
`src_fill`, which calls the thunk pointer the reader holds. It moves out of the runtime into the
emitted code by a step protocol. The buffer and line logic stays in `agl-rt`, so the ST-* rules
keep one implementation.

**Lowering (`agl-check` `lower/body.rs`, `std_stream`).** For every `Reader` member that can refill
(`read`, `read_line`, `peek`, `read_exact`, `read_until`, `read_all`, `read_into`, `Reader.fill`,
`copy_to`, `boxed`, and the group pump of `g.lines`/`g.chunks` over a reader), `stream` is the
`StreamImpl::Source` of the reader's *innermost* source: `Reader<Reader<…<S>>>` unwrapped to `S`.
`None` when that is any std source (`Def::Std`, `Boxed` included). Lowering cannot reach a package `S` without a `fill`.

**Runtime (`agl-rt` `stream.rs`).**
- `agl_rt_reader_package(b, drop, size)` no longer takes a thunk. A package reader without a
  thunk is *stepped*: when `src_fill` needs its source, it records `want = max` on that reader and
  returns a new code `NEED` (16), outside every code a reader member, `copy_to` or a writer
  returns (`KEPT` is 8). `NEED` passes up through nested readers unchanged.
- `agl_rt_reader_needy(r, &max) -> ptr` walks `r`'s nested chain to the stepped reader that asked
  and gives its box value (`box + 8`) and the `max` it wants.
- `agl_rt_reader_supply(r, n, out)` hands the thunk's return `n` and buffer to that reader. Its
  next `src_fill` takes the supplied result as if the thunk had just returned it: the same
  `FILL_*` decoding and the same ST-5 contract check.
- Each member that loops over refills (`read_line`'s `Gathered`, `top_up`'s accumulator,
  `read_until`, `read_all`, `copy_to`'s count) saves its local progress on the reader before it
  returns `NEED`, and restores it on re-entry. Re-entry replays nothing: the sequence of fill
  requests (each `max`) and the bytes and codes each member sees are the same as the
  self-driving path's. One member runs on a reader at a time (`mut self`), so one saved slot
  per reader is enough. That holds because nothing between a member's entry and its `NEED` is a
  switch point: a package `fill` runs in the driver, and no std source is stepped (ST-6). The BK
  row records this premise; a stepped std source (file, net) later would need the state in a
  driver-owned slot instead.
- `agl_rt_reader_boxed(r, thunk)` sets the thunk on the innermost package reader of `r`'s chain.
  A reader with a thunk is self-driving, as today: `src_fill` calls it through the pointer. That
  is the one indirect call per refill DOC-SPEC 13 allows `boxed()`.

**Emitter (`agl-llvm` `emit/stream.rs`).**
- `stream_member` and `stream_into` (`read_into`, `Reader.fill`, `emit.rs`) take the `stream`
  lowering gives for each member. In generic code it comes from the instance's type argument
  (`fn f<S>(r: Reader<S>)`). A type parameter cannot stand for a reader itself: the checker
  refuses `T = Reader<Pkg>` (`resource-storage-forbidden`). With `Some(Source{fill})` it wraps the runtime call in a driver loop: call the member; on `NEED`, call `agl_rt_reader_needy`,
  then `call i64 @h<fill thunk>(…)` **directly** (the existing `Helper::Fill` body, which calls
  `@f<fill>` directly), then `agl_rt_reader_supply`, and go round. The member's `err` slot and
  `site` are the ones passed to the thunk, so the `ERR` and `TRAP` paths are unchanged.
- With `None`, the call is emitted as today. A stepped reader is never reached there: only a
  std source, a self-driving `Boxed` chain, or no source at all. Every code switch over a reader
  call (`reader_read`, `stream_into`, the pump, `copy_to`) gets an explicit `NEED` arm that
  traps as an internal error, never the switch default.
- `Reader.boxed` with `Some(fill)` calls `agl_rt_reader_boxed(r, @h<thunk>)`, then is one more
  owner as today. `Reader<Boxed>` still shares `Reader<S>`'s form (BK-51).
- The pump helper (`pump_body`) is keyed by the source's fill too, and drives the same loop.

## Errors and recovery

No diagnostic changes. Lowering refuses (BK-4) a refilling member whose innermost source is a
package type but has no `fill` resolved. A `NEED` that reaches a call without a driver traps as an
internal error; it is never read as a result. The runtime never
panics on `NEED` with nothing supplied: `src_fill` asks again.

## Spec gaps

- **Where the indirect call may remain.** DOC-SPEC 13 allows one for `boxed()`. The reading:
  every reader whose innermost source type is a package type calls `fill` directly at each refill.
  A `Reader<Boxed>`, and any reader nested over one, makes one indirect call per refill. A
  `Memory` source has no call. The new BK row amends BK-49 and BK-51 to say so.
- **Writers.** DOC-SPEC 13's "no indirect call" covers sinks too ("a stream is anything that
  implements Source or Sink"). Writers stay a shortfall, as BK-52 records, now tracked by #780.

## Conformance plan

Output cannot show a call is direct. The proof is a unit test in `agl-llvm`: the emitted IR of a
reader over a package source, generic and nested, has a direct `call i64 @h…` and takes no fill
thunk's address. A `boxed()` reader's IR passes the thunk to `agl_rt_reader_boxed`. A runtime
unit test in `agl-rt` runs each refilling member over one scripted fill both ways (self-driving,
and stepped with a Rust driver loop). It checks the same outputs, codes and `max` sequence.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0117-build-stream-generic` | accepts | generic `count_lines` over package, nested, memory |
| `agl-run/0143-build-stream-boxed-and-generic` | accepts | boxed beside generic |
| `agl-run/0200-build-stream-direct-fill-members` (new) | accepts | every refilling member, `g.lines`, `g.chunks` and `copy_to` over a nested package reader in generic fns, each `max` printed; a nested reader `boxed()` after a `peek` left bytes unread |
| `agl-run/1170-build-stream-direct-fill-fails-mid-line` (new) | rejects | a package `fill` error mid-line in a nested generic reader: ST-20 through the step path |
| `agl-run/1090`, `1094`, `1102`, `1104`–`1107`, `1092`, `1093`, `1096`, `1098`, `1101`, `1111`, `1117` (existing) | rejects | trap, error, contract, pump and `copy_to` paths through the step loop |
| `agl-run/0111`, `0113`, `0119`, `0120`, `0126`, `0148`, `0150`, `0153` (existing) | accepts | other package sources, makers, peek, `copy_to` (KEPT vs NEED) |

## Seen, not filed

- Reader members take `self` in DOC-SPEC 13 yet change the reader, so `agl check` lets two
  tasks share one; no wrong result shown with `check` alone.

## Review

- spec-reviewer (design): fix-then-ship — 2 MAJOR (NEED vs KEPT code, `stream_into` without a stream) and 3 MINOR fixed in the note and case 0200
- spec-reviewer (review, 636121dc): ship — 2 MINOR (boxed trap case, IR proof of pump and `copy_to`) fixed in 331d191c
- rust-reviewer (review, 636121dc): fix-then-ship — 2 MAJOR (drop arms untested, stepped `top_up` linearity) and 3 MINOR fixed in 331d191c
