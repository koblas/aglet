# 940: the four memory safety checks for compiled programs

**Implements:** DOC-SPEC 15, "Memory safety is a property of the runtime", requirements 1 to 4 (rev 858).
**Pitfalls:** IMP-20, IMP-27, IMP-28. **Status:** PR 1 built

## Scope
The whole of #940, as five pull requests, each based on `main` and opened after the one before it merged:

| PR | Delivers | Needs |
| --- | --- | --- |
| 1 | Borrow-rule cases; requirement 2, the interpreter that always copies | nothing |
| 2 | Requirement 1, address sanitizer: runtime tests, `run` and `agl-run` cases, a CI job | nothing |
| 3 | Requirement 1, thread sanitizer: tasks as fibers, cases with more than one task, a CI job | 2 |
| 4 | Requirement 4, counts checked at each task's end; #813's raw allocations counted | #935 merged (task end, channels) |
| 5 | Requirement 3, the generator, on every change to the backend or the runtime | 1, 2, 3 |

Requirement 2 goes first: it touches only `agl-interp` and a new test, needs no change to the
emitter, the runtime or CI, and gives the generator its reference. Only PR 1 is designed in full
here; PRs 2 to 5 fix the approach and each may amend this note.

## Design: PR 1
**The mode.** `agl_interp::always_copy()` sets a process-wide flag, never cleared (as `probe.rs`
counts are process-wide). `Clone` has no context and each task runs on a host thread of its own, so
neither an argument nor a thread-local reaches it. Only a test calls it, from a test binary that
runs nothing else; `agl` has no flag for it. With the flag off, nothing changes but one relaxed load
where storage is cloned or written.

**Never shares.** The rule sits on the storage, not on `Value`: a wrapper `Counted<T>`, a private
`Arc<T>`, replaces the `Arc` of a `List`, `Map`, `Set` and `Data`, in values and in the cursors
that hold one. Its `Clone` is the only way to get a second owner, and under the flag it copies the
storage and every value below. So a derived `Clone` (`Cursor`, which `SeqNode::Resume` copies at each
walk) and a `clone()` of a borrowed list inside a native are covered with no site list to keep.
`Text` does the same for its bytes in `clone`, `view`, `to_shared` and `of`, which `read_bytes` uses to hand out
a file's own buffer. A `Data`'s return trace is copied with it. A tuple keeps its `Arc`, because
`natives/task.rs` builds one by hand and #935 is editing that file; `Value::clone` copies it, and no
site clones a tuple's `Arc` directly.
A value may be nested a million deep, so the copy is a worklist, not recursion, as `Drop` and
`equal` are.

What stays shared, because it is not storage of a value or is never written (MS-2):
- Handles: `Res`, `Sender`, `Receiver`, `Task`, `Locked`, `Cap`. They name a thing with an identity,
  and their counts decide when a channel closes and when a resource is abandoned.
- A closure and a `Seq` node: neither is changed once made. A capture is copied when the closure is
  made and again into each call's frame, and a node's collection is copied into each cursor. A
  closure's `taken` captures move out once, so a second copy of them would be wrong.

**Never updates in place.** Every write to storage goes through `Counted::write`, which replaces
`Arc::make_mut` at its value sites (`write_place`, `take_place`, `owned`, `response`, and the `Err`
trace). Under the flag it always puts a fresh copy in the slot and writes to that. A `mut` argument
is still moved out of its place and back, and a `for` still takes items out of the copy it alone
owns: both move a value and change none that another name can see.

**The mode checks itself.** Under the flag, a clone or a write of storage that already has a second
owner is counted, tuples included, and the count must be zero after every case. The suite must also
have made copies, so a flag that stopped working fails the suite.

**The suite.** `crates/agl/tests/copy_suite.rs` runs every `conformance/run` case with the flag on
and compares stdout, stderr, status and trace with the case's files. `sim_suite` already compares
the normal interpreter and the compiled build with the same files, so the three agree. The suite
never writes the files, whatever `UPDATE_EXPECT` says, and has no skip list. It lifts the heap limit
(MS-5): the extra copies alone pass the 4 MiB of `0051`. `work.rs` pins that the
normal mode's copies are what they were.

## Requirement 4 against today's `leak`
| | `leak` (`sim_suite.rs`, `build_suite.rs`) | Requirement 4 |
| --- | --- | --- |
| When | once, at the process's exit | at the end of each task |
| Who looks | the test, in a file `AGL_RT_STATS` names | the program itself, in a debug build |
| A value never released | one total; not which task | the task that owns it, by a trap |
| Released twice | exit 3, only with the stats on | a trap |
| Not seen | direct exits (out of memory, native stack, deadlock); #813's raw allocations; a task's leak that another path frees later | direct exits |

So `leak` is not requirement 4. It stays, as a second count kept apart from the ledger. PR 4
adds a ledger to the runtime of a debug build: each counted object is in the ledger of the task that
allocated it, a crossing (send, spawn capture, join result, `Locked`) moves what it reaches to the
program's ledger (MS-3), and an object still in a task's ledger when the task ends is a trap that
names the task. `main` is a task: its end checks its own ledger and the program's.
#636 has no release build yet, so until it does every `agl build` is a debug build; the ledger's
cost is measured in PR 4 before it is on by default.

## Requirement 1: the sanitizers with the pinned toolchain
Tried at `26f80883` on macOS 27, arm64, with rustc 1.100.1 (LLVM 23.1.5) and the devenv's clang 21.1.8:
- Stable rustc refuses `-Zsanitizer`; `RUSTC_BOOTSTRAP=1` on that one command allows it, so the pin
  stays and no nightly is needed. `agl-rt` is `no_std`, a static library of its own, so no standard
  library is rebuilt. The thread sanitizer also needs `-Cunsafe-allow-abi-mismatch=sanitizer`, as
  `core` is not instrumented.
- clang 21's sanitizer runtimes fail here on a C hello-world (address hangs, thread crashes). Those
  rustc ships (`librustc-stable_rt.{asan,tsan}.dylib`) work. The build therefore compiles the
  module with `clang -fsanitize=…` and links rustc's runtime.
- LLVM instruments only a function that carries `sanitize_address` or `sanitize_thread`: a seeded
  use after free in IR is reported with the attribute and missed without it. The emitter must write
  it, behind an option.
- 9 `agl-run` cases and then 22 more, traps and tasks among them, gave their expected stdout and
  status under each sanitizer, with no report. That is not yet evidence about the runtime:
  - With `AGL_RT_STATS` set, freed objects are quarantined and stay readable, so the sanitizer runs
    must leave it off, apart from the leak check.
  - All tasks run on one worker thread. The thread sanitizer sees one thread and can find no race
    between tasks until `arch::switch` tells it of each fiber (`__tsan_switch_to_fiber`, without
    its synchronising default) and the runtime's own hand-overs are annotated. The address
    sanitizer's fiber calls go in at the same place.
  - PRs 2 and 3 each keep a seeded bug in the runtime that the build must report.
- Linux, which CI runs, is not tried yet: rustc ships the same runtimes there as static archives.

## Requirement 3
A seeded generator in the test crate emits well-typed AGL source from the shapes the spec names
(nested collections, `mut` arguments, capturing closures, values crossing tasks, views kept after
their source), with a print of every live variable after each write. Each program runs in the
interpreter, the always-copy interpreter and both sanitizer builds. CI runs a fixed set of seeds
within a time budget when `agl-llvm`, `agl-rt` or `agl-interp` changes; a failing seed becomes a case.

## Errors and recovery
PR 1 emits no diagnostic and changes no output.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| MS-1 | Which suite "every `run` case" names | `conformance/run`, the only one with a trace. The sanitizers also run `agl-run`, which has most of the compiled coverage |
| MS-2 | What "never shares storage" covers | Storage a program can write or view. Handles keep their identity; closures and `Seq` nodes, never written, stay shared |
| MS-3 | "Every value it allocated", when a value outlives its task, or two tasks own its storage at once (`0059`'s `sent`) | Storage that crosses leaves the task's ledger for the program's, which `main`'s end checks in the program itself. So no task traps for what another still holds, and a leak by either is still a trap, though it names no task. PR 4 may refine it to owners per task |
| MS-4 | A rejecting case for the loop and view rules | None: both are legal, with no code. Their `run` cases pin what the program sees |
| MS-5 | The heap limit in the always-copy mode | Lifted. The limit counts bytes this mode spends by design, and no `run` case expects `OutOfMemory`; one that did would have to be judged by the other two modes alone |

## Conformance plan
| Rule | Accepts, `run` (new) | Rejects (exists) |
| --- | --- | --- |
| Overlapping `mut` | `0055-mut-arguments-write-apart` | `check/1140-overlapping-mut`, `1167`, `1343` |
| Assignment to a capture | `0056-capture-keeps-its-value` | `check/1141-captured-assignment` |
| Loop over a changed collection | `0057-loop-walks-the-first-value` | legal (MS-4) |
| Resource used after `take` | `0058-taken-resource-works-for-its-new-owner` | `check/1156-used-after-take`, `1601` |
| View outlives its source | `0059-view-outlives-its-source` | legal (MS-4) |

Unit tests in `agl-interp`: under the flag a clone of each kind of value shares no storage and keeps
its handles, a write leaves the old storage alone, and a value 10^6 deep is copied without
overflowing the stack. In a unit-test build the flag is a thread-local, so these tests do not reach
the others of their binary under `cargo test`.

## Departures (PR 1)
- `Counted` also holds the return trace and the segments of a `chain` cursor's queue.
- Under the flag a copied `Text` takes the value's own range, not its whole buffer. `Text::of` counts no
  miss: a file still owns the buffer it hands over.
- Once every clone copies, storage has one owner, so an in-place write changes no output and no case
  can show it. The suite therefore also counts the copies one write makes: a collection member, a
  field, a nested field, a `mut` field. Each site, changed to write in place, fails it. The two sites a
  program does not write by name (a response's body dropped for `Head`, an `Err`'s trace) are not counted.
- The mode exists only with `debug_assertions`, so a release `agl` leaves the flag out: with the flag in,
  `fib` took 1.6% more instructions, and with it out the bench programs are within about 1% of before.

## Seen, not filed
None yet.

## Review
- spec-reviewer (design, 395dd8ba): fix-then-ship. 4 MAJOR fixed here (heap limit MS-5; sharing sites, so the
  rule moved to the storage; MS-3 for storage two tasks own; `0057` now changes items not yet walked in
  place), 1 MINOR fixed (`0059` reads into a viewed buffer).
- spec-reviewer (review, 272f9929): fix-then-ship. 1 MAJOR fixed (no test held the write sites to `write`:
  the suite now counts each site's copies), 1 MINOR fixed (MS-2 names the `for` loop's own copy).
- rust-reviewer (review, 272f9929): ship. 1 MINOR fixed (the mode is left out of release builds).
