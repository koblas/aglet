# 749: the remaining reader members under `agl build`

**Implements:** DOC-SPEC 13 "Streams" (reader side). **Decisions:** ST-1, ST-3, ST-4, ST-5,
ST-8 to ST-11, ST-16, ST-20, BK-4, BK-35, BK-49; new ST-21 to ST-27, BK-51. **Status:** built

## Scope

Builds, matching `agl run` (BK-35), over `Memory`, package sources and readers:

- `Reader.peek`, `read_exact`, `read_until`, `read_all`, `read_into`, `boxed`.
- A `Reader` used as a source: `Reader.over(take r)` and `Reader.sized(take r; buffer)` where
  `r: Reader<_>`, nested to any depth, and generic code over `S: Source` instantiated with
  `S = Reader<_>`.
- `Reader.fill` and `Memory.fill` called directly (the `Source` member; one entry with
  `read_into` in `agl run`, `natives/stream.rs:742`).

Generic code that takes a `Reader<S>` builds. Generic code that calls `fill` on a bare `S`
stays refused in both modes (#149), and one that takes a bare `S` by `take` is rejected by
`check` (E0422, FL-5, SL-29).

Split out, each with a `deferred` issue opened by this slice:

- **Writers** (#757): `Writer.over`, `write`, `write_string`, `flush`, `finish`, `Writer.boxed`,
  package `Sink`s (drain/finish thunks), `copy_to` (needs a writer), ST-17's broken writer. A new
  runtime type, two thunks and a resource value type: as large as design 743 by itself. A new
  `build-skip` case pins the refusal.
- **Stream makers as values** (#758): every maker takes its source by `take`, and `agl build`
  compiles no function value with a `mut` or `take` parameter (`closure.rs:131`, case
  `agl-run/0131-build-mut-fn-param-not-built`). That is a closure-ABI change for all functions,
  not a stream one. `agl-run/0121-build-stream-maker-value-not-built` stays in `build-skip`, its
  reason pointing at the new issue.
- **BK-49** stays a recorded shortfall: package fills stay indirect. A new decision row points it
  at a new issue (#759, monomorphized fill); the old row is left as it is (union merge).

File and net sources stay with #736.

## Design

**Runtime (`crates/agl-rt/src/stream.rs`).** Same return codes as design 743 (`0` None, `1` Some,
`2` source error in `err`, `3` contract, `4` not UTF-8, `5` trap pending) plus `6` = `Ended`
(ST-11) and `7` = `Failed("more than <max> bytes")` (ST-9; the emitter builds the reason from
the `max` it passed, so the runtime carries no text).

- A reader over a reader: `agl_rt_reader_reader(inner, size)` marks the outer reader `nested`,
  its source the inner reader, owned. Its refill is `agl_rt_reader_read(inner, max, …)`, whose
  codes (2, 3, 5) pass through unchanged. Closing or dropping the outer reader closes/drops the
  inner one (ST-1), and so on down.
- `read_into`, `Reader.fill` (ST-4) reuse `agl_rt_reader_read` (buffered bytes first, else one
  refill, or `max` directly when `max >= size` and the buffer is empty, ST-3); the emitter
  replaces the `mut` buffer on `Some`, empties it on `None` and leaves it on `Err`.
  `agl_rt_memory_fill` serves `Memory.fill` likewise.
- **Top-up** (shared by `peek` and `read_exact`, as `agl run`'s `top_up`): while the buffer holds
  fewer than `count` bytes, ask the source for `size.max(count - have)` (ST-24) and append. Each
  top-up call gathers the unread bytes and each fill into one **fresh** buffer, installed once
  when it stops (no copy per fill, so small fills stay linear): `read` hands out views sharing the
  buffer's storage (`stream.rs:83`), so compacting or growing it in place would change a `Bytes`
  the program holds. The reader keeps **no end flag**: after `None` the next call asks the source
  again, as `agl run` does (ST-24).
- `peek(count)`: top-up, then a copy of up to `count` bytes; consumes none (ST-10). On a source
  error the bytes already topped up stay buffered (ST-22).
- `read_exact(count)`: top-up; short → code 6, the gathered bytes consumed (ST-11).
- `read_until(delim, max)`: ST-8; the delimiter kept; `delim` is a `Byte` (0..=255, checked). A
  refill error mid-gather drops the bytes gathered, as ST-20 for `read_line` (ST-21).
- `read_all(max)`: buffer-size chunks to the end (ST-3); once the total passes `max` → code 7,
  the chunks read so far consumed and the rest left (ST-23: `sized(3)` over `abcdefg`,
  `read_all(max: 4)` fails and leaves `g`).
- `read_into`/`fill`: on `Err` the `mut` buffer is left untouched, as `into_buffer`.
- Allocation follows the data (ST-16): no `with_capacity(count|max|size)`; a `count` of `Int` max
  over a 3-byte source gives `Ended` without aborting.
- Where `agl run`'s edge behaviour (what is consumed on an error, what a failed refill mid-`peek`
  leaves) is not in a decision row, the runtime copies `natives/stream.rs` and a case pins it.

**Emitter (`crates/agl-llvm/src/emit/stream.rs`).** `stream_member` gains arms for the members
above, each mapping codes to the member's `Result` as `reader_read` does; `Err(stream.Ended)` is
built with the std sum's constructor like `failed`. `reader_over`'s third arm takes a source of
type `Reader<_>` (the `(t, _)` refusal stays for every other std source). `boxed` returns its
argument unchanged: every package fill is already one indirect call per refill (BK-49), so
`Reader<Boxed>` and `Reader<S>` share one representation, `ValTy::Reader`, and its drop. No
member is a switch point; `switches()` in `task.rs` is unchanged (BK-35, ST-6).

## Errors and recovery

No diagnostics. Anything still not built is refused by BK-4 before output, status 2: writers
(`Writer.*`), makers as values, std sources other than `Memory` and `Reader`.

## Spec gaps

ST-8 to ST-11 and ST-16 fix the members. Seven edges have no row; each takes `agl run`'s
behaviour (BK-35 needs the build to match it) and is pinned:

- **ST-21:** `read_until` whose refill fails mid-gather gives the error and drops the bytes
  gathered; the next call starts fresh (as ST-20). Pinned by 0141.
- **ST-22:** a `peek` whose top-up fails gives the error and keeps the bytes already topped up
  buffered; the next `read` gives them. Pinned by 0141.
- **ST-23:** `read_all(max)` past `max` consumes the chunks it read; the rest stays. Pinned by 0141.
- **ST-24:** a top-up (`peek`, `read_exact`) asks for `max(size, count - buffered)`; no end is
  remembered, so after `None` the next call asks again. Pinned by 0119.
- **ST-25:** a `read_exact` whose top-up fails gives the error and keeps the bytes topped up
  buffered, as ST-22. Pinned by 0146.
- **ST-26:** a `read_all` whose refill fails gives the error; the chunks read so far are consumed
  and lost, as ST-23. Pinned by 0146.
- **ST-27:** `read_into` and `fill` leave the `mut` buffer as it was on `Err`. Pinned by 0142.
- **Trace sites:** six new site kinds (`peek`, `read_exact`, `read_until`, `read_all`,
  `read_into`, `fill`) so a return trace names the member as `agl run` does (AR-2).
- **BK-51 (re-points BK-49):** package fills stay indirect, `boxed` is the identity;
  output, status and trace unchanged. Tracked by #759.

## Conformance plan

All `agl-run`; expected files blessed from `agl run`, so `agl build` must match them byte for byte.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `0119-build-stream-peek` (renamed from `-not-built`, leaves `build-skip`) | accepts | issue example; `peek` over `sized(buffer: 2)` growing past the buffer, then `read` gives the same bytes (ST-10); a value read before a growing `peek` keeps its bytes; short `peek` at the end; a package source that writes the last digit of `max` (`peek(5)`, `read_exact(7)` give `54322`/`5432222`) and resumes after `None` (ST-24) |
| `0120-build-stream-reader-over-reader` (renamed, leaves `build-skip`) | accepts | `Reader.over(take sized(…))`, three deep; `read_line` across inner refills; `close` of the outer closes the inner (ST-1) |
| `0141-build-stream-read-exact-until-all` | accepts | `read_exact` ok and short → `Ended`, bytes consumed (ST-11); `read_until` delimiter / `max` / rest / `None` (ST-8); `read_all` ok and past `max` → `Failed("more than 4 bytes")` (ST-9), then what is left (ST-23); a package source failing mid-`read_until` (ST-21) and mid-`peek` (ST-22), then what the next read gives |
| `0142-build-stream-read-into-fill` | accepts | `read_into` replaces the buffer's contents, `None` empties it (ST-4); `Reader.fill` and `Memory.fill` called directly; `read_into(max >= size)` with the buffer empty asks the source for `max` (ST-3); on `Err` the buffer is untouched |
| `0143-build-stream-boxed-and-generic` | accepts | `boxed()` of a memory and a package reader stored in a package resource's field and read; `count_lines<S: Source>` with `S = Reader<Memory>` |
| `0144-build-stream-largest-counts` | accepts | `peek`, `read_exact`, `read_until`, `read_all`, `read_into` with `Int` max and `sized(buffer: Int max)` over a 3-byte source (ST-16) |
| `1100-build-stream-inner-source-fails` | accepts (status 1) | a package `fill` failing under a reader over a reader reaches `main`'s `?` through `peek` (code 2 passes through) |
| `1101-build-stream-inner-contract` | accepts | a package `fill` giving `Some` with an empty buffer under a reader over a reader → `Failed("fill broke its contract")` through `peek` (code 3, ST-5) |
| `1102-build-stream-inner-fill-traps` | accepts (trap) | a package `fill` trapping under a reader over a reader, through `read_exact`: status 101, same report (code 5) |
| `0145-build-stream-writer-not-built` | rejects (`build-skip`) | `Writer.over` over a package sink stays refused (BK-4) until #757 |
| `0121-build-stream-maker-value-not-built` | rejects (`build-skip`, reason re-pointed) | makers as values wait for function values with `take` parameters (#758) |

## Review

- spec-reviewer (design, draft): fix-then-ship — 5 MAJOR (no end flag, top-up `max`, three
  unrecorded edges as ST-21 to ST-23, fresh buffer per top-up, codes 3 and 5 through a reader
  over a reader) and 3 MINOR (largest `sized`/`read_into`, `read_into` direct and on `Err`, bare
  generic `S.fill` stays refused) fixed in the note and cases before build.
- spec-reviewer (review, 5f0f44ab): fix-then-ship — 2 MAJOR (0141 could not tell ST-21/ST-22
  from their opposites; `read_exact`/`read_all` error edges unrecorded, now ST-25/ST-26 with
  0146) and 2 MINOR (trace labels pinned by 1104 to 1107; note brought in line with the code)
  fixed in cc81120b, cb2ea387 and f006bd1d.
- rust-reviewer (review, 5f0f44ab): fix-then-ship — 1 MAJOR (quadratic top-up, now one gather
  per call) and 3 MINOR (`Gathered` duplication, `read_until` unit test, note) fixed in the same
  commits.

## Seen, not filed

- Nested readers refill and drop by recursion, one frame a level: about a million
  `Reader.over(take r)` would overflow the stack.
- A package `fill`'s own `Err(…)` site is missing from the return trace, in both modes
  (pre-existing).
- A package source holding a bare generic `S` and calling `self.inner.fill(...)` is refused by
  `agl run` too (#149).
