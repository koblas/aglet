# 736: compile the simulated file system and stdin with `agl build`

**Implements:** DOC-SPEC 13 (`std.fs`, `Console.read_line`), DOC-SPEC 11 (Simulated row),
DOC-SPEC 15 (`run/` cases). **Pitfalls:** IMP-16. **Status:** built

## Scope

Part 1 of #736. Under the simulated `Io` (design 715), `agl build` compiles:

- `Fs.read_string`, `read_bytes`, `write_string`, `write_bytes`, `list`, `stat`, `remove`,
  `make_dir`, `rename`, on the `Fs` that `io.fs` gives (the world's root view, writable);
- `Console.read_line`.

Left out, deferred to #782: `Fs.dir` and `Fs.read_only` (a narrowed view carries a root and a
read-only flag, and BK-50 lowers every `Fs` value to the bare `Io` token, so they need a new `Fs`
representation), and `Fs.open` and `Fs.create` (`stream.Reader<File>`/`Writer<File>`, publish at
`finish` per ST-2, `stream.Error` wrapping `fs.Error`). They stay refused (BK-4). Parts 2 (rand)
and 3 (net, http, proc) are other slices.

Real `Io` is untouched: with `Options.simulate` `None` every new arm keeps `refuse()`, so
`agl-run/1006-fs-not-built` and `1012-stdin-not-built` stay on `agl-run/build-skip` (AR-6, AR-8).

## Design

**Gate.** The `Fs` and `Console.read_line` arms emit code only when `self.opts.simulate` is
`Some`; otherwise `no(...)`, the BK-4 refusal, exactly as today. No runtime branch on
`agl_simulated` is needed for them: a real build never calls the new rt functions.

**Runtime: `agl-rt/src/sim/`.** A new module directory for the simulated world's sources, so
parts 2 and 3 add `sim/rand.rs`, `sim/net.rs` beside it with one `pub mod` line each.
- `sim/mod.rs`: `pub mod fs;`.
- `sim/fs.rs`: the world's file system, a port of `agl-interp` `natives/fs.rs` and the pure
  helpers of `world.rs` (`resolve`, `parent`, `base_name`, `children`), verbatim in behaviour:
  a table of nodes (file data and `modified`, or a directory's `modified`) sorted by path bytes,
  the order of the interpreter's `BTreeMap<String, Node>`, in `malloc`'d memory (`agl-rt` is
  `no_std` without `alloc`), behind the runtime's one-thread global state, created on first use holding the
  root `""` as a `Dir` modified at `EPOCH` (a constant, never the clock at first use, as
  `world.rs` 260). Paths resolve against root `""`: `..` above the root
  is `Denied(path)`. `modified` is `agl_rt_clock_now()`, the virtual clock.
- Each operation is one `extern "C"` function returning an `i32` outcome: `0` ok, `1 + tag` for
  `fs.Error` variant `tag` in spec order (NotFound 0, Denied 1, Exists 2, Failed 3), with the
  variant's field (the path as written, or the `Failed` reason) written to an out `Str`. Output
  values (a `Str`, `Bytes`, an entry's fields, a list of entries) go through out pointers in the
  runtime's existing layouts. Same checks, same order, same reasons as the interpreter:
  `"is a directory"`, `"not a directory"`, `"directory not empty"`, `"not UTF-8 text"`; `remove`
  of the root is `Denied`; `rename` resolves `from` then `to` (`Denied` of the first above the
  root, as written), then of or onto the root, or into its own subtree, is `Denied(to)`.
- `list` returns entries in name order through the `children` walk; each is `fs.Entry { name,
  size, is_dir, modified }`, `size` 0 for a directory.

**Emitter: `agl-llvm/src/emit/fs.rs`.** `fs_member(name, vals, loc)`, dispatched by one
`("Fs", _)` arm in the std-member match of `emit.rs` (beside `("Console", "print")`):
1. `agl_rt_io_point(scope)` first, as `fs::run` calls `io_point` first: a cancelled scope gives
   `Err(Cancelled)` without touching the file system (a missing file there is `Cancelled`).
2. The rt call; a switch on the outcome builds `Ok(value)` or `Err(fs.Error.<variant>(field))`
   inside `Error | Cancelled`, the way `emit/stream.rs` builds `Err` of `stream.Error |
   Cancelled`.
`("Fs", _)` joins `switches()` in `emit/task.rs`: every compiled `Fs` operation is a switch point,
as in the interpreter.

**`Console.read_line`** (in `emit.rs` beside `print`): `agl_rt_io_point(scope)`, then `Ok(None)`.
The simulated standard input is empty (SIM-3); the binary never reads fd 0. The type is DOC-SPEC
13's `Result<Option<String>, Cancelled>` (`agl-check/std/io.agli` 29).

## Errors and recovery

No new diagnostics. Uses outside the scope keep `agl: <file>:<line>:<col>: `Fs.<m>` is not
compiled yet`, status 2 (BK-4).

## Spec gaps

1. Real vs simulated in the backend (SIM-13): the simulated `Fs` and stdin compile only for a
   simulated build; a real build refuses them as before (AR-6, AR-8 are about the real `Io`;
   INV-11 forbids a stand-in there).
2. Simulated standard input in the compiled build (SIM-14): empty, as SIM-3 says for the
   interpreter; `read_line` is a switch point and then `Ok(None)`, and the binary never reads
   fd 0. The harness pipes a line into the compiled binary to pin that.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0032-sim-fs-round-trip` (was `run/1004-sim-fs-not-built`) | accepts | write then read, missing is `Err`, both builds |
| `run/0013-sim-console-read-line` | accepts | empty stdin `None`, both builds, with a line piped to the compiled binary (leaves build-skip) |
| `run/0033-sim-fs-tree` | accepts | `make_dir`, nested write, `list` order and fields, `stat`, `rename` of a file and a directory, `remove`, bytes round trip, `modified` on the virtual clock |
| `run/0034-sim-fs-tasks` | accepts | two seeded tasks doing `Fs` ops: switch points match the trace |
| `run/0035-sim-fs-errors` | accepts (each error as a value) | every `fs.Error` from every compiled method: NotFound, Denied (`..` above the root, remove/rename the root, rename into itself), Exists, Failed (each reason) |
| `run/0036-sim-fs-cancelled` | accepts | `Fs` op in a cancelled scope is `Err(Cancelled)` before the file system is touched |
| `run/1010-sim-fs-main-err` | rejects | an `fs.Error` escaping `main` by `?`: status 1, AR-2 report with its `read_string` frame, both builds |
| `run/1011-sim-fs-read-bytes-err` … `1018-sim-fs-write-string-err` | rejects | each compiled member's `Err` leaving `main` starts its trace with that member's name |
| `agl-run/0170-build-bytes-to-hex` | accepts | `bytes.to_hex`, compiled for 0033, under the real `Io` too |
| `run/0037-sim-fs-view-not-built` | rejects (build) | `Fs.dir` runs in the interpreter, refused by `agl build` (build-skip, #782) |
| `run/0038-sim-fs-read-only-not-built`, `0039-sim-fs-open-not-built`, `0050-sim-fs-create-not-built` | rejects (build) | each refused member pinned on its own under `simulate` (build-skip, #782) |
| `agl-run/1006-fs-not-built`, `1012-stdin-not-built` | rejects | unchanged: real `Io` still refused in both |

## Seen, not filed

- The suites read every directory under `conformance/<kind>/` as a case, so a stray `.claude/` that tooling drops there fails them.
- SIM-5 and the `agl-run/build-skip` reasons for `1006`, `1012` still say their simulated forms wait for #736.

## Review

- spec-reviewer (design): fix-then-ship — 4 MAJOR fixed before code (stdin pinned with a piped line, rename `from` order, `Denied`/`Exists`/`Cancelled` per method in 0035/0036, each refused member its own build-skip case), 3 MINOR fixed (no spec conflict on `read_line`, root modified at `EPOCH`, `Fs` as a parameter in 0033/0036)
- spec-reviewer (review, 81a97497): fix-then-ship — 2 MAJOR fixed (decisions SIM-13/SIM-14; SM-9 root and `a/..` branches in 0035), 3 MINOR fixed (a rejecting case per member's trace label, `run/1011`–`1018`; rename `to` above root and `write_bytes` NotFound in 0035; `bytes.to_hex` under the real `Io`, `agl-run/0170-build-bytes-to-hex`)
- rust-reviewer (review, 81a97497): fix-then-ship — 1 MAJOR fixed in 2b864bf7 (rename moves a subtree in one rotation), 3 MINOR fixed (one `Fs` member table, a counting test allocator, `Shape` field names)
