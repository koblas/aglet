# 803: compile `std.json` and `http.json` with `agl build`

**Implements:** DOC-SPEC 13 "Time and JSON", DOC-SPEC 4 `Json` bound, DOC-SPEC 15 (BK-4, BK-35).
**Rows:** JS-1..JS-17, BK-63. **Status:** built

## Scope
`agl build` compiles `json.parse`, `json.encode<T>`, `json.decode<T>` and `http.json<T>` (direct
calls and std values, BK-63), printing what `agl run` prints, decode errors included (JS-8).
- Probe on `main` (4b6a8b9a): compiled `json.Value`, `json.Error` and
  `Result<json.Value, json.Error>` already lay out and print as `agl run` does, so the slice is the
  codec run only.
- **Not here:** package newtypes, which `agl build` refuses as types (#810); their codecs are
  pinned by `agl-run/0225-build-json-newtype`, on `build-skip` until #810.
  Decodes over `len` and `Float` refinements (BK-72) are pinned by
  `agl-run/0226-build-json-refined-text`, on `build-skip` until #814. The heap charge `agl run` makes before reading text (BK-24: no heap limit when
  compiled); codecs lowering marks `Unsupported` stay refused, as `agl run` fails them.

## Design
Reference: `crates/agl-interp/src/natives/json.rs` (`encode`, `decode`, `value_of`, `DecodeError`,
`whole`, `int_of`, `float_of`, `write_float`, `key_text`, `members`, `map`, `sorted`) and
`crates/agl-interp/src/jsontext.rs`. The codec table is `Program::codecs`; each call already
carries `codec: Option<CodecId>` (`Expr::Std`, `Helper::StdValue`).

**Runtime (`crates/agl-rt/src/json.rs`, new; pure Rust, no deps):** the text side, ported from
`jsontext.rs` and the pure parts of `natives/json.rs` with their unit tests copied, as 799 did.
- *Reader*: `agl_rt_json_read(text) -> doc | error text` builds the tree (`MAX_DEPTH` 1,000, JS-5
  duplicate members with line and column, JS-6 lone surrogate and BOM, scalar columns). The doc is
  an owned arena; nodes are indexes. Accessors: kind, bool, string, number text, array length and
  item, object member count, member by name, member name/value by position (text order).
- *Scalars*: `whole`/`int_of` (JS-7, exact, saturating exponent, range message with the type's
  name), `float_of` (`Float32` as `f32`, infinities an error, JS-4 special strings), the base64,
  RFC 3339 (SM-3's parser, already in `time.rs` if present) and `Duration` readers, all returning
  the interpreter's message text.
- *Writer*: an output buffer with `write_str` (escapes), `write_int`, `write_float` (JS-4, `Show`
  text), `write_raw` for punctuation and keys, and a work stack of pieces `(fn, ptr)` (a value
  piece: an encoder and the address of a part of the value; a text piece: a literal), drained by
  `agl_rt_json_encode_run`, so encode uses constant native stack at any depth, as the
  interpreter's `Piece` loop (JS-9).
- *Errors*: an error object holding `message` and a segment stack; `push_key`/`push_index` add a
  segment as the error unwinds (innermost first); `finish` renders RFC 6901 (`~0`, `~1`) exactly as
  `DecodeError::into_value`.

**Emitter (`crates/agl-llvm/src/emit/json.rs`, new):** one function per `CodecId`, made on demand
and cached on `Module`, as printers are (`Module::printer`, `@r<k>`).
- `@je<k>(w, ptr)` writes the scalar parts of the value at `ptr` and pushes its parts as pieces,
  last first (punctuation and keys as text pieces); it never calls another encoder directly. The
  encoded value is borrowed: the caller keeps it alive until the run ends. `@jd<k>(doc, node, err, out) -> i1` decodes into `out`, or
  fills `err`, releases what it built so far and returns false; each caller pushes its segment.
- One arm per `Codec` variant, in the interpreter's order of checks so the first failure is the
  same one. Records and sum variants read field names from `TypeInfo`; a sum finds its variant by
  the `"tag"` member's name. `Option` with `wrap` uses `[x]` (JS-2); a missing `Option` field is
  `None`. `Set` and `Map` sort the decoded items by the node's `OrdBy` with the backend's existing
  sort (agl-rt `list.rs` merge, the same order and comparisons as the interpreter's `sorted`) and
  report the later duplicate as `sorted` picks it (JS-5). Under `OrdBy::Func` the package `cmp` is
  called as any compiled call: it counts a frame (BK-54), and a trap in it stays a trap, not an
  `Err`: the cmp thunk records it pending, the sort stops calling `cmp` and reports it, the decoders
  release what they built on their normal failure path, and the read frees its doc and raises (no
  cleanup pads). `agl_rt_jd_tree` sorts indexes with `list::merge_pass`, the merge
  `agl_rt_list_sort` uses, so `cmp` sees the same pairs in the same order. A `Map`
  with `object` decodes its member names through the key's codec (JS-10). `Refine` runs the same
  check the backend runs for `.of` and fails with `<value> is not a <Name>`; a refinement whose check
  the backend does not build (only `Refine::Int` is built today, emit.rs `RefineOf`) is refused at
  emit time for `decode` (BK-4); `encode` and `http.json` never run the check, so they build. `Value` converts to and from the doc
  (`Number` as `Float`, JS-16's special floats as strings).
- `json.parse(t)` = read + `Value` decode; `json.decode<T>(t)` = read + `@jd<k>`; `json.encode<T>(v)`
  = `@je<k>` into a fresh buffer; `http.json(status, v)` = `Response(status, [("content-type",
  "application/json")], encode(v).to_bytes())` (JS-11, NH-5), dispatched from `emit/http.rs`.
- `main`'s error report of a `json.Error` (a std record): `show` writes a std record's
  `string.debug` text, as it already does for a std error sum (SM-6), pinned by `1190-*`.
- Calls count no frame (BK-54). `decode` and `parse` take return-trace sites (new `Site` kinds
  `decode`, `parse`): an `Err` they return starts its trace at the call (TR-4), as `agl run`'s
  `decode` line, through a std value too.

## Errors and recovery
No new diagnostics. A codec variant or a refinement check the emitter cannot build is refused at
the call or the value with `` `json.decode` of `T` is not compiled yet `` (BK-4). A decode failure is a
value; a trap is one only from a package `cmp`. Every partly built value is released on the
failure path and on unwind (BK-21 counts).

## Spec gaps
- **BK-70** Compiled JSON is one emitted encoder and decoder per codec over a runtime reader and
  writer ported from the interpreter (not a runtime walk of compiled values from a codec table:
  layout lives in the emitter). Pinned by `agl-run/0220-*`..`0224-*`, `0227-*`.
- **BK-71** Depth: decode recurses, bounded by the reader's 1,000 levels, as `agl run`; encode
  runs on a runtime work stack and writes any depth (JS-9), so no native-stack difference. Pinned
  by `agl-run/0224-*` (a 200,000-deep sum chain encoded with `stack_mib = 8`; nesting at 1,000 and
  1,001 decoded).
- **BK-72** `json.decode` over a refinement whose check the backend does not build (`Len`,
  `Float`, `Matching`) is refused at the call, and as a value at the value; this takes over BK-63's
  `json.parse` pin for the refused-std-value path. Pinned by `agl-run/0228-*` (call) and
  `agl-run/0229-*` (value).

## Conformance plan
All `agl-run` cases run in both builds; `run` cases are simulated `main`s.
- `agl-run/0220-build-json-encode`: every codec kind in one program (records, sums, newtype,
  refinement, nested `Option`, `List`, `Set`, both `Map` forms, tuple, `()`, `Bool`, `Int8`..`UInt64`
  limits, `Float32`, NaN and infinities, escapes and non-ASCII, `Bytes`, `Instant`, `Duration`,
  `json.Value` with a special float, `Trap`).
- `agl-run/0221-build-json-decode`: those round-tripped, plus JS-6's accepts (unknown members, missing
  `Option`, `1e2`/`100.0`/`-0` as `Int`, unsorted `Set`, surrogate pairs).
- `agl-run/0222-build-json-decode-errors`: each JS-8 message and path (wrong kind with array
  wording, missing field, refinement, unknown tag, `"tag"` missing and not a string, duplicate
  item (three equal)/key/member, range, fraction, huge exponent, number text past 40 characters,
  `Float32` past range, `~`/`/` keys, nested index, syntax error line/column, lone surrogate, BOM,
  NaN case, bad RFC 3339, `Instant` past i64 nanoseconds, fractional `Duration`, `Duration` past
  `Int`, bad base64, tuple of the wrong length, `()` given items, "expected an array of pairs", a bad
  pair, a key error in an object `Map`, the wrapped `Option` error, two bad fields in reverse text
  order).
- `agl-run/1190-build-json-decode-trace`: `main` returns a `decode` `Err` through `?`, directly
  (`agl run`'s return trace with its `decode` line).
- `agl-run/1191-build-json-cmp-order`: `Map`/`Set` under a package `cmp` (duplicate member under
  the key's order) and a `cmp` that traps during decode (trap report, not `Err`).
- `agl-run/0227-build-json-extras`: an opaque type encoded at home, a newtype over `Option`,
  `Option<json.Value>`, `http.json` and `decode` as std values.
- `agl-run/0223-build-json-parse`: `parse` values and errors (number past `Float`), `parse` and
  `encode`/`decode` as std values.
- `agl-run/0224-build-json-depth`: BK-71.
- `agl-run/0181-build-http-json-not-built` and `0164-build-json-parse-value-not-built` leave
  `build-skip`, their `build-stderr` deleted.
- `agl-run/0228-build-json-decode-len-refine-not-built`, `0229-build-json-decode-value-not-built`:
  BK-72's refusals, with `build-stderr`.
- `run/0070-sim-http-json`: a served handler answers with `http.json`, the client decodes the body.

## Seen, not filed
- The reader's duplicate-member hash set is seeded from the text's address, not a random key as
  the interpreter's `HashSet`; crafted keys could still collide (output never depends on hash order).
- Returning a whole `Result<(), json.Error>` where `main` wants `Result<(), json.Error | Cancelled>`
  is refused by `agl build` with or without JSON (a BK-4 refusal of error widening, pre-existing).
- A duplicate member in a nested object reports path `""` (JS-5, JS-8), as `agl run` does.

## Review
- spec-reviewer (design, 081919b5): fix-then-ship — 5 MAJOR, 2 MINOR fixed in c068e253
- spec-reviewer (review, 58867c28): fix-then-ship — 1 MAJOR (decisions rows) fixed in the record
  step, 1 MINOR (note) fixed, 1 MINOR (`Float`/`matching` refusal pins) deferred (#814)
- rust-reviewer (review, 58867c28): fix-then-ship — 3 MAJOR, 3 MINOR fixed in ddc1db24, 22540c9c
- Built across two builders: package newtypes (#810) and `len`/`Float` refinement decodes (#814)
  moved out of the accepting cases into `0225-*` and `0226-*` on `build-skip`
