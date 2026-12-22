# 940: the four memory safety checks for compiled programs

**Implements:** DOC-SPEC 15, "Memory safety is a property of the runtime", requirements 1 to 4 (rev 858).
**Pitfalls:** IMP-20, IMP-27, IMP-28. **Status:** PRs 1 (#944) and 2 built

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
emitter, the runtime or CI, and gives the generator its reference. PRs 1 and 2 are designed in full
here; the rest fix the approach and each may amend this note.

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

## Design: PR 2, the address sanitizer
**What runs.** `.claude/scripts/sanitize.sh address` checks its controls, builds the runtime with the sanitizer
once, then runs three parts side by side: the unit tests of `agl-rt`, `sim_suite` (`conformance/run`) and
`build_suite` (`conformance/agl-run`). A CI job runs it on every change, as a front-end change can alter the
retains and releases emitted. It is not in `verify.sh`, which it would make minutes longer.

**The toolchain.** Stable rustc refuses `-Zsanitizer`; `RUSTC_BOOTSTRAP=1` on those commands allows it, so the
pin stays and no nightly is needed. `agl-rt` is a `no_std` static library of its own, so no standard library is
rebuilt. Clang only compiles the module; the link takes the sanitizer runtime that comes with the pinned rustc
(`librustc-stable_rt.asan`), one rule for both systems. Clang 21's own hangs on macOS on a C hello-world.

**No production code path.** The suites already take the compiler from `AGL_CLANG`. The script writes a wrapper
that adds `sanitize_address` to the module's one attribute set, `#0`, compiles it with `-fsanitize=address` and swaps
the runtime archive. `agl build` gains no flag, the emitter no option. LLVM instruments only functions with
the attribute, so the wrapper fails when a `define` lacks `#0` (`@agl_release_globals`, the only one today, gets it)
and when the object it compiled calls no `__asan_` load check. It also fails unless it swapped the runtime archive
and that archive calls the checks.

**The runtime, under `--cfg agl_sanitize` only:**
- **`fiber.rs`** tells the sanitizer of each stack switch, a new task's first instruction included. Without it a
  task's stack is taken for the thread's: `run/0046` gave a false report and every task a warning. In
  any other build its functions are empty and inlined.
- **A freed object is really freed.** The suites set `AGL_RT_STATS`, whose checked mode keeps freed objects
  readable and so would hide a use after free. Under this cfg `free_obj` frees at once and the sanitizer's own
  quarantine takes over, so one run checks the counts and the memory.
- **The unit tests' allocator really frees**, in `free_raw` and for the old block in `grow_raw`. Today it never does, so those tests could not show a use after
  free. With real frees one fails: `a_stepped_reader_reads_as_a_boxed_one` calls the reader's last-owner callback
  while an outer reader holds it. The test is wrong, not the runtime, and is fixed.
- **`__asan_default_options`**, since the suites clear the environment. Reports go to files under a directory
  compiled in through `AGL_SANITIZE_OPTIONS`, so stderr still compares exactly. `abort_on_error=0` and an exit
  status no case expects. `use_sigaltstack=0`: the runtime has its own signal stack, which the sanitizer
  otherwise unmaps on Linux. `detect_stack_use_after_return=0`: it moves frames to a side stack that ending a
  task frees under the running frame.
- **Raw blocks at exit, on Linux.** `leak` counts AGL objects, not the runtime's own blocks. `main` asks the
  leak sanitizer (macOS has none) just before it exits. The runtime's direct exits, a deadlock say, skip it, as they skip
  `leak`. The signal stack, never freed on purpose, is marked so.
- **A fault that is not a stack overflow is reported.** The runtime's handler calls every fault a stack overflow,
  so a wild access would read as one. Under the cfg it looks at the address, and outside the running stack's
  guard it makes a sanitizer report instead.
- **`sys::bytes` checks its whole range.** rustc's prebuilt `core` has no checks, so `str::from_utf8` or a character
  count over a freed buffer goes unseen. Every read of a `Str` passes through this one function.
- **A dead task's stack is held back.** The next task's stack can land on the same address, which hides a stale
  pointer into it. Under the cfg the last 16 stay mapped with no access.

**It must be able to fail.** These controls run first, and the script stops unless each does what it should. `AGL_SANITIZE_BUG`
names the fault that a runtime built with `--cfg agl_sanitize_bug` holds:
1. A module of a few lines that loads from a freed block, through the wrapper: reported. Without the
   attribute it must *not* be, so this tests the attribute.
2. The runtime's own load of a freed object, a retain after the last release: reported. A runtime built without the
   sanitizer misses it, where a dropped string retain is still reported, through `memcpy`.
3. A dropped retain of a string's buffer in `run/0059`: reported, the kind of bug the job is for.
4. A unit test that reads a freed block, there only under the bug cfg: reported, so the flags and the freeing allocator
   reach the unit tests.
5. A load from address 16: reported, not printed as a stack overflow.
6. On Linux, one raw block never freed: reported by the leak check.
7. A freed string checked for UTF-8, and one whose length runs past its buffer: reported, though the prebuilt `core` does the
   reading. The unit tests' `bytes` has the same.
8. A double free: reported.
9. A channel slot read after its message was taken, or dropped with the channel's queue: reported.

A report file left by any part fails the script, which prints it with symbols.

**Tried first**, as a prototype at `c7dc1544`. macOS arm64: `sim_suite` and `build_suite` pass with no report.
Linux arm64 with clang 21, in a container: both suites pass with no report, and `sim_suite` leaves no raw block but
the signal stack. Unit tests with real frees: every test but the one above is clean on both.
CI's own clang and x86-64 are first tried by the PR.

**Not covered:**
- Leaks in the unit tests: 167 sites, those read being tests that build process-long objects (a poller, the file
  table) and leave them. The allocator's own count checks the tests that are about freeing.
- A use of a stack frame after its return, while its task still runs.
- Reuse inside a live block: list slots between `len` and `cap`, and the tails of `Grow` and `Stack`. Emitted
  code sets list lengths itself, so marking those is no small edit. A channel slot already taken is marked.
- A read inside rustc's prebuilt `core` of bytes that did not come through `sys::bytes`: `from_utf8` on a `Grow`
  in `host_fs.rs` and `stdin.rs`.
- A read past a literal that stays in its alignment padding, at most 7 bytes.
- Cases `build-skip` lists: there is no program to run.

## Requirement 1: the thread sanitizer (PR 3)
- It needs `-Cunsafe-allow-abi-mismatch=sanitizer`, as `core` is not instrumented.
- All tasks run on one worker thread, so it can find no race between tasks until `fiber.rs` also tells it of
  each task (`__tsan_switch_to_fiber`, without its synchronising default). 31 `agl-run` cases pass without
  that, which is therefore no evidence. A switch by itself must not count as a hand-over, or every task is ordered after the
  last and no race can show: only a channel transfer, a join, a spawn and a lock do.
- It cannot see a missing shared mark as the counts stand: an unmarked count is an atomic load then an atomic store, and
  atomics never race. Under the thread cfg the unmarked path uses plain accesses. The seeded race is a dropped
  shared mark, the bug DOC-SPEC 15 names.
- It does not model `fence(Acquire)`, which `release` uses: expect false reports there and replace it with an
  acquiring load under the cfg.

## Requirement 3
A seeded generator in the test crate emits well-typed AGL source from the shapes the spec names
(nested collections, `mut` arguments, capturing closures, values crossing tasks, views kept after
their source), with a print of every live variable after each write. Each program runs in the
interpreter, the always-copy interpreter and both sanitizer builds. CI runs a fixed set of seeds
within a time budget when `agl-llvm`, `agl-rt` or `agl-interp` changes; a failing seed becomes a case.

## Errors and recovery
PRs 1 and 2 emit no diagnostic and change no output.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| MS-1 | Which suite "every `run` case" names | `conformance/run`, the only one with a trace. The sanitizers also run `agl-run`, which has most of the compiled coverage |
| MS-2 | What "never shares storage" covers | Storage a program can write or view. Handles keep their identity; closures and `Seq` nodes, never written, stay shared |
| MS-3 | "Every value it allocated", when a value outlives its task, or two tasks own its storage at once (`0059`'s `sent`) | Storage that crosses leaves the task's ledger for the program's, which `main`'s end checks in the program itself. So no task traps for what another still holds, and a leak by either is still a trap, though it names no task. PR 4 may refine it to owners per task |
| MS-4 | A rejecting case for the loop and view rules | None: both are legal, with no code. Their `run` cases pin what the program sees |
| MS-6 | Whether a case the compiler refuses counts for requirement 1 | No: a case `build-skip` lists has no program to run, and joins once it builds |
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

## Departures (PR 2)
- A wild access goes on to the sanitizer's own handler; a report made from the runtime's had no usable stack.
- `Poller::out` lists, under the cfg, the job records helper threads or the wake pipe hold. In `agl-run/0358` a cancelled
  lookup's record was still in the pipe at exit, where the leak check cannot look: owned, not leaked. A record
  back and not freed is still reported. One whose helper could never write to the pipe is not.
- `Locked.with`'s landing pad now loads the address of the value it stores back. The sanitizer computes a
  frame slot's address, and clang `-O0` hands a pad such a value unreloaded (`save_depth` in `emit/task.rs`), so the
  trap cases of #943 read null. A plain build takes the address from the stack pointer and was right.
- The pad for a `main` error whose own `show` traps had the same fault and kept the error alive in a sanitizer build only
  (`agl-run/1134-build-main-error-show-traps`). Its release moved to a block after the pad.
- The script builds one options string for every program; the runtime's has it compiled in, the symbolizer's path included.

## Seen, not filed
None yet.

## Review
- spec-reviewer (design, 395dd8ba): fix-then-ship. 4 MAJOR fixed here (heap limit MS-5; sharing sites, so the
  rule moved to the storage; MS-3 for storage two tasks own; `0057` now changes items not yet walked in
  place), 1 MINOR fixed (`0059` reads into a viewed buffer).
- spec-reviewer (review, 272f9929): fix-then-ship. 1 MAJOR fixed (no test held the write sites to `write`:
  the suite now counts each site's copies), 1 MINOR fixed (MS-2 names the `for` loop's own copy).
- rust-reviewer (review, 272f9929): ship. 1 MINOR fixed (the mode is left out of release builds).
- spec-reviewer (design, PR 2, 54ccd875): fix-then-ship — 3 MAJOR and 3 MINOR, all taken into the note; channel slots listed as not covered until #943 merges
- spec-reviewer (review, PR 2, 0b726ce2): fix-then-ship. 1 MAJOR (reads in the prebuilt `core`) and 2 MINOR, all fixed.
- rust-reviewer (review, PR 2, 0b726ce2): fix-then-ship. 1 MAJOR (CI kept no logs) and 3 MINOR, all fixed.
- spec-reviewer (review, PR 2, round 2, 67f2a0a5): ship. One more pad misread in a sanitizer build only, fixed.
