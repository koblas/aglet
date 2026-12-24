# 940: the four memory safety checks for compiled programs

**Implements:** DOC-SPEC 15, "Memory safety is a property of the runtime", requirements 1 to 4 (rev 858).
**Pitfalls:** IMP-20, IMP-27, IMP-28. **Status:** built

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
emitter, the runtime or CI, and gives the generator its reference. PRs 1 to 3 are designed in full
here; PRs 4 and 5 were added to it as they came.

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

So `leak` is not requirement 4. It stays, as a second count kept apart from the ledger.

## Design: PR 4, counts per task (requirement 4, #813)
**The ledger.** Each counted object belongs to one ledger, and a ledger is a number: how many objects it has. A task's record
holds the task's; one static is the program's. `count::new_obj` puts an object in the running task's ledger and `count::free_obj` takes it out, so both
are the only places that change the number, and every counted object passes through both already. The object names its ledger in a 16-byte head before
its count word (`new_obj` gives the address after the head), so no layout the emitted code or the runtime knows changes.

**What a task's own value is (MS-3, kept).** What it allocated and no other task has been able to reach. An object moves to the program's ledger, for good,
at the first of these:
- a crossing walk reaches it (`count::reach`): a spawn's environment, a message, a result, a value put in a `Locked`. The walk already visits all of a
  crossing value, objects with one owner included, which it leaves unmarked;
- it gets the shared mark: a copy that replaces marked storage (`carry`, a tree's node), a channel end, a `Locked`, a socket's or file's box. So "marked"
  implies "the program's", and the walk may still stop at a marked object. A marked reader or writer later holds buffers with no mark, which stay
  the task's: right, as a resource cannot leave its task (`resource-storage-forbidden`);
- it is made to outlive its task: a channel's record, which a timer may hold, and the storage of a module constant.

**When it is checked.** In `finish`, for every spawned task, after its frames are gone, its environment and views released and its result crossed. The number
must be 0. `main`'s is checked where the program ends, after the globals go, and the program's with it: by then nothing may be left.

| A task that | Its check |
| --- | --- |
| returns, its result taken, or left and dropped later | the same: the result crossed before the check |
| is cancelled | the same: it returns `Err(Cancelled)` or a value like any other |
| traps | the same: unwinding releases what each frame holds (GT-2), and `agl_rt_views_free` its views. A cleanup pad that forgets one is what this finds. The trap's report is written first |
| runs an `io.isolate` body | the body's values are the calling task's (MS-11), so a pad in it that forgets one is found at that task's end, not at the boundary |
| is cut off by a direct exit (out of memory, native stack, deadlock) | none, as for `leak` |

**Released twice.** Freed objects wait in a quarantine with a poisoned count, as with `AGL_RT_STATS` (BK-20), so a second release or a retain is a count error
at once. Without the stats a debug build holds back at most 1,024 objects or 1 MiB, so this sees a second release that comes soon after the first. A later
one finds other bytes there, and may change them and go unseen. The suites run with the stats on (65,536 objects or 256 MiB), and the address sanitizer
holds freed memory of its own.

**What happens (MS-9).** The process ends with status 3 and one line on stderr, `agl: count error: task 3 (spawned at src/main.agl:12:5) ended with 2 values not
released`, `main` or `the program` in its place. It is not a trap of DOC-SPEC 9: the fault is the compiler's, and a program that went on after an `io.isolate`
would run on wrong counts.

**Which build (MS-10, ruled by the user on 23 Dec 2026).** `--cfg agl_audit`, the runtime's debug build since design 926. Without it no head, no ledger
and no line of this is compiled, so a program built with an installed `agl` does not run the check. That is an interim limit. Requirement 4 says "a debug
build", which means any plain `agl build`; it is to run the check once `--release` exists to drop it (#956).

**Module constants.** The first task to read one builds it, and others read it with no order between them: a race on its flag and its storage, whose counts
stay plain (found while designing this; ThreadSanitizer reports it for two tasks that read one `let`). The flag becomes a release store and an acquire load,
and the storage is marked like any that crosses (GT-7), so it is the program's. `agl-run/0231-build-constant-first-read-by-a-task` ends with a count error
without this, and route `constant` of `0205` races.

**#813.** `sim/fs.rs` takes and gives back its raw blocks through three functions of its own that count them: `fs-live` in the `AGL_RT_STATS` file, the table of
files itself given back first, since it lives to the end. Unit tests hold that a staged buffer is counted and that both suites' checks refuse a count other than 0. `sim_suite` and `build_suite` want it 0, as `live`. `sim_suite` reads a case's `build-stats` as
`build_suite` does, and one new case pins `views-peak 1` for the issue's loop: since design 926 a view goes at the end of its pass, so "one view" is one at a time.

**Seeded faults.** `crates/agl/tests/counts.rs` breaks the compiled module, which is where a wrong count would come from: a wrapper named by `AGL_CLANG` edits
the `.ll` before clang sees it, dropping one release or writing it twice in one named function. Each program must run clean unedited, and edited end with
status 3 and the line that names the task: a release missed in a spawned task, in a cancelled one, in the cleanup pad of a trapped one, in that of an
`io.isolate` body (which names the calling task), in `main`, and of a value that crossed (`the program`); a release written twice. `AGL_RT_STATS` is not set.

**Cost.** Median of 11 runs before and after, stats off, on an Apple silicon Mac:

| Program | Without `agl_audit`: time, peak | With it: time, peak |
| --- | --- | --- |
| 2 million times: a list of 3 strings, copied and pushed to | 0.90 s and 1.4 MB, both as before | 0.87 s to 1.41 s, 1.4 MB to 1.9 MB |
| 1 million inserts in a `Map` of 200,000 lists | 0.67 s and 30 MB, both as before | 0.66 s to 0.78 s, 30 MB to 41 MB |
| 100 million reads of a constant list, each copied to a local | 0.80 s to 1.01 s, 1.3 MB as before | 0.80 s to 1.01 s, 1.3 MB as before |

Without `agl_audit` the first two also retire the same instructions, to 0.01%. A read of a constant that is then retained costs about 2 ns more, as its count is now
atomic. `build_suite` and `sim_suite` together take 160 s of processor time, 161 s before, and `verify.sh` took 3 min 25 s after, with no measure from before.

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

## Design: PR 3, the thread sanitizer
`.claude/scripts/sanitize.sh thread` runs `sim_suite` and `build_suite` with the runtime and the compiled module under the thread
sanitizer. It runs every case, and counts the programs that started a task. The toolchain, the wrapper, the report files and the
rule that controls run first are PR 2's. New are `-Cunsafe-allow-abi-mismatch=sanitizer` (the prebuilt `core` is not
instrumented), `sanitize_thread` and rustc's `tsan` runtime. The unit tests start no task, so they are not run. CI runs it as a second entry of the
`sanitize` job.

**What a race is here.** All tasks run on one worker, so no two accesses ever overlap. The check is that the program would stay
right if they did: two tasks may touch the same bytes only when one handed them to the other. `races.rs` (cfg
`agl_sanitize_thread`; empty and inlined otherwise) shows each task as a fiber, and passes the flag that says a switch orders nothing. Otherwise every task
would be ordered after the last and no race could show. What orders two tasks (MS-7):

| Hand-over | From | To |
| --- | --- | --- |
| Spawn, `task.each`, `net.serve` | the spawner, once the environment and the item are marked and stored | the task's first instruction |
| End | the task's end | its `join`; whoever drops its result untaken; the end of its group, through the group's record, as an ended task may have left the list |
| Channel | the send of a message | the `recv`, `select` or drop that takes that message out. Not the slot, which moves when the ring grows, and nothing goes back to the sender |
| `Locked` | `with` putting the value back, a `read` | the next `read` or `with`. Not the drop of a handle, so the key is not the cell's count word |
| Count | the release of an owner of marked storage | whoever then frees it, or finds itself the one owner left |
| Helper thread | the task that submits a job, and the helper when it is done | the helper; the task that takes the result |

Nothing else does. In particular each task ignores the ordering the sanitizer takes from system calls: two tasks that print are not ordered.
A decision runs on the pausing task's fiber, so while one runs no hand-over is made: a timer that fires, or a helper's result read off the pipe, would
otherwise order the task that receives it after whichever task happened to pause. The task that takes the result acquires it.

**The runtime, under `--cfg agl_sanitize_thread` only:**
- **An unmarked count is a plain access.** It is an atomic load and store in the code, and atomics never race, so a missing
  shared mark could not show. `retain`, `release`, `reach` and `owners` tell the sanitizer of a plain read or write there. A marked count stays atomic.
- **`free_obj` reports a write** of the whole block, before the quarantine the suites' stats turn on, so a free races with a use that nothing orders.
- **The worker's own records are not checked**: the scheduler, wait lists, timers, channel records, the poller, sockets, the simulated
  network and files, the release worklist. Every task touches them by design, on one worker. Their modules are compiled with `sanitize(thread = "off")`.
  That does not reach generic functions of `core` used there, so those run inside `quiet`, which turns checking off for the
  call. `quiet` never wraps a retain, a release or a drop of an AGL value, but for the drop of an abandoned job in the poller.
  A channel's count of holders is a plain integer; giving one up is a hand-over, as for a count.
- **The fiber** is kept in the task's record and in `Zombie`, and passed on when the stack goes. It is destroyed late: the sanitizer forgets a destroyed fiber's accesses
  once about 32 more have come and gone, so ended ones are kept until live and kept together pass 6,000 (the sanitizer allows 8,128). The switch to it is inlined into the function that
  switches stacks. LLVM records a function's exit on the fiber then current, so a helper of its own took a frame off the next task's
  empty record, which crashed the program.

**A race it found.** `owners`, the test that lets storage be written in place, read a marked count with no ordering. A task that finds itself
the last owner then writes with nothing ordering it after the other task's last read. One worker hides it; several would not.
`agl-run/1068-build-locked-trap-in-task` reports it. Fixed for every build: a marked count of one is read again, acquiring (MS-8, amends GT-7). Acquiring at any count would order tasks that still
share the storage and hide their races.
`release` reads the count again, acquiring, where it had a fence, which the sanitizer does not model. So the code checked is the code shipped.

**It must be able to fail.** `AGL_SANITIZE_BUG` names the fault, and an argument the route, in a new case,
`agl-run/0205-build-storage-crosses-every-way`; without arguments it takes every route. Each must be reported, and the case with no fault must not:
1. `unmarked`: nothing gets a shared mark, the bug DOC-SPEC 15 names. Once per route: `spawned`, `sent`, `locked`, `each`; `nested`, a list moved with one owner whose
   items have two; `written`, storage pushed into a list that is marked already, and `queued`, `heaped` and `cached`, into such a `Deque`, `Heap` and `Lru`; `copied`, a copy that replaces marked storage (`carry`).
   A task's result needs no route: an ended task holds nothing, so what another task shares with a result crossed some other way.
2. `no-hand-over`: a send the sanitizer is not told of. Were a switch taken for a hand-over, this would be silent.
3. `written-shared`: `owners` says 1 for storage two tasks hold, so it is written in place. The report must name a function of the
   compiled module as the place of an access.
4. `relaxed-owner`: the race above, in `1068`.
5. `free-shared`: storage freed while another task reads its items, not its count.
6. `forgotten`: an unordered pair of accesses with 100 tasks started and ended between them.
7. `timer`: an unordered pair where one task's pause fires the timer the other waits for.
8. `handles`: an unordered pair where the first task then drops handles of a `Locked`, and the second reads it before its access.
9. `worked`: an unordered pair where the first task then pushes and pops 20,000 times on a list of its own.
10. A module of a few lines, two system threads that store to one global: reported through the wrapper, and *not* without the attribute.

The case also sends five fresh lists into a channel of capacity 8 before one is received, which grows the ring and must not be reported.

The script also fails when no program of a suite started a task, and prints how many did. The runtime appends to a file, compiled in, when the first task of a program starts.

**Tried first**, as a prototype at `e6bf5a2b`. On macOS arm64 the first run gave 41 kinds of report; all but the race above were the worker's
own records or a hand-over not yet marked. Linux arm64 had four kinds left after macOS had none: the standard-input record, a socket's close, and
a deadlock's exit while its fiber ignored accesses. As built, both suites pass on both systems with no report: 620 programs, 160 runs of which started a task,
and every control does what it should. CI's own clang and x86-64 are first tried by the PR.

**Not covered:**
- An order of events the run did not take. A race shows only if both accesses happen in the run and nothing in that run ordered them: a `Locked` that
  one task used and the other then read orders all that came before, though another schedule might not.
- What a task did long before. The sanitizer keeps a bounded record of each task, set to its largest (`history_size=7`). A pair where the first task then
  pushed and popped a list 30,000 times is reported, one with 50,000 is not.
- An access followed by more than about 250 later task starts, once the second task has taken anything from one of those later tasks. The sanitizer has some
  255 numbers for tasks and gives a used one to a later task, whose hand-over then seems to cover the first task's work too. Measured with a first task that
  had ended and later ones that were joined: reported after 250, silent from 255. A living first task and other hand-overs were not measured.
- The worker's own records, above. Several workers would need them guarded; this check will not say where. Two known: the plain holder counts of a channel and a
  socket, and an abort that closes a socket the other half is reading.
- Helper threads: the poller and the lookup jobs are not checked, and their hand-over is told, not observed.
- Memory the runtime frees and gives out again: the new block starts with no history.
- A read inside rustc's prebuilt `core`, as in PR 2.
- A task's use of another's stack is seen only while both stacks are mapped.
- Cases `build-skip` lists.
- `Slots`, by both sanitizers: `remove` leaves the entry in the table's live block, and a later `add` uses it again. A stale typed id is refused by its
  generation, which is a check of the program, but a stale pointer into the entry reads the next value with no report.

## Design: PR 5, generated programs (requirement 3)
**Where.** `crates/agl/tests/gen_suite/`, a test target of its own: the generator, the three runs, the shrinker. Nothing in the compiler changes for it, and it
adds no language rule, so no conformance case starts red. A case comes only from a real bug it finds.

**A program is a list of operations.** An operation is a kind, a number of its own, and the operations inside it (a block, a loop, a closure's or a task's body).
Rendering gives AGL source: each operand is picked by the operation's number among the variables of the right type then in scope, or built from nothing when there is
none. So every subset of the operations renders to a well-typed program, and shrinking is deleting operations. Functions are lists of the same kind; a call picks among
those that remain. Imports and `let _` follow from what was rendered. One seed gives one program and is also the seed of its simulated `Io`.
A program the checker or the link refuses fails the suite, never a skip.

**What the operations cover:**

| Shape of DOC-SPEC 15 | Operations |
| --- | --- |
| Build | Literals, `f""` text, lists, tuples, `Option`, records, sum types, all nested, up to 3 deep; a recursive record and a recursive sum, whose fields are boxes of their own; `List`, `Map`, `Set`, `Deque`, `Heap`, `Lru`, `SortedMap`, `SortedSet`, `Slots`, `Bytes`. Most content comes from run-time numbers; some is a literal, static storage that every operation must also skip rightly |
| Share | A copy, a field, an item, a value stored in several places, a module constant's copy, the same storage twice in one value |
| Change | Every member with `mut self`, and `read_into` for `Bytes`, on a variable, a field and a field of a field, one behind a box included; assignment; loops that grow a table past 3, 6, 12 and 24 entries, empty it, put it back in walk order, or change it while it is walked |
| Take apart | `match`, `guard let`, `while let` and destructuring, whose names borrow from a place that the body then assigns over |
| `mut` arguments | Functions with one or two `mut` parameters beside read ones, called with a variable and with a field |
| Closures that capture | Called twice, stored in a list, passed on, given to `map`, `filter`, `fold`, `sort_by`; the captured variable is changed after |
| Values that cross | A spawn's capture, a message, a result, a `Locked`, `task.each`; a task cancelled; a send that waits, then goes through, is cancelled or finds the last `Receiver` gone; a `select` arm not chosen; a result `within` discards |
| Handles | A `Sender` copied into a record, a list or a closure, then assigned over or dropped, while a task receives until `None`: the close is the one release a program sees |
| Views | Slices of `String`, `Bytes`, `List`, and an unfinished `Seq`, kept in a value or returned while the source is assigned over or ends |

**What is printed.** After each write, every variable in scope: `string.debug`, and for a table its walk too, as `string.debug` sorts it. A read of every variable after every
write would leave no value an early last use, which is where the emitter moves instead of counting (`own.rs`). So an operation may retire a variable: its last use is then an
argument, a stored item, a captured value, a result, or a use on one path only, and from then on it is not printed.

**Ways out.** Values are also released on the paths a program rarely takes, so an operand may itself fail (`?`) or trap while its
siblings are already built, a block may have a `defer`, and it may end with `break`, `continue`, an early `return`, an `Err` through `?`, or a trap under
`io.isolate` that depends on a run-time number.

**Tasks.** Both sides read and write the storage between the spawn or the send and the `join`, with switch points between: a join at once would order everything, and the
thread sanitizer would see nothing. No program can deadlock, by construction: a send that may wait has a receiver that takes all, a cancel or a deadline, and a `Locked` body
takes no other lock.

**The runs.** Each program goes through `agl_check::lower_package` in memory, then:
1. `run_main_simulated` in the test's process, as `sim_suite`;
2. the same in a child, this test binary run again, which calls `always_copy()` first. The mode cannot be left again and the shrinker needs both. The child also
   reports the mode's own count of storage with a second owner, which must stay 0, and how many copies it made, which over a set of seeds must not be 0;
3. the compiled simulated build with the same seed, through `AGL_CLANG`, `AGL_RT_STATS` on.

Status, stdout, stderr and trace must be the same in all three, and `count_failure` must find nothing. The heap limit is lifted in both interpreter runs (MS-5). Under
`sanitize.sh` a report also fails its program.

**A failure** names the seed, what differs and the command that repeats it, and prints the shrunk program. The shrinker deletes operations while the program still fails in the
same way (the same file differs between the same two runs, the same count error, or a report), within a bounded number of tries.

**How many (MS-13, MS-14).** `AGL_GEN_SEEDS` is a number, or a range `from..to`. Unset, `cargo test` runs a small set. `sanitize.sh` runs the larger, fixed set in both of its jobs, which CI
starts on every pull request with no path filter. So a change in lowering runs it too, which can alter the retains and releases as well as the backend can. The set is a count and
not a time: a slower machine must not check less unseen. `sanitize.sh address|thread generated [seeds]` runs the generator alone, without the controls and the other
suites. That is the command a failure under a sanitizer names.

**The generator is checked.** Over the fixed set every operation and every type must have been executed, not only rendered: an operation adds itself to the program's output. A set of
seeds must also catch a planted fault of each class, or the suite fails:
- in the plain suite, a retain and a release left out of the compiled module, as `counts.rs` does it; the release also shows that the shrunk program is small;
- in `sanitize.sh`, by the runtime with faults: `in-place`, new, where `owners` answers 1 for any count and a write shows through another name, by output alone; with the thread sanitizer
  `unmarked`, `unmarked-into`, `unmarked-copy`, `written-shared` and `copied-count`.

**Kept out**, in one list in the generator, each with its reason:
- text past 1 GiB (HM-17) and heap limits (BK-24, MS-5): sizes are bounded;
- native stack overflow, which the interpreter traps differently (BK-11): recursion is bounded;
- files, sockets and other resources, but for a simulated file that `read_into` reads and one a task takes: their one owner is checked before a program runs, and the suites hold them;
- text of a `Float` from `libm`, whose last bit varies (SR-18): no such member is used;
- what the link refuses (`conformance/agl-run/build-skip`; #788, #435): no such form is rendered;
- the real `Io`, whose tables draw their own seed;
- the items of a `Seq` in a tuple, a record or a table: programs walk them, but no variable's line shows them. Of a list or an `Option` of `Seq`s it
  shows the first items, of another table that holds one its keys or its length.

Tables that hold `Sender`s stay in, though the modes release a dropped table's entries in opposite orders (design 962): the scheduler lists ready tasks by number, so no trace differs.

**Not found by it:**
- a count too high for a while, which copies where a write in place was due: the output is right, so only the copy counts of `work.rs` see it;
- a wrong move decided in lowering, which all three runs share.

## Amendment: loops (#981)
**Ruled by the user, 24 Dec 2026:** what a `for` pattern does not name is released when the pass ends, in every `for` loop, whoever else holds the collection (MS-15). `let _ =`, `let`,
`guard let` and `while let` stay as they are: at once (`agl-run/0255`).

Measured on `main` with three channels per loop, each `Sender` in an item: `agl run` released an unnamed part as the pass began when the loop alone held the list or the map; the interpreter
that always copies did so whoever held it; a build did so when the pass ended. A second difference showed, also for a part with a name (MS-16). When the body puts another value in the
variable on a **later** pass, the items of the passes before went at once in the interpreter that copies and in a build's `Map` loop, but in `agl run` and in a build's `List` loop only when that pass ended: the
loop still held the whole shared list.

**Rule.** A loop holds, of the collection, the item of its pass and those to come. The item's hold ends with the pass, on every way out of it. So:
- `agl run` keeps, beside the pattern's bindings, each part of the item the pattern does not name (a `_`, or a field that `..` leaves out), and lets go of them after the bindings. Only those
  parts: a second owner of a named part would make a change to it copy. No item holds a resource (DOC-SPEC 10, resources, rule 6), so no abandon action runs here.
  A loop over `Data` keeps nothing extra (`Stmt::ForEach { release }` is `ItemRelease::Unseen`): no program can tell, and it would make a pass over strings a third slower.
- **Items already passed.** A loop needs a list of its own only when a program could tell: its items can hold something whose release is seen (their type is not `Data`; one the checker does not know counts as
  such), and what holds the collection may let go of it during the loop. That is when the body assigns, passes `mut` or gives away the place the header reads (`xs`, `b.items`), one it is in (`b`) or one in it, but not one beside it (`b.n`); or when the header is not such a
  place (`f(xs)`, `if c { xs } else { ys }`). Where the header goes through a `?` or a widening, the place is the one before it. In any other loop the place outlives the loop, and nothing is copied. Lowering decides it
  once, for the interpreter and the build: `ItemRelease::WithPassAlone`, else `WithPass`; types are concrete there, generic functions included.
- With `WithPassAlone`, a collection that is still shared is replaced by the loop's own copy of the items: in `agl run` after the first pass, so a loop that leaves at once pays nothing (#123); in a build before it, as its `Map` loop
  does today for every such map. The build's `Map` loop now copies only with `WithPassAlone` too, and otherwise walks the table in place.
- A build's loop that lets go of items owns its list alone from before its first pass, one its header made included. `agl_rt_list_passed` turns what is left around after the first pass, and each later pass takes the
  last element, so a loop takes time linear in its items.
- **`@noalloc`.** NA-9 says a `for` over a list does not allocate. What is left that does is a `WithPassAlone` loop over a shared collection: the copy a change to a shared value makes (DOC-SPEC 10, Copies table),
  only made by the loop, as the body lets go of what the loop walks. Before this change every `Map` loop of a build over such items allocated.
- A `Seq` holds its source while it is walked, as a variable would, so a `Sender` in the source of `ends.seq()` goes with the loop, not with its pass, in all three modes, as before. The part of the item itself
  follows the rule, though no program can tell while the source holds it. This is our reading, not part of the ruling. The same holds for the walks of a `Deque` and the sorted types, which a `for` reads only through `.seq()`. No `Set` item can hold a handle.
- **An exit past a `defer`.** A build ran the deferred calls of every block an exit leaves and only then released what the inner blocks and loops held, so a call deferred outside a loop still found its items held. It
  now goes block by block from the inside out, as `agl run` does (TK-10, BK-29): each block's calls, then its releases, the temporaries of the statement left half done and the loops in it included, before the calls
  of the next block out.

**Cases**, all in `conformance/run`, so in all three modes: `0113-loop-keeps-unnamed-part-for-its-pass` (each source, and each way out of a pass), `0114-loop-lets-go-of-passed-items` (early exits over a shared list included), `0115-exit-releases-before-outer-defer`,
`1004-loop-unnamed-part-deadlock` (the issue's program: list in the header), `1006-loop-unnamed-part-of-variable-deadlock`.

**The generator** gets loop patterns that leave a `Sender` unnamed, over a header's collection, a variable's, and one the body assigns over on its first or a later pass. Some of these loops leave early with `break`.

## Errors and recovery
PRs 1 to 3 emit no diagnostic and change no output.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| MS-1 | Which suite "every `run` case" names | `conformance/run`, the only one with a trace. The sanitizers also run `agl-run`, which has most of the compiled coverage |
| MS-2 | What "never shares storage" covers | Storage a program can write or view. Handles keep their identity; closures and `Seq` nodes, never written, stay shared |
| MS-3 | "Every value it allocated", when a value outlives its task, or two tasks own its storage at once (`0059`'s `sent`) | Storage that crosses leaves the task's ledger for the program's, which `main`'s end checks in the program itself. So no task traps for what another still holds, and a leak by either is still a trap, though it names no task. PR 4 may refine it to owners per task |
| MS-4 | A rejecting case for the loop and view rules | None: both are legal, with no code. Their `run` cases pin what the program sees |
| MS-6 | Whether a case the compiler refuses counts for requirement 1 | No: a case `build-skip` lists has no program to run, and joins once it builds |
| MS-5 | The heap limit in the always-copy mode | Lifted. The limit counts bytes this mode spends by design, and no `run` case expects `OutOfMemory`; one that did would have to be judged by the other two modes alone |
| MS-13 | What starts the generator: "every change to the backend or the runtime" | Every pull request, as the sanitizer jobs do. A path list would miss lowering, the checker's own rewriting and the standard library |
| MS-14 | How many programs "generated" asks for | A fixed set of seeds in CI, so that one tree always gives one answer; a longer run by hand, with `AGL_GEN_SEEDS` |
| MS-7 | What orders two tasks, so that an access by each is no race | Spawn, end (to a join, the drop of an untaken result, or the group's end), a channel transfer, `Locked`, and the release of a marked count. Not a switch, a cancellation or output, which carry no storage |
| MS-8 | Whether the test for in-place writing must order (GT-7 is silent) | Yes: a marked count of one is read acquiring, so a write in place comes after every other owner's last use |
| MS-9 | What "traps otherwise" is, for a fault that is the compiler's | The process ends with status 3 and `agl: count error: …`, as a count that goes wrong already does (BK-20). No isolation boundary stops it, as for a native stack overflow |
| MS-10 | What a debug build is, while `agl build` has no `--release` (#636) | Ruled by the user, 23 Dec 2026, as an interim limit: a debug build of `agl` itself (`agl_audit`). Any plain `agl build` once `--release` exists (#956) |
| MS-11 | Whose values an `io.isolate` body's are: DOC-SPEC 9 says it runs "as its own task", and the build runs it in the caller's (TK-12) | The calling task's. The check at that task's end covers them. A check at the boundary would have to tell the body's result and what it sent from what it forgot |
| MS-12 | When a queued message is released once no `Receiver` is left. DOC-SPEC 10 says values cannot form cycles, but a queued message may hold a `Sender` of its own channel, and then each keeps the other | Ruled by the user, 23 Dec 2026: with the last `Receiver`, as no one can take it. That breaks every such cycle, as no message holds a `Receiver`. A program can see it: a `Sender` in the message goes then, not with the channel, so an asker whose request was never taken gets `None` where it waited for ever. Both `agl run` and a build. DOC-SPEC 10 and 11 still need a sentence for it, which the user writes |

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

## Departures (PR 3)
- One guard, `races::mine()`, in place of `quiet`: until it is dropped nothing is checked and no hand-over is made. A decision holds it, and so does
  `Stdin::step`. It raises the sanitizer's own count of ignores, which each fiber and thread has, so a helper thread that runs meanwhile still hands over.
- A task's end is also handed to whoever drops the value it left: `cancel` after the end, or the last handle's release. The table names only `join` and the
  group. Route `dropped` of `0205`, which no fault goes with, reports a race without it.
- A socket's count of holders gives and takes nothing: its record, watch and close are the worker's and unchecked, so an order there could only hide a race.
- A process exits on a fresh fiber, which ignores nothing, so an exit from anywhere needs no balancing.
- `unmarked` as a control asks for one report that names both functions of the route. The closure's own count races on every route, so "a race" proved nothing.
  For the same reason `written` and `copied` have faults of their own, `unmarked-into` (`agl_rt_mark_into`, and `store` in `tree.rs`, which marks the entries of a tree itself) and `unmarked-copy` (`carry`), with every other
  mark in place. `copied` goes through a box inside a box: elsewhere the emitted code marks the copy again, and leaving out `carry` alone shows nothing.
- Found when `main` brought in `Heap` (`run/0088-queues-cross-tasks`, Linux only): a shared tree node was copied with its count word, which its other
  owner changes atomically, and the copy's count then written over it. `Map` and `Set` had it too. The copy now starts after the count, as for lists and
  boxes. Fault `copied-count` puts it back, on route `heaped`, and on `cached` for the index of an `Lru`. macOS missed it: its sanitizer ignores a `memcpy` unless `ignore_interceptors_accesses=0`,
  now set, so the control holds that too.
- `free-shared` makes the release of a marked count order nothing, and reports the free of the items alone, so the count word cannot be what races.
- Each mechanism was broken once to see its control go silent: a fiber destroyed at once (`forgotten`), a decision that hands over (`timer`), a switch that orders
  (`no-hand-over`). The last needed two changes: a task that ignores ordering ignores the switch's too, so the flag is a second guard.
- The wrapper names the file for started tasks in the compiled module, not in the runtime, so one archive serves both suites. It counts runs, not programs.
  It also makes private functions internal: with no symbol, a report gave a closure the name of the function before it.
- 5,000 live tasks (`0184`) take 1.8 GB, against 90 MB without the sanitizer; 20,000 tasks one after another, 6,000 of them kept, 360 MB. So the bound stays.

## Departures (PR 5)
- **Bugs found and fixed here.** A build leaked the new item of a `List.replace` past the end (`agl-run/0247`), and each item of a recursive type
  that `Seq.unfold` or `Seq.filter_map` gave (`agl-run/0248`): such an item is a box, and only what the box held was moved out. Reading for the same mistake
  elsewhere found a third, the `Ok` of a recursive type when its `Result` is widened (`agl-run/0249`); the generator now has a helper that widens one.
  A build kept what `let _ =`, or a `_` inside a pattern of a `let`, a `guard let` or a `while let`, does not name to the end of the block, so a `Sender` in
  it closed late and its receiver waited for ever (`agl-run/0255`). A loop over a `Map` variable that the body assigns kept every entry it had passed until
  it ended (`agl-run/0256`).
  `Cell(old: None, ..c)` shared the box of a field it did not name without counting it, when the field's own type holds no count (`Cell<Cell<Int>>`), so the box was
  freed twice (`agl-run/0257`). Seed 3383 of a long run found it; no seed of the fixed set does.
- **One difference left, for a ruling (#981, MS-15).** When a loop lets go of what its pattern does not name. Settled since: see *Amendment: loops*.
- **A missing mark, not a race.** The simulated files' bytes are the worker's record, as the table that holds them, but libc's copy into them was checked
  (`run/0112`). Those copies are now made under `races::mine()`. What they copy from is checked where it is borrowed: `sys::bytes` tells the thread sanitizer of a read
  of the whole text, which also covers the reads of the prebuilt `core`. Control `text` of `0205` holds it.
- `in-place` is compiled out under the thread sanitizer, where asking for the fault's name filled the short record it keeps of a task.
- **A step that never ends.** Each step of a program (write, lower, interpret, copy, build, run) has 60 s; past that the suite ends and names the seed and the step.
- **Late releases.** One operation (`passes`) walks the ends of several channels, and each pass waits until the channel of the pass before it has closed. Without it,
  a loop that kept every item to its end was not caught.
- Not caught by any seed: a copy of a shared ring that does not carry its mark (`deque.rs`), since the emitted code marks the copy again.
- A program prints no tag from a closure that has no `Io`, so such an operation shows only through its result.
- No variable has a type that holds a `Result`: a value that holds one may not be discarded.

## Seen, not filed
- `match [1] { xs is Short => … }`, where `Short` is a refinement: `agl check` accepts it, `agl run` stops with "internal error: a binding with no name".
- The link refuses a `Sender<T>` in a generic record (`type Held<T> = { tx: Sender<T>, note: String }`), which checks and runs.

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
- spec-reviewer (design, PR 3, 6256d1e0): fix-then-ship. 6 MAJOR and 1 MINOR, all taken into the note.
- spec-reviewer (review, PR 3, 00285dfe): fix-then-ship. 3 MAJOR: the drop of a `Locked` handle ordered tasks, fixed with control `handles`; too short a
  record of what a task did, fixed with control `worked`; the reach past ended tasks was overstated, now as measured. 1 MINOR fixed (MS-8 names the fence).
- rust-reviewer (review, PR 3, 00285dfe): fix-then-ship. 1 MINOR fixed (a control's pattern for a function that is not there matched any report).
- spec-reviewer (design, PR 4, 0949d15a): fix-then-ship. 3 MAJOR fixed here (no case for a constant; `io.isolate` bodies, now MS-11; the claim for a late second release),
  3 MINOR fixed (cases for each row; the suites' text for status 3; the trap's report first). A prototype of the ledger stopped no program of the suites.
- spec-reviewer (review, PR 4, eead83cb): fix-then-ship. 1 MAJOR: a real leak older than this PR, a queue that holds a `Sender` of its own channel (now MS-12,
  `run/0099-queue-goes-with-last-receiver`); 2 MINOR: views left by a task that returned were not seen, and no seeded double release of a crossed value.
- rust-reviewer (review, PR 4, eead83cb): ship. 1 MINOR: no deadline on the programs of `counts.rs`. All fixed in this PR.
- spec-reviewer (design, PR 5, b61b22e0): fix-then-ship. 7 MAJOR and 2 MINOR, all taken into the note: shapes left out (boxes, patterns, siblings held at an exit, sends that wait, handles,
  `read_into`, literals), and a self-check of one class of fault only.
- spec-reviewer (review, PR 4 round 2, aa09d44f): ship. rust-reviewer (the same): ship.
- spec-reviewer (review, PR 5, 869fd27c): fix-then-ship. 3 MAJOR (no `Slots` changed after a copy on one variable; no walked list of `Sender`s; the new mark
  hid a race on what is written to a simulated file) and 2 MINOR (no `Result` values; a variable that holds a `Seq` inside is not printed).
- rust-reviewer (review, PR 5, 869fd27c): fix-then-ship. 4 MAJOR (three self-checks that could pass and test nothing; no deadline but for the build) and 2 MINOR.
- spec-reviewer (review, PR 5, round 2, 096ef3d6): ship. MS-15 now names a map too.
- rust-reviewer (review, PR 5, round 2, 096ef3d6): fix-then-ship. 1 MAJOR fixed: a panic left its step on the watchdog's list, which then hid it; a panic is now a failure
  like any other, with its seed.
- spec-reviewer (design, #981, 646dfa00): fix-then-ship. 3 MAJOR (the copy against `@noalloc` and the cost of read-only loops: now only where the body can let go of what is walked; missing sources, exits and items: added to the cases), 3 MINOR, all taken into the note.
- spec-reviewer (review, #981, 313f39cf): fix-then-ship. 1 MAJOR fixed in this PR (a build ran an outer block's deferred calls before it released the pass's item; now BK-29, `run/0115-exit-releases-before-outer-defer`),
  1 MINOR fixed (NA-9 points at MS-16).
- rust-reviewer (review, #981, 313f39cf): fix-then-ship. 2 MAJOR fixed in this PR (quadratic time over a list the loop owns, and a copy made where only a field beside the walked one changes; no early exit over a copied list in the cases).
- spec-reviewer and rust-reviewer (review, #981, round 2, a1824f8e): ship, both.
