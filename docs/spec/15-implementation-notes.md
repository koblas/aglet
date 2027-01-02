# 15. Implementation notes

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

This section is advice, not specification. Sections 1 to 14 define conformance; an implementation may differ from the notes here.

**Pipeline.** Lex, then parse to a lossless syntax tree that keeps comments. Resolve names. Check types with local, bidirectional inference; signatures are annotated, so there is no inference across functions. Run the flow checks: exhaustiveness, second-class values, exclusivity, linearity and intervals. Lower to a typed, desugared intermediate form. The interpreter and the LLVM emitter both read that form.

**Build order for Phase 1.**

1. Lexer, parser and formatter. Test that formatting is idempotent.
2. Name resolution and modules. Type checking for sections 4 to 7 without generics, then generics and interfaces.
3. An interpreter for pure code, and `agl test` with `t.equal`.
4. Flow checks from sections 7 to 10.
5. The simulated `Io`, tasks, channels and the seeded scheduler.
6. Intervals, refinements, contracts, generators, `t.forall` and laws.
7. Diagnostics: JSON, fixes, the foreign-idiom catalog, `agl explain` and `agl guide`.
8. `agl api`, `agl query` and the test cache.

**Interpreter.**

- Walk the intermediate form. Favor simple code over speed; the interpreter exists to run tests.
- Keep an explicit frame stack per task, so that a task can suspend at any switch point without a host thread.
- Represent values as reference-counted trees and update in place when the count is one.
- The simulated world is a timer heap, a map from path to bytes, a map from host name to handler, and a SplitMix64 generator.
- Enforce a call-depth limit and a heap limit, so that both resource traps are clean and can be isolated.

**Compiled backend: LLVM.** The target is LLVM. The compiler lowers the intermediate form to LLVM IR, the portable assembly language that LLVM defines, and an LLVM compiler turns that into native code for each platform. This path is to be proven in the spike phases, before Phase 2 commits to it. An earlier draft emitted Rust source and ran the Rust compiler. The user set LLVM as the target on 8 December 2026.

Three things follow that the Rust emitter used to supply for nothing, and the spike has to show each one working:

- **Suspending a task.** A function with a second-class or resource parameter must be able to stop at a blocking operation and resume. Rust's `async fn` did this. With LLVM the compiler does it itself, with LLVM's coroutine support or with a stack for each task.
- **Generics.** The compiler makes one copy of a generic item for each set of type arguments before it emits IR.
- **Counts, checks and release.** The compiler inserts the reference-count operations, the overflow checks and the calls to abandon actions. LLVM's overflow intrinsics give the checks directly.

The table below gives each lowering in LLVM terms. The spikes (#696, #699) proved the rows that are not obvious with hand-written IR on arm64 macOS, arm64 Linux and x86-64 Linux.

| Source | LLVM |
| --- | --- |
| Function with a second-class or resource parameter | A plain function on the task's stack. A blocking operation is a runtime call that may switch stacks and return on another worker |
| Pure function | A plain function |
| Loop with no switch point in its body, in any function | Checks the task's preemption flag once per strip of at most 4096 iterations, and drops the check where the interval proves the trip count small |
| `Int` | `i64`, with `llvm.sadd.with.overflow.i64` and its siblings branching to the trap call. The check is dropped where the interval proves the result fits. The overflow intrinsics cover only `+`, `-` and `*`: negation, `abs` and `pow` check against the minimum by a compare. `/` and `%` test the divisor for zero and for `MIN / -1` before `sdiv` or `srem` (both are undefined in LLVM there, and raise SIGFPE on x86-64), giving the trap or the result section 4 says (`MIN % -1` is 0). A shift by the width or more gives 0, or all sign bits for a signed right shift, through a compare and `select`, since LLVM gives poison |
| `Int8`, `Int16`, `Int32` | `i8`, `i16`, `i32`, with the signed overflow intrinsics of that width and the same checks as `Int` |
| `UInt8` to `UInt64` | `i8` to `i64`, with the unsigned overflow intrinsics (`llvm.usub.with.overflow` traps below zero). A conversion is `sext`, `zext` or `trunc`, with a range check where it can lose a value |
| Refined integer, of any width | Its base type. Where a value enters the type, the refinement is checked with a compare that branches to the trap call. Inside the type, the interval drops overflow and bounds checks |
| `Float`, `Float32` | `double`, `float`. `==` and the order are section 4's total order, in which NaN equals NaN, so they are not a bare `fcmp oeq` or `olt`: an unordered compare handles NaN |
| `Bool` | `i1` in registers, `i8` in memory |
| `String`, `Bytes` | `{ ptr, i64 offset, i64 len }`, a view of a counted buffer. `slice`, `trim`, `split`, `lines`, `to_bytes` and `to_string` make a new view of the same buffer |
| `List` | A pointer to a counted buffer `{ count, len, cap, elements }`. A mutation writes in place when the count is one and copies the buffer once otherwise. A `push` into a full buffer that has one owner grows it in place |
| `Map`, `Set` | A hash table in one counted buffer, hashed with a seed chosen when the process starts, or taken from the test’s seed. An insert or a removal updates the table in place while its count is one. A shared table is copied whole before the first write, which section 10's copy reports show. The order of a walk must not follow insertion order or hash order in a way a program could learn. A hash trie, which shares structure between holders at some cost to lookups, is the alternative for the spike to measure. `collections.SortedMap` and `SortedSet` keep the earlier design: an ordered tree of counted nodes, wide enough that a node fills a cache line or more, with path copying. `pop` must not search from the first slot, which makes a drain quadratic, nor from where the last one stopped, which crowds the table when inserts come between. It looks at slots a large fixed step apart until one is in use, and moves a nearly empty table to a smaller one |
| Record, tuple | An LLVM struct, inline in whatever holds it |
| Sum | A tag and a payload sized for the largest variant. `Option` of a pointer uses null for `None`. A recursive position is a pointer to a counted box |
| Read parameter | A borrow: by value in registers when small, otherwise a pointer. No count changes |
| `mut` parameter | The address of the caller's slot. The callee may replace the buffer in it after a copy or a growth |
| `take` parameter | The value. The callee owns that reference and releases it |
| Interface | As a bound, nothing of its own: generics are copied for each set of type arguments before IR, so the method call is direct. As a type, a record with one function value per method, and the call goes through it |
| Capability | A pointer-sized handle to its scope, passed as an ordinary argument. It is second-class, so it is never stored or counted. A capability type is passed as its parts, one handle each. That form has not been built or measured |
| Counts | Inserted and optimized on the compiler's intermediate form, where ownership is known. A read parameter or a borrowed cursor takes no count. A handle (`Sender`, `Receiver`, `Locked`, a resource) is released at the end of its scope, never at its last use, because a program can see the release: the last `Sender` closes its channel. The count's top bit marks storage that has crossed tasks. Each count operation tests it and takes the plain path or the atomic one |
| Value crossing tasks | A value crosses as a message, a capture, a task result, a value stored into or read out of a `Locked` cell (`with`, `read`, `locked()`), and an input or result of `par_map` (section 10 rule 4). Moved when it has one owner, and its own count is not touched. Storage with several owners is marked, together with everything it reaches. Nested storage that has another owner in the sending task is marked even when the value moves. A write in place into marked storage marks what it stores, so everything marked storage reaches stays marked |
| `Sender`, `Receiver` | A counted pointer to the runtime's channel, marked at creation |
| `Locked` | A counted pointer to a runtime cell holding a lock and the value, marked at creation. `with` and `read` run the share function on what they store and return. A trap inside `with` reaches the call's landing pad, which stores the value as the body left it and unlocks before the unwind goes on (section 11 rule 2) |
| Task group | A runtime spawn call that takes an entry function and a heap environment. A spawn that cannot map a stack raises `OutOfMemory` in the spawning task. `group` and `task.each` are catch points: a trap from the body is caught, and the unwind ends there. Ordinary code then cancels the children, waits for them, and raises the trap again in the opener |
| Trap | An unwinding exception with a typed payload, caught at the task's entry, at each isolation boundary and at the group catch points. A switch point never appears on a cleanup path. `OutOfMemory` is raised the same way, by the runtime's allocating calls, which are therefore `C-unwind`. `Trap.trace`'s call stack is taken when the trap is raised (not shown by the spikes) |
| Return trace | Sixteen 32-bit site indexes and a count, stored inline in the `Err`. A `Result` too large for registers is returned through `sret`, and `?` passes the caller's slot down, so a trace is never copied on the way up between results of the same type; a widening `?` copies it once into the wider `Err`. The sites resolve through a table the compiler emits |
| Resource | Its normal exits call its finishing method. On a failure exit, a `?` or the frame's cleanup landing pad, it runs its abandon action |
| `select` | One runtime call over the arms. It locks the channels in address order and returns the arm taken |
| `defer` | The call is emitted inline at each normal exit of its block, in reverse order. A `?` exit and the cleanup landing pad run abandon actions instead. A failing deferred `?` skips the calls deferred before it and abandons their resources. No list is kept at run time |
| Calls into C | A `foreign fn` with no capability parameter runs on the worker's OS stack. One with a capability parameter may block, so the task hands the call to a blocking thread and waits for it as on a channel (section 8 rule 4; not shown by the spikes) |
| Large frames | Probed (`"probe-stack"="inline-asm"`), so a frame larger than the guard page reaches the guard first |

A compiled program counts call depth and traps StackOverflow at the package's calls limit, as agl run does, so their output matches (ruling of 11 December 2026, #710). Running out of native stack before that limit hits the task's guard page and ends the process. It does not stop at an isolation boundary, because the frames it would abandon could not release what they hold. The release notes say so. The user chose this on 10 December 2026, after the spike (#696) showed that ending only the task leaks its counted values and leaves its abandon actions unrun.

**Lessons from Go's runtime.** The concurrency model here is close to Go's: cheap tasks, channels, `select`, and blocking calls that are written as plain calls. Go's implementation history shows what to copy and what to avoid. The user asked for these to be recorded on 8 December 2026.

| Area | What Go learned | What to do here |
| --- | --- | --- |
| Task stacks | Segmented stacks caused a performance cliff when a hot call crossed a segment boundary. Go replaced them with stacks that are copied to grow, which needs the compiler to know every pointer into the stack | Do not use segmented stacks. Copied stacks are hard on LLVM, which does not readily give precise stack maps. Use a fixed stack for each task that reserves address space and commits it lazily; stackless coroutines are the fallback (question 1 below) |
| Scheduler | A work-stealing scheduler with a run queue for each worker and the network poller built in. A blocking system call hands its worker's queue to another thread | Take the same shape. Section 8 already sends a foreign call that holds a capability to a blocking thread |
| Channel handoff | When a receiver is already waiting, the sender copies the value straight to it, and the receiver runs next | Do the same. `g.lines` puts a channel between each reader and its consumer, so this path is hot |
| `select` | All the channels involved are locked in one fixed global order, so that two selects cannot deadlock each other. They are polled in a shuffled order for fairness | Lock in a fixed order. The random choice among ready arms is already in section 11 |
| `defer` | Deferred calls were slow while they were heap-allocated records, and became fast when the compiler emitted them inline at each exit | A `defer` here belongs to one block and is fully known at compile time. Always emit it inline; keep no list at run time |
| Removing checks | The compiler proves ranges to remove bounds checks | The checker already computes intervals. Pass them to code generation to drop overflow and bounds checks |
| Calls into C | Small stacks force every C call to switch stacks, which costs tens of nanoseconds | If tasks run on small stacks, foreign calls pay this as well. It weighs on the choice of stack |
| Build speed | Go's authors chose not to build on LLVM, judging it too large and slow for their build-time goals. Zig later wrote its own backend for debug builds for the same reason | Expect optimized LLVM builds to be slow. Provide an unoptimized path first, and keep a simple debug backend possible |
| Generics | One compiled body is shared across types of the same shape, which keeps builds fast and costs indirect calls at run time | This language copies for each type (section 6). Sharing by shape is the option to reach for if generic code makes builds slow |

**Where this language does less work than Go.**

- **The compiler knows which functions can block.** In Go any function might, so every function runs on a growable stack with a check on entry. Here a function can suspend only if it has a second-class or resource parameter, and that is in its signature. Every task runs on a stack of its own, so no function is compiled as a coroutine. A loop with no switch point checks a preemption flag once per strip of iterations.
- **There is no tracing collector.** Go must bring every goroutine to a safe point so that the collector can scan its stack, which is why Go added preemption by signal. Section 10 specifies reference counting, so none of that is needed: no stack maps for a collector, no write barriers and no pauses.

**What having no collector adds.** Memory is released by counts, at a known point, and that gives the backend duties that Go's does not have.

- **Every exit releases.** Each counted value a frame holds must be released when the frame ends, on a normal return and on an exit by `?`, by cancellation or by a trap. A collector would find such values later; here a missed release is a leak.
- **Counts are removed before LLVM sees them.** Swift's experience is that reference-count operations must be optimized on the compiler's own intermediate form, where ownership is known. Once they are ordinary calls in LLVM IR, LLVM cannot remove them well.
- **The allocator is chosen, not inherited.** Go's allocator is part of its collector. This runtime needs its own, with a cache for each thread, since every `List`, `Map` and `String` buffer comes from it.
- **Counts are atomic only where needed.** Section 10 makes a count atomic once its storage has crossed tasks. The handoff of a message that has one owner moves it without touching its own count. Nested storage that still has an owner in the sending task is marked as it crosses.
- **What crossing costs.** A value moves without touching its own count when it has one owner. A unique outer buffer does not prove its nested buffers unique, though, so before a value with nested counted storage crosses, the compiler walks that storage and marks each buffer that has another owner. The walk is linear in the counted buffers the value reaches. A flat value, such as a String, a Bytes, a List\<Int> or a record of scalars, crosses in constant time. Where nested pieces are small, copying them (section 10) can cost less than walking them.

**Memory safety is a property of the runtime.** The language has no borrow checker because it has no references: values are counted, a write to shared storage copies first, and resources are linear. Those rules are small, but they move the risk into the compiled backend and its runtime. Three parts carry it: updating a value in place when its count is one, switching to atomic counts when storage first crosses tasks, and keeping buffers alive and unmoved across a foreign call. A wrong count in the first is a write that shows through another name, which is the bug the language promises cannot happen. The compiled backend is not accepted until it meets four requirements:

1. **Sanitizers.** The runtime’s own tests and every `run` case of the conformance suite pass in a build with the address sanitizer and, for cases with more than one task, the thread sanitizer. LLVM supplies both.
2. **A reference that always copies.** The interpreter has a mode that never updates in place and never shares storage. Every `run` case gives the same output and trace in that mode, in the normal interpreter and in the compiled build.
3. **Generated programs.** A generator writes random programs that build, share, change and send values: nested collections, `mut` arguments, closures that capture, values crossing tasks, views kept after their source is dropped. Each runs under the three modes of requirement 2 with the sanitizers on, and any difference is a failure. It runs on every change to the backend or the runtime.
4. **Counts are checked in debug builds.** A debug build verifies at the end of each task that every value it allocated was released exactly once, and traps otherwise.

A conformance case exists for each language rule that stands in for the borrow checker: overlapping `mut` arguments, assignment to a captured variable, a loop over a collection that the body changes, a resource used after it is taken, and a view that outlives its source.

**Questions for the spike.**

1. **A stack for each task, by default.** Concurrency is first class: tasks are green threads, so any function on a task's stack, a recursive one included, can suspend, and a loop in code that cannot block can yield (section 11). Each stack reserves address space and commits it lazily, and a C call switches stacks. Stackless coroutines are the fallback, used only if memory measurements demand them: build both for two workloads from the evaluation plan, the prime sieve and the fan-in through `select`, and compare.
2. **A task that only computes yields.** The compiler inserts a cheap check of the task's preemption flag in loops in code that cannot block, so a long pure loop gives up its worker when another task is waiting for it (section 11). Place the check once per strip of at most 4096 iterations, not on every back-edge, so the strip body stays free to vectorize, and drop it from loops whose trip count the interval proves small.
3. **How does a trap release what a task holds?** A trap must run abandon actions and release every counted value in the task's frames. That needs either unwinding tables through LLVM's exception support, or a record kept for each task of what is live. The answer depends on question 1.

**Spike results (#696, #699).**

- **Cost of a task.** A stack for each task costs one page of committed memory while the task is idle: 16 KiB on arm64 macOS, and 5 to 10 KiB on Linux with 4 KiB pages, task struct included. It also reserves address space. A switch costs about 12 ns, and a channel hand-off about 65 ns.
- **Traps.** A trap is an unwinding exception. Each frame that holds counted values or resources calls through `invoke`. Its cleanup landing pad releases them and runs abandon actions, and the task's entry frame catches the exception: that is the isolation boundary. `group` and `task.each` catch too, then cancel and wait for their children with no unwind in progress, and raise the trap again. A trap costs about 10 µs on Linux and 80 µs on macOS.
- **Stack overflow.** Frames larger than the guard page are probed. The runtime checks for 16 KiB of remaining stack on entry to each runtime call, so an overflow never happens while it holds a lock. A switch point reached while a trap unwinds ends the process: the compiler emits none on a cleanup path.
- **Mappings.** Each guarded stack is two memory mappings, so Linux's `vm.max_map_count` limits a process to about half that many tasks: about 32,000 at the default of 65,530. Past it, `spawn` raises `OutOfMemory`; release notes tell users to raise the limit for programs that hold many tasks.
- **Counting.** On an ordered-tree workload, counting costs within the run-to-run spread (−2 to +5%) once an ownership pass removes the counts on borrows, 6 to 14% without that pass, and 17 to 33% if every count were atomic.

**Sequences.** Represent a `Seq<T>` as a reference-counted tree of source and adapter nodes. A traversal builds one cursor from the tree and steps it, so the `Seq` itself never changes. Where a chain is built and consumed in one expression, fuse it into a plain loop.

**Copies.** Represent `String` and `Bytes` as a reference to a counted buffer plus an offset and a length, so that a view allocates nothing. When a shared value first crosses tasks, mark the storage it reaches as shared, and count marked storage atomically from then on. Storage that never crosses tasks keeps plain counts.

**The operating system and foreign code.** The runtime library is reached from compiled code through a C ABI. The bootstrap writes it in Rust without Rust's standard library; the end state is the runtime written in AGL (section 16). It reaches the operating system through system calls of its own, with no C library, on Linux, and through the system library where that is the only stable interface (macOS). It starts its worker threads and maps its stacks and heap itself. A trap is raised through LLVM's unwinder, which is linked into the program, and unwinds through the compiled frames' landing pads, which name the runtime's personality routine. A program is then one static file that needs only the kernel. Runtime code keeps three rules. It never caches per-worker state across a call that can switch tasks. Only the raise path and the allocating calls (which raise OutOfMemory) may unwind; any other failure ends the process with a message. And it reaches no switch point while a trap unwinds. For the pure build on Linux, link the C runtime statically against musl, or use a raw system-call layer; either gives one static file. Bundle a linker so that cross-compiling needs nothing beyond the toolchain. Emit each `foreign fn` as an `extern "C"` declaration plus a wrapper that keeps lent buffers alive and unmoved for the call, makes a `mut Bytes` unique first, and never lets a trap unwind through C.

**Conformance suite.** The suite is the contract between implementations. Write it with the specification, not after.

```text
conformance/
  lex/NNN-name/     input.agl, tokens.json
  parse/NNN-name/   input.agl, then tree.json or diagnostics.json
  check/NNN-name/   a package, diagnostics.json
  fix/NNN-name/     a package, expected/ after agl fix
  fmt/NNN-name/     input.agl, expected.agl
  run/NNN-name/     a package, seed, expected stdout, exit status and trace.json
```

- Every numbered rule and every diagnostic in this specification has at least one accepting case and one rejecting case.
- Every `run` case executes in the interpreter and in the compiled build with the same seed. Output and trace must match.
- A run case's `main` receives a simulated `Io` seeded with the case's seed, so virtual time and timeouts are exact.
- The brief's worked example is case `run/001-quotes`.

Phase 1 is complete when the suite passes and gate G1 in the implementation plan is met.
