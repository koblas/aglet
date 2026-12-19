# 846: The real `Fs` under the real `Io`, with confined views

## Scope
All thirteen `Fs` members (DOC-SPEC 13 `std.fs`, lines 1935-1956 at rev 856) and `File` streams
work under the real `Io` in `agl run` and `agl build`, with the same output (BK-4). `Fs.dir` and
`Fs.read_only` narrow as DOC-SPEC 13 "Narrowing" says ("An operation outside the limit returns a
`Denied` error") and as SM-17 rules (Go `os.Root`). Never a simulated stand-in (INV-11). Out of
scope: real `Net`, `Proc` (#847, #848). One slice, as the issue asks; the walk is the part to
review hardest.

## Design
**Where.** `agl-interp`: new `host/fs.rs` (walk, ops, errno map) on the `rustix` crate (`fs`
feature; safe `openat`/`statat`/`mkdirat`/`unlinkat`/`renameat`/`readlinkat`/`Dir`), the one new
dependency, since the workspace forbids `unsafe` outside `agl-rt`; `natives/fs.rs` and
`natives/stream.rs` dispatch to it when the `Io` is real; `eval.rs` `not_built_real` no longer
covers `Fs`. `agl-rt`: new `host_fs.rs` declaring the libc calls itself (no deps), reached from
the existing `agl_rt_fs_*` entry points when `!simulated()`; `agl-llvm` `emit/fs.rs` drops the
real-`Io` `refuse()`. The walk is written twice, one algorithm; unit tests in both crates run the
same table of trees.

**A view is a path** (SM-17, design 812), never an open handle, so `dir` never fails and no
descriptor outlives a call. A real `Fs` = `{ world: Option<String> (as written), layers:
[[segment]], read_only }`. `io.fs` and `io.fs.read_only()` have no world path; `io.fs.dir(p)` sets
`world = p` (`""` is `.`); a `dir` on a view pushes a layer of `p`'s segments (`/`, empty and `.`
dropped, `..` kept).

**World ops** (no world path) follow the host, as Go's `os` package does: the path as written,
relative to the current directory or absolute, links followed, `..` physical; `""` is `.`. The
world is not confined. Its root rules come from the host and the errno map, not from SM-9's
lexical form (AR-28): `write_string(".")` is `is a directory`, `make_dir(".")` is `Exists`,
`remove(".")` and `rename(to: ".")` are `Denied` (`EINVAL`/`EBUSY` map to `Denied`), and
`read_string("../x")` reads the host's `../x`. Pinned in 1262.

**View ops** (AR-28), confined as `os.Root` is: open the world path with `O_DIRECTORY` (links
followed; it is the world's). Then walk every layer's segments and the operation's, one `openat(dir,
seg, O_NOFOLLOW|O_DIRECTORY)` per component, keeping a stack of descriptors and a *floor* (stack
depth on entering each layer). `..` pops the stack; popping below the current floor →
`Denied(path as written)`, which covers every use of a view made above its parent's root (SM-9). A
link (`ELOOP`/`ENOTDIR` on a link) → `readlinkat`: an absolute target → `Denied`; a relative one is
spliced in front of the remaining segments, so its `..` is physical too. More than 40 links →
`Failed("too many links")`. A leading `/` in the operation's path is the view's root (SM-9's path
syntax; `os.Root` refuses absolute paths, both stay inside). The walk ends either at the **root**
(all segments consumed at the floor's depth) or at **(parent descriptor, leaf name)**. Then:
`read_only` (`Denied`), SM-17's root rules on a root result, then the operation. Reads, `open`,
`stat` and writes follow a final link by the same rules, as `os.Root` does; `remove` and `rename`
act on the link itself. When the world path itself is the result (a file or missing view root),
the call acts on it from its parent, so SM-17's reads of a file or missing root hold.

**Ops.**
- `write_string`/`write_bytes`: data written to a temp file `.agl-<pid>-<n>` in the leaf's parent
  (`O_CREAT|O_EXCL|O_NOFOLLOW`, 0666 & umask), then `renameat` over the leaf (DOC-SPEC "replaces
  atomically"). A leaf that is a directory → `is a directory` before any write (sim order).
- `create`: the leaf checked as the simulated `creatable` does (a directory → `is a directory`,
  missing parent → `NotFound`, at the call), then the same temp file; `finish` renames it, a
  dropped or broken writer unlinks it (ST-1, ST-2). `open`: `openat` then `fstat`; a directory →
  `Failed("is a directory")` at the call (ST-13), never at the first `fill`.
- `list`: `Dir` over the directory, `.`/`..` and this process's `.agl-<pid>-` temp names skipped
  (staged files are invisible, ST-2), sorted by name bytes; each entry from `statat` no-follow, so
  a link to a directory lists `is_dir: false` while `stat` follows it (AR-32). `stat` follows
  confined. `make_dir`: one level, 0777 & umask. `remove`: `statat` no-follow, then `unlinkat`, with
  `AT_REMOVEDIR` for a directory. `Entry.modified` = host mtime on `Clock.now`'s epoch; a name that
  is not UTF-8 → `Failed("not UTF-8 text")`.
- `rename`, in the simulated order (`sim/fs.rs` 478-500): `read_only`; root or `to` lexically under
  `from` (any type) → `Denied(to)`; `from` missing → `NotFound(from)`; `to` exists and either is a
  directory → `Exists(to)`; `to`'s parent missing → `NotFound(to)`; then `renameat`.

**Waiting and cancellation** (AR-31, design 844's poller). Every call is an io point first (a
cancelled scope → `Err(Cancelled)` at once, nothing done). Work that reads or writes data runs as
one helper job and the task parks on `HostWait::Job`: `read_*`, `list`, `stat`, `open`, `fill`,
`drain`, and the temp-file half of a whole-file write and of `create`. Effects that publish run on
the worker after the job, never in a job: the `renameat` of a whole-file write and of `finish`,
and `make_dir`, `remove`, `rename` (one metadata call each, after the io point). So a call cut
short while parked returns `Err(Cancelled)` and **has published nothing**: its job is abandoned,
and the poller, when the result arrives, runs the result's drop, which closes descriptors and
unlinks a temp file (new `abandon(JobId)` in both pollers). A retry sees the world as before the
call. `finish` in a cancelled scope gives `Err(Cancelled)` and publishes nothing (ST-6); once past
its io point it is not cut short. A `drain` cut short breaks the writer (ST-17): later `drain`
and `finish` fail, and the temp file is unlinked. A `fill` cut short leaves its job pending for
the next `fill` (as AR-19), so no bytes are lost. A job owns copies of the paths and bytes and
the descriptor it reads (moved in and handed back, as stdin's Helper mode).

**Errors** (AR-29), matched to the simulated `Fs`'s `Fault` sites (`sim/fs.rs` 376-505), `path` as
written: `ENOENT`, and `ENOTDIR` anywhere in the walk (the simulated `Fs` finds no node under a
file) → `NotFound`; `EACCES`, `EPERM`, `EROFS`, `EINVAL`, `EBUSY` → `Denied`; `EEXIST` → `Exists`;
`EISDIR` → `Failed("is a directory")`; `ENOTEMPTY`/`EEXIST` from `AT_REMOVEDIR` → `Failed("directory
not empty")`; `list` of a non-directory (by `fstat`) → `Failed("not a directory")`. Anything else →
`Failed("host error <n>")`, the errno number: fixed text, never `strerror`, so both modes print the
same on one host (BK-4). The table is written in both crates and unit-tested in each. A stream call
wraps it as `stream.Error.File(cause)` (DOC-SPEC line 1930).

**Harness** (AR-33): a case holding a file `scratch` is copied into a fresh temporary directory
(named for the suite, the pid, the case and a counter, so `agl run`'s writes never reach the
`agl build` run of the same case and parallel sessions sharing `$TMPDIR` never meet), run there by
`run_suite.rs` and `build_suite.rs`, then removed. The repository holds no symbolic links: a case's
`links` file (`name -> target` a line) is made into links in the scratch copy.

## Errors and recovery
No diagnostic: all failures are `fs.Error` values. A walk never panics; every descriptor is closed
on every path (`OwnedFd` in interp; explicit `close` in rt, unit-tested by a descriptor count).

## Spec gaps (rows AR-27 … AR-33)
- AR-27: real `Fs` built; supersedes AR-6 for `Fs`, SIM-33/SIM-34's "a real-`Io` build still
  refuses" for `Fs`, and the build-skip lines of 1006, 1099, 1210-1213.
- AR-28 world and view path resolution (above). One departure from `os.Root`: a leading `/` in a
  view is its root (SM-9 path syntax). `..` and links are physical in both world and view.
- AR-29 errno map; AR-30 atomic writes, staged `create`, temp names hidden from `list`; AR-31
  waiting and cancellation (a cut-short call publishes nothing); AR-32 `Entry` from the host
  (`list` no-follow, `stat` follows); AR-33 the `scratch` and `links` harness files.

## Conformance plan
All `agl-run`, all `scratch`, all also run by `agl build` (BK-4); none in build-skip. Each case
prints one line per call (`Ok` or the `fs.Error`), so a rejecting case's last call is `?`'d.
| Case | Pins |
| --- | --- |
| 0304-fs-round-trip-real (was 1210-build-fs-view-real) | issue example; `write_bytes`/`read_bytes`; overwrite; a write through an inside link writes its target |
| 0305-fs-list-stat-real | `make_dir`; sorted `list`; `stat` size/is_dir; `modified` within `Clock.now` before/after; `NotFound` from `stat`, `list`, `remove`, `open`, `make_dir` under a missing parent |
| 0306-fs-rename-remove-real | rename; over a file; dir onto dir `Exists(to)`; `missing`→`adir` `NotFound(from)`; `f`→`f/g` `Denied(to)`; remove file, empty dir; non-empty `Failed` |
| 0307-fs-read-only-real (was 1211) | reads through `read_only`; each write kind and `create` `Denied` |
| 0308-fs-open-stream-real (was 1212) | `open`, chunked `fill` to end |
| 0309-fs-create-stream-real (was 1213) | `create`, `drain`; `list` before `finish` shows neither `out` nor a temp name; after, `out` |
| 0310-fs-confined-paths | `links`: inside link followed; target with `..` inside; `/x` is the root's `x`; nested view; `a/l/../x` physical |
| 0311-fs-wait-cut-short | `stdin-hold` empty; `read_string("/dev/stdin")` and `open` + `fill` each under `within(300ms)` → `timed out` while a task prints three lines |
| 0312-fs-param-real (was 1099-build-fs-param-not-built) | an `Fs` parameter's member call |
| 1256-fs-read-missing-real (was 1006-fs-not-built) | `?` on `NotFound`, exit 1 |
| 1257-fs-error-kinds-real | `Exists`; `read_string`/`open`/`create` of a directory `is a directory` at the call; `not UTF-8 text`; `finish` after a directory took the path → `stream.File(Failed(..))` |
| 1258-fs-escape-dotdot-real | `../x`, `open("../x")` (ST-13), a view made above its root → `Denied` |
| 1259-fs-escape-symlink-real | `links`: relative out of the root, absolute, a chain of 41 → `Denied`/`Denied`/`Failed` |
| 1260-fs-read-only-write-real | `?` on a write through `read_only` → `Denied`, exit 1 |
| 1261-fs-stream-cancelled-real | `stdin-hold` empty; a reader task parked in `fill` on `/dev/stdin`, its group cancelled → `Err(Cancelled)`, exit 1 |
| 1262-fs-view-root-rules-real | SM-17 at real view roots (dir, file, missing): write `is a directory`, `make_dir(".")` `Exists`, rename onto `Denied`, remove `Denied`, file root `read_string(".")` reads it, missing root `stat(".")` `NotFound`; world: `remove(".")` `Denied` |
| 1263-fs-finish-cancelled-real | `finish` in a cancelled `within` → `Err(Cancelled)`; `list` shows no `out`, no temp (ST-6) |
| 1264-fs-drain-broken-real | a dropped writer and a `drain` in a cancelled scope: later `finish` fails, nothing published, no temp (ST-17, IMP-12) |

Renames follow #831. Unit tests (both crates): the walk table (`.`, `..` at and below the floor,
relative link in and out, absolute link, chain of 41, link across layers), errno map, an abandoned
job's result dropped (temp unlinked, descriptor closed), descriptor count after each op.

## Review
- spec-reviewer (design, draft): fix-then-ship — 7 MAJOR fixed in the note (finish/abandon publish nothing, create/open of a directory at the call, world rules defined, `..` physical, rename order, coverage added, temp names hidden); 2 MINOR fixed (temp name length, list/stat links recorded); 1 MINOR (split the slice) declined: the issue is one slice

- spec-reviewer (review, b3cf5aea): fix-then-ship — 6 MAJOR (rename order, `..` in the subtree test, world rename onto `.`, nested root rules, `Entry.name` via a link, coverage) and 2 MINOR (40 links accepted, AR-28 wording) fixed in 8d50b7fb
- rust-reviewer (review, b3cf5aea): fix-then-ship — 3 MAJOR (descriptor-count tests racing, world trailing slash, coverage) fixed in 8d50b7fb except the cut-short `fill` refill case (deferred, #875); 3 MINOR: ELOOP text and shared `Scratch` fixed, abandoned jobs at exit recorded in AR-31

- spec-reviewer (review round 2, 81a05e2d): ship
- rust-reviewer (review round 2, 81a05e2d): ship

## Departures in the build
- A missing or file component of a non-last `dir` layer is reached by the walk (`NotFound` for reads); SM-17's write rules are decided on the path as written, before the walk.
- Where an operation's `..` climbs above where its path starts, the lexical root and subtree checks are skipped and the physical walk decides, so a climbing `from` loses the simulated `Denied(from)` order.
- `stat` through a link to a view's root names the link; a trailing slash is only a literal final `/` (`x/.` is not one).
- The world keeps the host's link limit (32 on macOS), so world chains of 33-40 links differ by host.

## Seen, not filed
- In a view, `rename(from: "../x", to: ".")` gives `Denied(".")` where the simulated `Fs` gives `Denied("../x")` (`to`'s root check answers first).
- In the world the lexical root and subtree checks read `..` lexically while the host is physical: `remove("link/..")` or a rename of `d/../a` into `a/b` with `d` a link is refused, never acted on wrongly.
- `stream::tests::a_top_up_over_one_byte_fills_is_linear_and_in_order` fails under plain parallel `cargo test -p agl-rt`, on `main` too (global live count); nextest isolates it.
- AR-6, SIM-33 and SIM-34 rows keep their "refuses" text; AR-27 says what it supersedes, since rows are add-only.
- An abandoned `read_string("/dev/stdin")` job keeps consuming standard input, which a later `Console.read_line` then cannot see (AR-19 covers only `read_line`'s own jobs).
