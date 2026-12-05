# 037: The simulated `Io` in `agl test`

**Implements:** DOC-SPEC 8 (capabilities, scope, narrowing, simulation), 9 (traps and `io.isolate`),
10 (resources abandoned), 11 (`within`, `isolate`, `checkpoint`, `now`, `elapsed`, cancellation and
deadlines), 12 (`t.io`, contracts, SplitMix64), 13 ("Time and JSON" for `std.time`, "Files and
network" for `std.fs`, "Other capabilities and test controls", "Platform."), 15 step 5 and
"Interpreter". Builds on 031 (natives), 034 (dispatch, union members), 035 (traps, limits) and
036 (signatures). **Pitfalls:** IMP-23, W-14. **Issues:** part of #156. **Status:** reviewed

## Scope

The design review split #156. This slice runs the world and every capability but the network.
`std.json` (#158) and the network with `std.http` (#159) follow as their own slices.

Every test gets one fresh simulated world, so tests stay independent (DOC-SPEC 12 "Caching"). A
capability is a value naming a scope of that world plus its narrowing.

| Built | Not built (where) |
| --- | --- |
| `t.io`; the accessors `io.clock` … `io.log` | `io.group`, `g.spawn`, `g.io`, `Task.*`, `std.task` (#157) |
| `Io.now`, `elapsed`, `checkpoint`, `within`, `isolate` | `t.simulated(seed:)`, `agl test --seed` (#157, with the scheduler) |
| `std.time`: every function, `Duration`/`Instant` methods, `Clock.now`/`sleep`, `+ - <`, `Show` | `Net.*`, `Conn.*`, `Listener.*`, `net.serve`, `std.http`, `testing.host` (#159) |
| `Fs` (every method, `dir`, `read_only`), `fs.File` (every method) | `std.json` (#158) |
| `Console`, `Env`, `Rand`, `Log`, `Proc` (simulated) | `testing.stand_in`: foreign calls lower as not built (#160) |
| `std.testing`: `file`, `env`, `platform`, `stdin`, `advance`, `log_lines`, `printed` | `std.sql`, `std.c` (unchanged); checker typing of std bodies (#149) |
| `Show` of `Cancelled`, `Trap` and the std error types; `string.debug` and `==` of std values | |

The not-built members are an explicit list in `std_sigs.rs` (`NOT_BUILT`), which replaces the
per-file marker of design 036. `std_natives` checks both directions against it.

## Design

**Std type bodies at run time (a bridge, not #149).** Lowering registers an IR `TypeInfo` for:
- every std type with a body, read from the `.agli` text by `agl_check::std_bodies()`, so the text
  stays the one source;
- the prelude's `Cancelled`, `Trap`, `TrapKind` and `Timed`.

The checker records two new facts and types nothing:
- `std_ctors: node → (module, ctor)`, for an upper-case member that `std_lib::MODULES` lists
  (`env.Platform`, `fs.NotFound`);
- `loose_fields`, for a lower-case member read on an `Unknown` or `Def::Std` base that resolved to
  nothing (`p.os`, `entry.size`).

A field of a prelude record or a capability (`trap.kind`, `io.fs`) joins the existing `fields` fact.
Lowering builds a `Construct` for a constructor and an `Expr::Field` for a field. The interpreter
reads a field by name, and patterns already match a variant by name. `mono::member_key` maps
`Def::Std` and the prelude's `Cancelled` to their TypeIds, so `Err(e is Cancelled)`, `?` widening
and `Show` of an error union work over std members. `mono::builtin` gives `Duration` `Cmp`,
`Add`, `Sub` and `Show`, `Instant` `Cmp`, and the std error types, `Cancelled` and `Trap` `Show`.

**Values.**
- `Value::Cap(Rc<Cap>)`, with `Cap { kind, scope: u32, fs: FsView }` and
  `FsView { root: String, read_only: bool }`. Capabilities are not Data, so they are never compared
  or encoded.
- `Value::Duration(i64)` and `Value::Instant(i64)`, in nanoseconds; the instant counts from
  1970-01-01Z (SM-5).
- `Value::File(u32)`, an index into the world's open handles.

**The world** (`agl-interp/src/world.rs`) is owned by `Interp` and replaced at each test's start:
- `now` and `start`;
- `scopes: Vec<Scope { parent, deadline, cancelled }>`, with scope 0 the test's;
- `files: BTreeMap<canonical path, Node>` and `open: Vec<Option<Open>>`;
- `env`, `platform`, `stdin`, `printed`, `log`;
- `rand: SplitMix64`, seeded with 0. This is Rand's own stream; #157's scheduler gets another.

**One blocking rule.** Every operation the listing gives a `Cancelled` error (`sleep`, `checkpoint`,
`print`, `read_line`, every `Fs`, `File` and `Proc` operation) first calls `World::blocked(scope)`.
`blocked` cancels the scope when it or an ancestor is cancelled, or when its earliest deadline is
at or before `now`, and the operation then returns `Err(Cancelled)` (DOC-SPEC 8 "Scope", 11).
`sleep(d)` with a deadline at or before `now + d` moves the clock to that deadline and returns
`Err(Cancelled)`; otherwise it moves the clock to `now + d`. So DOC-SPEC 12's `quote_times_out`
reads `elapsed() == time.ms(800)`. A `File` operation runs in the scope, and under the narrowing,
of the `fs` it is passed.

**`within(limit, body)`** pushes a child scope with deadline `min(parent's, now + limit)` and calls
`body(child Io)`. It yields `TimedOut` when the child was cancelled or its deadline is at or before
`now`, and otherwise `Finished(value)`. A discarded value drops like any value (SM-10).

**`isolate(body)`** pushes a child scope, saves the frame depth and the open-handle count, and
calls the body. Only `Stop::Trap` is caught, as
`Err(Trap(kind:, message:, location: "src/x.agl:L:C", trace: []))`. Not-built and internal stops
still end the test. `t.fail` cannot run inside it, since a closure cannot capture `t` (E0441). The frames are truncated back. The heap and call limits keep
counting from the test's start (design 035), so an `OutOfMemory` or `StackOverflow` inside it is
caught cleanly.

**Natives.** New tables `natives/{time,fs,sys}.rs`, keyed by the `.agli` owner as today (`Fs.read_string`, `testing.file`).

## Errors and recovery

No diagnostics. A native never panics. Faults inside simulated I/O are values (`Err(fs.NotFound)`),
never traps. The two exceptions are the spec's own: `Rand.int` with `low > high` breaks a written
`requires` (SM-15), and a `Duration` out of range overflows (SM-5).

## Spec gaps (decisions SM-1 to SM-16; ruled in #161)

1. **SM-1 Std bodies at run time** are lowered from the `.agli` text without checker typing. A field
   missing from a std value fails the test as not built, naming #149.
2. **SM-2 Deadlines.** A deadline at or before the clock cancels. A sleep whose wake time is at or
   after a deadline wakes at the deadline with `Err(Cancelled)`.
3. **SM-3 Epoch.** The virtual clock starts at 2000-01-01T00:00:00Z. `to_rfc3339` writes UTC with
   `Z`, and drops a zero fraction or writes nine digits. `parse_rfc3339` takes `T`/`t`/space, `Z`/`z`
   or `±hh:mm`, and up to nine fraction digits.
4. **SM-4 Rand.** `t.io`'s world seeds Rand's own SplitMix64 stream with 0.
   - `int(low, high)` is unbiased (ruled in #161): with `span = high - low + 1` and
     `zone = 2^64 - 2^64 mod span`, outputs at or above `zone` are drawn again, and the value is
     `low + x mod span`. The full range takes every output.
   - `float` is the top 53 bits × 2⁻⁵³.
   - `bytes` is the little-endian bytes of successive outputs.
5. **SM-5 Duration and Instant** are `i64` nanoseconds, as `Int` is (DOC-SPEC 15).
   - A constructor, `times`, `+`, `-`, `plus`, `minus` or `since` whose result does not fit traps
     `Overflow` (DOC-SPEC 9).
   - `to_ms` truncates toward zero.
   - `Show` uses the largest of `h`, `m`, `s`, `ms`, `us`, `ns` that divides the value exactly
     (`800ms`, `2m`, `-5ns`, `0s`).
   - `string.debug` writes the call that builds it (`time.ms(800)`), and an `Instant` as
     `time.parse_rfc3339("…")`.
6. **SM-6 Show.** A std error type shows its `string.debug` text (`NotFound("x")`). `Cancelled` is
   `cancelled`. `Trap` is `<Kind>: <message>`.
7. **SM-7 Log lines.** Each call writes one compact JSON object: `level`, then `message`, then the
   fields in order, with a repeated key kept. There is no time key, so lines do not depend on the
   clock. `agl test` does not echo them to standard error.
8. **SM-8 Proc.** Ruled in #161 (DOC-SPEC rev 331): `testing.program(io, name; handler)` scripts a
   program. `run` of it calls the pure handler on the arguments and stdin and returns its
   `Output`; any other program is `Err(proc.NotFound(program))`, after the blocking check.
9. **SM-9 Paths.**
   - Paths are `/`-separated. A leading `/`, empty and `.` segments are dropped, and `..` is
     resolved. A path that climbs above the root of the view, `t.io.fs`'s included, is `Denied`.
   - `dir(p)` of a view nests. Writing through `read_only()` is `Denied`.
   - Every error names the path as the caller wrote it.
   - A missing parent is `NotFound`; only `testing.file` makes parents.
   - `make_dir` on an existing path is `Exists`.
   - `remove` of a non-empty directory is `Failed("directory not empty")`.
   - `rename` replaces a file at `to`, but a directory at `to` is `Exists`.
   - Reading a directory is `Failed("is a directory")`, and `read_string` of non-UTF-8 content is
     `Failed("not UTF-8 text")`.
   - `list` sorts by name, and a file's `modified` is the clock at its last write.
10. **SM-10 File handles.**
    - `create` makes the file, or empties it, at once.
    - `open` gives a read handle; `write` through one is `Denied(path)`.
    - Each handle has its own position. A handle's writes reach the file when it closes.
    - A handle that is abandoned, never closed, publishes nothing: DOC-SPEC 10 "closes without
      flushing". So `create` then `write` then an early `?` leaves an empty file.
    - `read_line` splits as `lines` does (SR-6).
11. **SM-11 Trap values.**
    - `location` is `path:line:col`, as a test failure prints it.
    - `trace` is empty until return traces exist (#104).
    - `isolate` catches traps only.
12. **SM-12 `testing.advance`** moves the clock forward and cancels nothing by itself: the next
    blocking call, or `within` returning, sees the deadline. Ruled in #161 (DOC-SPEC 11, rev 331):
    a negative span traps `Contract`.
13. **SM-13 `within` with a limit at or below zero** has its deadline now. Its body's first
    blocking call returns `Err(Cancelled)`, and `within` yields `TimedOut`.
14. **SM-14 `stdin`** lines queue after any not yet read. `read_line` past them is `Ok(None)`.
15. **SM-15 `Rand.int` with `low > high`** traps `Contract`, naming the clause `low <= high`. The
    `requires` is written in DOC-SPEC 13's listing comment.
16. **SM-16 Platform.** The default is `Platform(os: Linux, arch: X64)` (DOC-SPEC 13), replaced
    whole by `testing.platform`.

## Conformance plan

| Case | Pins |
| --- | --- |
| `test/0016-sim-time` | the epoch, `now`, `elapsed`, `sleep`, `advance`, `Duration` arithmetic, `<`, `Show`, `to_ms`, `to_seconds`, `times`, the RFC 3339 round trip, `since`, `plus`, `minus` |
| `test/0017-sim-scope` | `within` giving `Finished` and `TimedOut` (sleep, advance, nested deadlines, zero and negative limits); DOC-SPEC 12's 800 ms; `checkpoint`; `isolate` giving `Ok`, and `Err(trap)` for `Overflow`, `Assertion`, `Contract`, `Todo`, `StackOverflow` and `OutOfMemory`, with the trap's fields and `Show`; a trap in a `within` nested in an `isolate`, with the outer scope still live |
| `test/0018-sim-fs` | every `Fs` and `File` member, `dir`, `read_only`, the SM-9 error cases matched by pattern, an abandoned handle leaving an empty file |
| `test/0019-sim-console-env-log` | `stdin`, `read_line` and `printed`; `env` and `get`; the platform default and `testing.platform`; every `Log` method with `log_lines`; `proc.run` giving `NotFound` |
| `test/0020-sim-rand` | determinism, the first values pinned against SplitMix64, `int` bounds and full range, the `float` range, `bytes` |
| `test/0021-sim-cancelled` | `Err(Cancelled)` seen directly, recorded through `inner.log`: `checkpoint`, `sleep`, `Fs`, `File`, `Console` and `Proc` in a cancelled scope; `Err(e is Cancelled)` and its `Show` |
| `test/1008-sim-failures` | failing `t.equal` on each capability's result (reports show std values); `Err(fs.NotFound(…))` returned; a trap outside `isolate`; a not-built call inside `isolate`, not caught; `Rand.int(5, 1)` (Contract); `time.hours(2^62)` (Overflow) |
| `test/1003-not-built-yet` (changed) | `t.io` now runs; it pins `io.group`, `net.listen`, `testing.stand_in` and `t.simulated` |
| unit tests | world paths, SplitMix64 vectors, RFC 3339, deadlines; `std_bodies` matches `MODULES`' constructors; `std_natives` both ways |

Peak memory is measured per case with `/usr/bin/time -l` and must stay under about 150 MB.

## Review

- spec-reviewer (design): fix-then-ship. Ten MAJORs, folded in before code:
  - the slice is split, with `std.json` going to #158 and the network to #159;
  - `Rand.int` traps `Contract` (SM-15);
  - abandoned handles publish nothing (SM-10);
  - `Duration` is a range with `Overflow` (SM-5);
  - SM-9 and SM-10 record the `Fs` edge choices;
  - the `Trap` fields are recorded (SM-11);
  - `Err(Cancelled)` is observed directly (`0021`);
  - `isolate` passes not-built stops through; `t.fail` cannot reach it (E0441).

  The SM-11 handler-trap and HTTP-choice MAJORs moved with the network (#159).

  MINORs folded in: SM-2's wording, Rand's own stream, a missing std field as not built (#149),
  log lines kept off stderr, and Proc and `advance` added to the ruling.
- spec-reviewer (review, 8a50ecc): fix-then-ship. 3 MAJOR fixed in the fix pass:
  - a `File` operation now runs under the view it is passed (SM-10);
  - a `dir` view above the root is `Denied` for every use: `Cap.root` is an `Option`, not a
    `"\u{0}"` placeholder;
  - `Show` is given only to std error types (SM-6). The checker side, E0240, is deferred to #162.

  MINORs:
  - Fixed: the clock range (SM-5), `testing.file` conflicts, and removing a view's root. The new
    edge choices are recorded in SM-9.
  - Deferred to #163: the coverage gaps.
  - Added to ruling #161: an `Instant`'s debug form does not read back.
- rust-reviewer (review, 8a50ecc): fix-then-ship. 4 MAJOR fixed:
  - `close` checks the parent and target as `write` does;
  - `testing.file` refuses a path under a file or over a directory;
  - `sleep` and `advance` trap `Overflow` past the last `Instant`;
  - a field of a value with no fields is not built, not an internal error.

  MINORs:
  - Fixed: the sentinel root, the dead frame helpers, the needless re-export, the duplicated
    wrong-type message, and internal errors hidden as `Failed`.
  - Deferred to #163: `list` and `rename` as O(N²) scans, and the coverage gaps.
- Ruling #161 (DOC-SPEC rev 331), folded in before merge: `Rand.int` is unbiased by rejection
  (SM-4), `testing.program` scripts `Proc` (SM-8), and a negative `testing.advance` traps
  `Contract` (SM-12). Every other choice is accepted as built.
