# 782: compile file-system views and file streams with `agl build`

**Implements:** DOC-SPEC 8 "Narrowing" (`fs.dir`, `fs.read_only`), DOC-SPEC 13 `std.fs`
(`dir`, `read_only`, `open`, `create`), DOC-SPEC 10 (abandoning a writer). **Decisions
followed:** SM-9, ST-1, ST-2, ST-6, ST-13, ST-17, BK-4, BK-50, SIM-13, AR-6. **Status:** built

## Scope

Under the simulated `Io` only, `agl build` compiles `Fs.dir`, `Fs.read_only`, `Fs.open` and
`Fs.create`, printing what `agl run` prints. Real-`Io` builds keep refusing every `Fs` member
(AR-6, INV-11). `Net.only` (#791) is not in this slice.

## Design

**A view is its own scope token (BK-50 extended).** Every capability value lowers to a scope
pointer. `dir` and `read_only` return a new token: a `View` whose first field is a plain child
`Scope` of the receiver token, with no flags and no deadline of its own, so `blocked` and
`deadline` walk through it to the receiver and never write into it. `sched.rs` gains at most a
`pub(crate)` on `Scope::child` (the #791 session makes the same one-line change for `Net.only`;
no layout change). In `agl-rt/src/sim/fs.rs`:

```rust
#[repr(C)]
struct View { scope: Scope /* first: the token points here */, root: Option<Path>, read_only: bool }
```

- `agl_rt_fs_dir(tok, path) -> tok` and `agl_rt_fs_read_only(tok) -> tok` compute the new root
  and flag exactly as `natives/fs.rs` `dir`/`read_only` (`root = resolve(parent_root, p)`,
  `None` when above, never an error, no io point, not a switch point).
- **Interned** on (receiver token, root, read_only): a loop making the same view allocates once.
  The `View` holds no mutable state (its scope has no deadline, and nothing cancels a view's
  scope directly), so a later scope reusing the receiver's address can reuse the entry safely.
  Each `View` is its own allocation (stable address); the table holds pointers. Lookup is by the
  exact token pointer, never through ancestors: a group or task `Io` opened under a scope gets no
  view (interpreter `Cap::of_in`), though only `Io` tokens open groups.
- Every `agl_rt_fs_*` op takes the token as a new first argument: a token in the table is that
  view, any other is the whole file system (root `""`, writable).
- **Port the interpreter verbatim, not SM-9's text.** Paths resolve with the two-argument
  `resolve(root, p)` (pops only `p`'s own segments; `None` → `Denied(p)`), replacing the
  runtime's one-argument `resolve(p)`. Checks in `path()`/`writable()` order: `read_only` first
  (`Denied(p)`), then `root == None` or above the view root (`Denied(p)`). Then each op's
  existing checks, unchanged in what they compare: `remove` refuses the *view* root (`at ==
  root`), while `rename` refuses only the *world* root `""` (so in a view `rename(".", ".")` is
  `Exists(".")`), `dir` never checks what its root is (`dir("missing").make_dir(".")` is `Ok`,
  `dir("f").write_string(".", …)` on a file `f` replaces it). These differ from SM-9's wording;
  the build follows `agl run` (BK-35) and 0081 pins them (Seen, not filed).

**Emitter.** `emit/fs.rs` `MEMBERS` gains `dir`, `read_only` (no switch point, plain `ValTy::Io`
result) and `open`, `create` (switch points, `Result<Reader|Writer, fs.Error | Cancelled>`).
Existing members pass `io.op` as the first rt argument. `is_member` keeps feeding `switches()`
with only the switch-point members.

**File reader (`open`).** After the io point, `agl_rt_fs_open(tok, path, size, …) -> i32`
reads the whole file now (ST-2: a reader reads the file as it was at `open`; `open` of a
directory is `Failed("is a directory")`, outside a view `Denied`, ST-13) and builds a runtime
`Reader` of `size` = the emitter's `BUFFER` (8192, the interpreter's) over a box holding the snapshot, with a runtime fill (the `net` reader precedent,
`agl_rt_reader_package` + `agl_rt_reader_boxed`): each fill does
`agl_rt_io_point(running_scope())` first, giving `Cancelled` when it stops, then takes up to
`max` bytes; as `Src::File` does, and unlike `Memory`.

**File writer (`create`).** After the io point, `agl_rt_fs_create(tok, path, …)` runs
`creatable()` (read-only `Denied` at create, outside the view `Denied`, a directory
`Failed("is a directory")`, a missing parent `NotFound(p)`), then builds a runtime `Writer` with
`agl_rt_writer_package` and runtime `drain`/`finish` (the `net_drain`/`net_finish` precedent):
- drain: io point (`Cancelled`), then append to the staged bytes; nothing touches the file
  system (ST-2; `flush` only stages).
- finish: io point (`Cancelled`), then `publish` at the canonical path (re-checks
  `writable_file`, stamps `modified` with the virtual clock, replaces the file); an error is
  `stream.File(cause)`.
- abandon (drop without finish): frees the staged bytes, publishes nothing (ST-1).
- The checks use the running scope (ST-6), not the scope the stream was made in; bytes already
  buffered are served and a buffered write succeeds without an io point. A drain that fails
  breaks the writer (ST-17, the runtime `Writer`'s existing `broken`): `finish` gives the kept
  error again and publishes nothing.
File streams are ordinary runtime `Reader`/`Writer` objects, so generics over `Source`/`Sink`,
`boxed`, `copy_to`, `close` and a writer held in a user resource need no new code; 0085 pins
them.
The finish errors' values are built by the emitter at `create`, as `pipe_errors` does for
`net`: `Cancelled`, `stream.File(fs.NotFound(shown))`, `stream.File(fs.Failed("is a
directory"))` (the only faults `writable_file` gives, read in `natives/fs.rs`; `shown` is the path as written), each `eb` bytes in
`stream.Error | Cancelled`, retained per writer.

**Result widening (BK-76).** `return w.finish()` into a function whose error union is wider needs `coerce` to widen `Result<T, E1>` to `Result<T, E2>` (same `T`, `E1` coercing to `E2`): a move of the value and its trace, no site pushed. A boxed error payload stays refused.

**Return traces.** Two new site kinds, `open` (37) and `create` (38), labels as the interpreter's std member names; `SITE_KINDS` is 39. A writer's `finish` error keeps the existing `finish` site.

## Errors and recovery

No new diagnostics. Anything outside the scope keeps the BK-4 refusal (`` `Fs.<m>` is not
compiled yet ``, status 2), and every `Fs` member stays refused without `simulate`.

## Spec gaps

1. **SIM-33: the compiled form of a narrowed `Fs`.** A view is an interned child-scope token
   that also holds the root and read-only flag, never freed. Memory grows with the number of
   distinct (scope, root, read-only) views a run makes, where `agl run` frees each `Cap`; a
   program making unboundedly many distinct views can run out of memory (BK-24) where the
   interpreter does not (deferred issue). The view-root checks follow the interpreter, not
   SM-9's wording. New row; BK-50 and SIM-13 are left as written, and
   the new row says it replaces their "stays refused" clauses for these four members.
2. **SIM-34: compiled file streams.** Reader over the snapshot at `open`; writer stages until
   `finish`; fill, drain and finish are io points in the running task's scope, so they are
   switch points in both builds as in the interpreter.
3. **BK-75: return-trace sites `open` and `create`.**

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0037-sim-fs-view-not-built`, `0038-…-read-only-…`, `0039-…-open-…`, `0050-…-create-…` | accepts | leave `build-skip`, match in both builds |
| `run/0080-sim-fs-stream-files` | accepts | `open` reads lines; snapshot at `open` survives a later write; `create`+`write`+`flush`: file absent until `finish`; `finish` publishes and stamps `modified`; replaces an existing file; empty `finish` gives an empty file; abandoned writer publishes nothing |
| `run/0081-sim-fs-view-rules` | accepts (errors as values) | nested `dir`; `stat(".")` of a view gives the root's base name; the view-root asymmetries above; `dir("..")` above the root: every use `Denied`; `..` above the view root; read-only `write_string`/`remove`/`make_dir`/`rename`/`create` `Denied`; reads through read-only; `list`, `stat`, `rename` inside a view; remove the view root `Denied`; write at the view root `Failed("is a directory")`; `read_only().dir(p)` stays read-only |
| `run/0082-sim-fs-stream-errors` | accepts (errors as values) | `open` missing `NotFound`, `open`/`create` of a directory `Failed`, `open` outside a view `Denied`, `create` missing parent `NotFound`; `finish` after a directory took the path `stream.File(Failed("is a directory"))`; `finish` after the parent went `stream.File(NotFound(p))` |
| `run/0083-sim-fs-stream-tasks` | accepts | two seeded tasks copying files larger than 8192 bytes through views: fills, drains and switch points match the trace |
| `run/0084-sim-fs-stream-cancelled` | accepts | `open`/`create` in a cancelled scope `Err(Cancelled)` before the file system is touched; streams made in it: read, buffered write, flush, finish; a reader made outside a `within` and read inside after the deadline (`Cancelled`, buffered bytes still served); a flush cancelled inside, `finish` outside gives `Cancelled` and publishes nothing (ST-6, ST-17) |
| `run/0085-sim-fs-stream-generic` | accepts | a file reader through a generic `Reader<S: Source>` function; `boxed` reader and writer; `copy_to` file to file; a user `resource type Upload requires finish` holding a file writer, finished and abandoned; a writer abandoned on a `?` exit publishes nothing |
| `run/1040-sim-fs-open-err` | rejects | `open` `Err` leaving `main` by `?`: status 1, trace starts at `open`, both builds |
| `run/1041-sim-fs-create-err` | rejects | same for `create` |
| `run/1042-sim-fs-finish-err` | rejects | a file writer's `finish` error leaving `main`: trace at `finish` |
| `run/1043-sim-fs-view-err` | rejects | a `Denied` through a view leaving `main`: trace at the member |
| `run/1044-sim-fs-finish-err-returned` | rejects | a `finish` error returned as it is into a wider error union keeps its trace (the build's `Result` widening) |
| `run/1045-sim-fs-finish-cancelled-err` | rejects | a flush cancelled inside `within`, `finish()?` outside: the kept `Cancelled` leaves `main` with its `finish` trace (ST-17) |
| `agl-run/0240-build-result-widening`, `1214-build-result-widening-err` | accepts / rejects | real `Io`: a `Result` returned into a wider error union, its value and trace unchanged (BK-76) |
| `agl-run/1210-build-fs-view-real`, `1211-build-fs-read-only-real`, `1212-build-fs-open-real`, `1213-build-fs-create-real` | rejects (build) | real `Io`: `agl build` still refuses each of the four members, `build-stderr` pinned (AR-6) |

## Seen, not filed

- SM-9's wording and `agl run` disagree at a view root: `dir("a").rename(from: ".", to: ".")` is `Exists(".")` (world root: `Denied`), `dir("missing").make_dir(".")` is `Ok`, `dir("f").write_string(".", …)` on a file replaces it. The build follows the interpreter; pinned in 0081.
- `run/0037`, `0038`, `0039`, `0050` keep their `-not-built` names once they build (BK-55 renamed its equivalent); left, since a rename churns paths cited in decisions.

## Review

- spec-reviewer (design, f4dafb82): fix-then-ship — 4 MAJOR, 3 MINOR folded into the note and cases at 1eddabbd; view memory deferred (#806)
- spec-reviewer (review, c9fc373c): ship — 3 MINOR: real-`Io` widening case and ST-17 trace case added in 7e1dd444; SM-9 wording vs `agl run` to ruling #812
- rust-reviewer (review, c9fc373c): fix-then-ship — 1 MAJOR (quadratic interning) fixed in 7e1dd444 with a hash index; MINOR staged-copy and `lens` comment fixed; raw allocations unseen by the leak check deferred (#813)
- rust-reviewer (round 2, 7e1dd444): ship
