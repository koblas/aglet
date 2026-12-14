# 743: stream readers over memory and package sources under `agl build`

**Implements:** DOC-SPEC 13 "Streams" (rev841 lines 1754-1806), DOC-SPEC 10 rules 3, 5 and 7 for
`Reader` and `Memory`; DOC-SPEC 15 Trap row for a trap inside a package `fill`. Decisions ST-1,
ST-3, ST-4, ST-5, ST-7, ST-16, ST-20 (new), BK-4, BK-16, BK-35, BK-49 (new). **Pitfalls:** IMP-12 (`?` abandons), IMP-21 (trap
unwinding). **Status:** built

## Scope

`agl build` compiles, with output and status equal to `agl run`:

- `stream.memory(data)` and a `Memory` value (abandon only);
- `stream.Reader.over(source: take S)` and `Reader.sized(source: take S; buffer:)` for `S` =
  `Memory` or a package type with `impl stream.Source` (`Expr::Std.stream =
  Some(StreamImpl::Source { fill })`). Lowering gives `stream: None` for every std source
  (`agl-check/src/lower/body.rs:1631`), so the emitter tells them apart by the call's type
  argument: `S` = `stream.Memory` is the memory path; any other std `S` (`Reader<…>`, `Boxed`,
  a file) is refused, never read as a `Memory`;
- `Reader.read(max:)` (also what #744's `chunks` is, TK-21), `Reader.read_line()`,
  `Reader.close()`, and the abandon of a reader at scope end, on `?`, on a trap (ST-1);
- a `Reader<…>` field of a package resource type (`test/0026-own-streams`'s `Upper`), and a
  reader moved into a `group`/`spawn` literal (design 729), which #744 needs.

Built with it, because the cases need them: assigning a record field (`Stmt::Assign` with fields,
BK-30; not through a boxed field), a constructor pattern on a union when one member has the
variant (`Err(stream.Failed(r))`), `bytes.from_hex`, and `Show` of a std error with fields by
`render` (SM-6).

Still refused with BK-4's "not compiled yet" (#749):
`read_into`, `read_exact`, `read_until`, `read_all`, `peek`, `copy_to`, `boxed`, `Writer` and
`Sink`, a `Reader` (or any std source but `Memory`) used as a source, `Reader.fill`, `Memory.fill` called directly, stream makers as function
values (ST-15). File and net sources stay with #736.

## Design

**Runtime (`crates/agl-rt/src/stream.rs`, new).** The buffer and line logic lives in the runtime,
not in emitted IR, like a package `cmp` in `list.rs`.

- `Memory { data: Str, pos: usize }`, counted storage; `agl_rt_memory_drop` abandons it.
- `Reader { buf: Vec<u8>, at: usize, size: usize, src: Src }` where
  `Src = Memory(*Memory) | Package(box)`, the package source in a counted box `{count, value}`
  whose drop is its type's `BoxDrop`, with the thunk `FillFn = extern "C" fn(value, out: *mut
  Str, max: i64, err, site: i32) -> i64`; `site` lets the thunk push the member's frame for a
  trap report.
- `agl_rt_reader_memory`/`agl_rt_reader_package(src, size)`, `agl_rt_reader_read(r, max, out,
  err, site) -> i32`, `agl_rt_reader_read_line(r, out, err, site) -> i32`; `agl_rt_reader_close`
  abandons the source and frees the buffer in place, `agl_rt_reader_drop` frees the reader (close and abandon
  are the same: ST-1, a reader holds nothing unsent).
- Return codes: `0` = `Ok(None)`, `1` = `Ok(Some(_))` in `out`, `2` = the source's own error value
  in `err` (moved, not copied), `3` = `Failed("fill broke its contract")` (ST-5), `4` =
  `Failed("not UTF-8 text")` (ST-7), `5` = a trap is pending.
- Refill as the interpreter's `Reader` (`natives/stream.rs:366`): ask for `size` only when the
  buffer is empty; a `read` with `max >= size` and the buffer empty asks for `max` directly
  (ST-3); the source's bytes replace the buffer (ST-4); `Some` with an empty buffer or more than
  `max` bytes is code 3 (ST-5). `read_line` splits as ST-7: strips `\n`/`\r\n`, a last line with
  no newline is a line, the line is consumed even when not UTF-8. Allocation follows the data
  (ST-16).

**Fill thunk (emitted, `crates/agl-llvm/src/emit/stream.rs`, new).** One per package source type,
made at `Reader.over` from `StreamImpl::Source { fill }`. It calls the package `fill` with the
buffer slot and `max`, then decodes its `Result<Option<Positive>, Error | Cancelled>`: `Ok(None)`
→ `-1`, `Ok(Some(_))` → the buffer's length (the bytes are the buffer's, ST-5), `Err(e)` → stores
`e` at `err`, `-2`. Its landing pad catches a trap, calls `agl_rt_set_pending`, returns `-3`; the
runtime returns code 5 at once and the compiled caller raises again (design 712, the `cmp`
thunk). Generic code over `S` gets the thunk as data, not a monomorphized loop (BK row below).

**Members (`emit/stream.rs`, routed from `std_on` on owners `stream`, `Reader`, `Memory`).** Each
call maps the runtime code to the member's `Result` value: `Ok(Some(Bytes|String))`, `Ok(None)`,
`Err(e)` for code 2, `Err(stream.Failed(reason))` for 3 and 4 built with the std sum's
constructor as `error_ty` builds `Cancelled`. A value of `Reader` or `Memory` is one pointer; its
abandon action (used by frame ends, `?` exits, landing pads, design 729's `EnvDrop` when
`taken == 0`, and a package resource's field walk) calls `agl_rt_reader_drop`/`agl_rt_memory_drop`,
which abandons a package source through its own abandon action. No member here is a switch point:
`agl run` checks the scope only at a file source's refill (ST-6, `natives/stream.rs:301`), so
`switches()` in `task.rs` is unchanged and #744's traces stay aligned.

## Errors and recovery

No diagnostics. A refused member gives BK-4's `agl: file:l:c: \`Reader.peek\` is not compiled yet`,
status 2, nothing written. A trap in a package `fill` gives `agl run`'s report and status 101.

## Spec gaps

- **ST-20 (new): a refill that fails mid-line.** `read_line` gives the source's error and drops the
  bytes it had gathered for that line; the next call starts a new line (`agl run`,
  `natives/stream.rs` `until`). The runtime does the same.

Not a gap, a shortfall in BK-16's style:

- **BK-49 (new): a package refill is an indirect call.** DOC-SPEC 13 says stream code is "compiled
  for each source, with no indirect call". Not yet: every package `fill` (generic or not) is
  called through the thunk pointer the reader holds; a `Memory` reader has none. Output, status and
  trace are unchanged. Listed in #749.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0109-build-stream-memory-lines` | accepts | issue example; `read_line` over `\n`, `\r\n`, last line with no newline, `None` at end (ST-7); `close` |
| `agl-run/0110-build-stream-memory-read` | accepts | `read(max)` chunks, `sized`, `None` at end (ST-3, ST-4) |
| `agl-run/0111-build-stream-package-fill` | accepts | a package `fill` that prints each `max` asked: 8192, `sized`, `read(max >= size)` asks `max` (ST-3); a package source over a `Reader<Memory>` field (`Upper`) |
| `agl-run/1094-build-stream-fill-fails` | accepts | a package `fill` returning `Err(stream.Failed("disk"))` reaches `main`'s `?`: same stderr and status (issue done-when) |
| `agl-run/0113-build-stream-contract-and-utf8` | accepts | `Some` with an empty buffer, or longer than `max`, → `Failed("fill broke its contract")` (ST-5); `Some(n)` other than the length gives the buffer; `None` drops what it wrote; `fill` gets an empty buffer (ST-4); a line that is not UTF-8 → `Failed("not UTF-8 text")`, then the next line reads (ST-7) |
| `agl-run/0114-build-stream-reader-in-task` | accepts | a reader moved into a `spawn` literal, read and closed there; one lent to a `group` literal (design 729) |
| `agl-run/0115-build-stream-line-across-refills` | accepts | a line over many refills of `sized(buffer: 2)`, a character and `\r\n` split across them (ST-7); `sized` and `read(max)` at `Int` max read a short source (ST-16) |
| `agl-run/0116-build-stream-fails-mid-line` | accepts | ST-20; a `fill` sees an empty buffer (ST-4) |
| `agl-run/0117-build-stream-generic` | accepts | DOC-SPEC 13's `count_lines<S>` over `Memory` and a package source; a generic `Wrap<S>` holding `Reader<S>` (BK-49) |
| `agl-run/1090-build-stream-fill-traps` | accepts (trap) | a trap inside a package `fill` under `read_line`: status 101, same report |
| `agl-run/0119-build-stream-peek-not-built` | rejects (`build-skip`) | a deferred member stays refused under BK-4 |
| `agl-run/0120-build-stream-reader-over-reader-not-built` | rejects (`build-skip`) | a std source other than `Memory` is refused, not miscompiled |
| `agl-run/0121-build-stream-maker-value-not-built` | rejects (`build-skip`) | a maker as a value (ST-15, `Expr::StdFunc`) stays refused |
| `agl-run/1091-build-stream-fill-cancelled` | accepts (status 1) | a package `fill`'s `Err(Cancelled)` through `main`'s `?` shows `cancelled` (SM-6) |
| `agl-run/0112-build-bytes-from-hex-none` | accepts | `bytes.from_hex`: `None` for odd length and a bad digit, `Some` for `""` |
| `agl-run/0118-build-field-assign-counted` | accepts | assigning a counted field through a local and a `mut` parameter (BK-30) |
| `agl-run/0122-build-assign-boxed-field-not-built` | rejects (`build-skip`) | assigning through a boxed field stays refused (BK-12, BK-30) |
| `agl-run/0123-build-union-variant-pattern-not-built` | rejects (`build-skip`) | a union constructor pattern whose name two members carry stays refused (#750) |

## Review

- spec-reviewer (design, draft): fix-then-ship — 5 MAJOR (std source other than `Memory`, line
  across refills and largest counts, ST-4/ST-5 edges, ST-20, BK-49 pin) and 2 MINOR fixed in the
  note and cases before build.
- spec-reviewer (review, 8c868d53): fix-then-ship — 5 MAJOR (`Cancelled` shown as `cancelled`,
  BK-30 record, refusal cases for a boxed field and a union pattern, `from_hex` `None`) fixed in
  98cf16f7 and 852535ef; interpreter pattern bug filed as #750.
- rust-reviewer (review, 8c868d53): ship — 3 MINOR (live-0 test, runtime code test, shared
  union helper) fixed in 852535ef.

## Seen, not filed

- `agl-run/0095-build-shielded-own-deadline` (real clock) flaked once under a loaded gate.
- A refused field assignment reports the function's start, not the assignment: `Place` has no
  location.
- Issue #743 cites DOC-SPEC 12 for streams; they are DOC-SPEC 13.
