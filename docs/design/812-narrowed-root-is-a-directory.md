# 812: A narrowed file system's root is a directory

**Implements:** DOC-SPEC 8 "Narrowing" (simulated `Io`). **Ruling:** #812 (2026-12-17). **Status:** built

## Scope

At the root of a view (`io.fs.dir(p)`), the interpreter and the simulated build treat the root's
canonical path like any other path. Ruling #812 says to follow standard file system conventions,
as Go's rooted file system (`os.Root`) does: a view's root is a directory at the root. This slice
changes the mutating operations at a view's root in `agl run` and in the simulated build together
(SIM-33: the build follows `agl run`). Nothing else changes.

## Design

One rule: when an operation's canonical path equals the view's own root (`Cap::root` in
`crates/agl-interp/src/natives/fs.rs`, `Lens::root` in `crates/agl-rt/src/sim/fs.rs`), that path
is a directory, whatever node is there. Order, in both crates: `writable` (`read_only`, then above
the root: `Denied(p)`), then the root check, then the existing checks (exists, parent, source
present). So `dir("no/such").make_dir(".")` is `Exists(".")` and `write_string(".")` there is
`Failed("is a directory")`, not `NotFound`, and `dir("f").rename(from: "x", to: ".")` is
`Denied(".")` before `x` is looked up. The world's root (`""`) is the world view's
root, so the old world-root special cases fall out of the same rule.

| Operation at the view's root | Before | After |
| --- | --- | --- |
| `write_string`, `write_bytes`, `create` | `Failed("is a directory")` on a directory; replaces a file view's file; makes a missing view's path a file | `Failed("is a directory")` |
| `make_dir` | `Exists` when something is there; `Ok` for a missing view (makes it) | `Exists(p)` |
| `rename` onto it | `Denied(to)` at the world's root; `Exists(to)` onto a view's directory root; `NotFound(from)` before | `Denied(to)` |
| `rename` from it | `Denied(to)` already (every `to` in the view is under the root) | unchanged |
| `remove` | `Denied(p)` | unchanged |
| `read_*`, `open`, `list`, `stat` | report the node there | unchanged |

The checks go in `write` and `creatable` (every writer reaches one; a writer's `finish` publishes
at a path `create` already checked), `make_dir` and `rename`, in both crates.

## Errors and recovery

Runtime `fs.Error` values only; no diagnostics.

## Spec gaps

- **Reads at the root of a view that is not a directory.** Beyond the ruling, Claude's choice.
  Go's `os.Root` holds the directory open, so even after it is removed `Stat(".")` reports a
  directory. An AGL view is a path, not an open handle: `dir` returns `Fs`, cannot fail as
  `OpenRoot` does, and never checks its root (SIM-33). Reads keep reporting the node at that path:
  on a file view `read_string(".")` and `open(".")` read the file, `stat(".")` describes it
  (`is_dir` false), `list(".")` is `Failed("not a directory")`; on a missing view each is
  `NotFound(".")`. Two seams follow and are accepted: on a missing view `make_dir(".")` is
  `Exists(".")` while `stat(".")` is `NotFound(".")`; on a file view a write is `is a directory`
  while `stat(".").is_dir` is `false`. Making reads claim a directory would invent one that is not
  there; the writes are refused because they would replace or make the root. Noted on #812.
- Recorded as a new SM row amending SM-9 and superseding SIM-33's "`rename` only the world's" and
  "where SM-9's wording differs, the build follows `agl run`".

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `run/0081-sim-fs-view-rules` | both (errors as values) | its last lines re-blessed: rename onto and onto itself at a view root `Denied(".")`; `make_dir(".")` of a missing view `Exists(".")`; `write_string(".")` on a file view `Failed("is a directory")`, the file unchanged; new lines: rename from the root (`Denied("y")`, unchanged), `write_bytes` and `create` at missing and file views' roots, `x/..` resolving to a missing view's root, the order (`read_only` first; a view under a missing parent gives `Exists`/`is a directory`; rename onto a file view's root before `from` is looked up), and every read at file and missing views' roots |

The same expected files serve `agl run` and the simulated build. The `agl-rt` unit test
`views_check_as_agl_run_does` is rewritten to the new rule.

## Seen, not filed

None.

## Review

- spec-reviewer (design, c457af3f): fix-then-ship — 3 MAJOR, 2 MINOR fixed in 990c6dc0
- spec-reviewer (review, bc32342f): ship — 3 MINOR: SM-17 wording and two order lines fixed; SIM-33 left as is (add-only; SM-17 supersedes it)
- rust-reviewer (review, bc32342f): ship — 3 MINOR: unit-test message and world-root lines fixed; redundant `is_root(src)` in rename kept, its comment explains it
