# 699: G2 spike 2, the remaining LLVM lowerings, x86-64 Linux, and the cost of counting

**Implements:** nothing in `agl`. Restates DOC-SPEC 15's Rust lowering table in LLVM terms (rev 829), against
DOC-SPEC 4 (integers), 9 (return traces), 10 (memory, copies, resources, `defer`) and 11, D-72, D-73, W-7 and
W-8. It extends spike 1 (design 696, PR #697). **Status:** built

## Scope

This adds to the prototype in `spike/llvm-runtime/`. It is still its own Cargo workspace, outside the gate. It
covers:

- **Lowering proofs.** Hand-written IR for the rows that are not obvious:
  - `counts.ll`: counted buffers, `List` copy on write, and the switch to atomic counts when storage crosses
    tasks;
  - `defer.ll`: `defer` together with `?` and a trap;
  - `trace.ll`: return traces.

  `rcbench.c` is the workload for the cost of counting. clang turns it into IR once per variant. The count
  operations are inline macros, so the IR is the IR a compiler would emit.
- **The Linux port.**
  - The context switch for x86-64 (System V), plus arm64 Linux.
  - The overflow handler, rewritten for GT-6 (report, then end the process).
  - The glibc `sigaction` and `siginfo` layouts. The spike-1 Linux layout was the kernel's and was wrong.
  - A `Dockerfile` and `run-linux.sh`: one command for each Linux platform.
- **The open risks from #697.** Stack probes, a stack check on entry to each runtime call, detecting a switch
  point while a trap unwinds, and `vm.max_map_count`.

Reproduce every number with one command for each platform (README):

| Platform | Command | Output |
| --- | --- | --- |
| macOS arm64 | `devenv shell -- cargo run --release --manifest-path spike/llvm-runtime/Cargo.toml` | `results.md` |
| Linux arm64 | `spike/llvm-runtime/run-linux.sh arm64` | `results-linux-arm64.md` |
| Linux x86-64 | `spike/llvm-runtime/run-linux.sh amd64` | `results-linux-amd64.md` |
| Linux arm64, static musl | `spike/llvm-runtime/run-linux.sh arm64 musl` | `results-linux-arm64-musl.md` |

**What could not be run natively.** This machine is an Apple M1 Max, so there is no native x86-64 here:

- **Linux arm64** runs natively in OrbStack's VM. Its timings are real Linux timings, inside a VM with 6 CPUs.
- **x86-64** runs under Rosetta 2 inside that VM. Every row ran green there: the switch, `ccall_on`, unwinding,
  the probes, the overflow handler and the limits. Rosetta is more lenient than hardware about some things, so
  the stack alignment at each `call` and the MXCSR and x87 control words were checked by reading the code, not
  shown by the run. Its timings are emulated, and nothing
  below draws a conclusion from them. Native x86-64 timing remains to do on real hardware.
- **`vm.max_map_count`.** OrbStack sets it to 262144, not the stock 65530. Changing it would have meant changing
  the VM's kernel settings, so the stock limit is worked out from the measured mappings per stack.

## Numbers

Median of 5 runs. The macOS rows were measured on Apple M1 Max with 16 KiB pages and N = 8 workers. Linux
arm64 ran in OrbStack's VM with 4 KiB pages and N = 6. Raw tables:
`spike/llvm-runtime/results*.md`.

The x86-64 column ran under emulation. Read it for behaviour, not speed.

| Measurement | macOS arm64 | Linux arm64 | Linux x86-64 (emulated) |
| --- | --- | --- | --- |
| Memory per idle task | 16.2 KiB | 9.2 KiB (5.2 KiB in the static musl build; 6.1 KiB in an earlier run) | 16.4 KiB |
| Context switch / yield / hand-off on 1 worker | 12.2 / 56.0 / 64 ns | 12.3 / 55.3 / 67 ns | 27.6 / 76.8 / 84 ns |
| coro-prime-sieve, n = 1000, 1 worker / N workers | 124 / 37 ms | 135 / 64 ms | 130 / 56 ms |
| Pure sieve, check once per strip, against no check | +4.5% (−0.2 to +8.6% across runs) | +8.3% | −1.2% |
| Longest stall beside a hot loop, check per strip | 2.6 ms | 6.4 ms | 6.6 ms |
| C call: the cost of switching to the worker stack | +3.2 ns | +1.9 ns | +4.6 ns |
| Trap, unwinding 5 frames | 80 µs | 9.6 µs (15.5 µs static musl) | 10.6 µs |
| Overflow with no handler / with the handler | SIGBUS / message, then abort | SIGSEGV / message, then abort | SIGSEGV / message, then abort |
| A 64 KiB frame: without probes / with probes | 9 bytes written past the guard, no fault / the guard is hit | the same | 17 bytes / the guard is hit |
| Entry check of a runtime call | 1.9 ns | 1.2 ns | 2.2 ns |
| `List` copy on write: 10^6 pushes, then a set on an aliased list | 0 copies, then 1 copy of 8 MB; `ys` unchanged | the same | the same |
| `List` push / set in place | 2.6 / 1.5 ns | 2.6 / 1.8 ns | 3.1 / 2.9 ns |
| Retain + release pair: unshared / SHARED / SHARED and contended (8 tasks) | 4.1 / 9.7 / 47 ns | 4.2 / 9.9 / 46 ns | 4.5 / 14.2 / 48 ns |
| Crossing tasks: buffers marked for a unique, a partly held and a shared `List<String>` of 1000 | 0 / 1 / 1001 | the same | the same |
| Negative control: 8 × 2M retains on one count, plain / SHARED | 13.9M lost / 0 | 11.6M / 0 | 12.3M / 0 |
| `Ok` path of a hot call: a 16-byte register return / an 88-byte `sret` with the trace | 0.93 / 0.93 ns | 0.94 / 0.95 ns | 1.75 / 1.79 ns |
| Mappings per guarded stack; stacks before the limit | — | 2.00; 131,060 at `max_map_count` 262144 | 2.00; 131,051 |
| Group catch point; `defer` exits; list branches | as claimed | the same | the same |

The memory figure under x86-64 emulation (16.4 KiB) does not match the 4 KiB page size. It is probably Rosetta
accounting at the host's 16 KiB granularity, and it was not investigated.

Two macOS rows moved against spike 1:
- A yield now costs 56 to 60 ns across runs, against 52. The switch checks `panicking()` and `rt_yield` makes
  the entry check (1.9 ns).
- 8-worker fan-in varies between 1.3 and 2.1 M msg/s across runs.

## The LLVM lowering table

This table replaces both tables in DOC-SPEC 15: the Rust one, and the partial LLVM one from #696. It is the
"Spec text proposed" in the PR. The rows the spike proved are marked in the sections that follow. The rest are
direct, given the proved ones.

| Source | LLVM |
| --- | --- |
| Function with a second-class or resource parameter | A plain function on the task's stack. A blocking operation is a runtime call that may switch stacks and return on another worker |
| Pure function | A plain function |
| Loop with no switch point in its body, in any function | Checks the task's preemption flag once per strip of at most 4096 iterations, and drops the check where the interval proves the trip count small |
| `Int` | `i64`, with `llvm.sadd.with.overflow.i64` and its siblings branching to the trap call. The check is dropped where the interval proves the result fits. The overflow intrinsics cover only `+`, `-` and `*`: negation, `abs` and `pow` check against the minimum by a compare. `/` and `%` test the divisor for zero and for `MIN / -1` before `sdiv` or `srem` (both are undefined in LLVM there, and raise SIGFPE on x86-64), giving the trap or the result DOC-SPEC 4 says (`MIN % -1` is 0). A shift by the width or more gives 0, or all sign bits for a signed right shift, through a compare and `select`, since LLVM gives poison |
| `Int8`, `Int16`, `Int32` | `i8`, `i16`, `i32`, with the signed overflow intrinsics of that width and the same checks as `Int` |
| `UInt8` to `UInt64` | `i8` to `i64`, with the unsigned overflow intrinsics (`llvm.usub.with.overflow` traps below zero). A conversion is `sext`, `zext` or `trunc`, with a range check where it can lose a value |
| Refined integer, of any width | Its base type. Where a value enters the type, the refinement is checked with a compare that branches to the trap call. Inside the type, the interval drops overflow and bounds checks |
| `Float`, `Float32` | `double`, `float`. `==` and the order are DOC-SPEC 4's total order, in which NaN equals NaN, so they are not a bare `fcmp oeq` or `olt`: an unordered compare handles NaN |
| `Bool` | `i1` in registers, `i8` in memory |
| `String`, `Bytes` | `{ ptr, i64 offset, i64 len }`, a view of a counted buffer. `slice`, `trim`, `split`, `lines`, `to_bytes` and `to_string` make a new view of the same buffer |
| `List` | A pointer to a counted buffer `{ count, len, cap, elements }`. A mutation writes in place when the count is one and copies the buffer once otherwise. A `push` into a full buffer that has one owner grows it in place |
| `Map`, `Set` | An ordered tree of counted nodes. An insert or a removal updates the nodes on its path in place while each has count one. A shared node is copied first, and its children gain an owner. Path copying leaves the other subtrees shared, so a later write by the sole owner can still copy nodes, which DOC-SPEC 10's Copies table does not allow as written: ruling #702 |
| Record, tuple | An LLVM struct, inline in whatever holds it |
| Sum | A tag and a payload sized for the largest variant. `Option` of a pointer uses null for `None`. A recursive position is a pointer to a counted box |
| Read parameter | A borrow: by value in registers when small, otherwise a pointer. No count changes |
| `mut` parameter | The address of the caller's slot. The callee may replace the buffer in it after a copy or a growth |
| `take` parameter | The value. The callee owns that reference and releases it |
| Interface | Nothing of its own. Generics are copied for each set of type arguments before IR, so every method call is direct. There are no interface-typed values |
| Capability | A pointer-sized handle to its scope, passed as an ordinary argument. It is second-class, so it is never stored or counted |
| Counts | Inserted and optimized on the compiler's intermediate form, where ownership is known. A read parameter or a borrowed cursor takes no count. A handle (`Sender`, `Receiver`, `Locked`, a resource) is released at the end of its scope, never at its last use, because a program can see the release: the last `Sender` closes its channel. The count's top bit marks storage that has crossed tasks. Each count operation tests it and takes the plain path or the atomic one |
| Value crossing tasks | A value crosses as a message, a capture, a task result, a value stored into or read out of a `Locked` cell (`with`, `read`, `locked()`), and an input or result of `par_map` (ruling #703). Moved when it has one owner, and its own count is not touched. Storage with several owners is marked, together with everything it reaches. Nested storage that has another owner in the sending task is marked even when the value moves. A write in place into marked storage marks what it stores, so everything marked storage reaches stays marked |
| `Sender`, `Receiver` | A counted pointer to the runtime's channel, marked at creation |
| `Locked` | A counted pointer to a runtime cell holding a lock, a poison flag and the value, marked at creation. `with` and `read` run the share function on what they store and return. A trap inside `with` reaches the call's landing pad, which sets the poison flag and unlocks before the unwind goes on (DOC-SPEC 11 rule 2) |
| Task group | A runtime spawn call that takes an entry function and a heap environment. `group` and `task.each` are catch points: a trap from the body is caught, and the unwind ends there. Ordinary code then cancels the children, waits for them, and raises the trap again in the opener |
| Trap | An unwinding exception with a typed payload, caught at the task's entry, at each isolation boundary and at the group catch points. A switch point never appears on a cleanup path. `OutOfMemory` is raised the same way, by the runtime's allocating calls, which are therefore `C-unwind`. `Trap.trace`'s call stack is taken when the trap is raised (not shown by the spikes) |
| Return trace | Sixteen 32-bit site indexes and a count, stored inline in the `Err`. A `Result` too large for registers is returned through `sret`, and `?` passes the caller's slot down, so a trace is never copied on the way up between results of the same type; a widening `?` copies it once into the wider `Err`. The sites resolve through a table the compiler emits |
| Resource | Its normal exits call its finishing method. On a failure exit, a `?` or the frame's cleanup landing pad, it runs its abandon action |
| `select` | One runtime call over the arms. It locks the channels in address order and returns the arm taken |
| `defer` | The call is emitted inline at each normal exit of its block, in reverse order. A `?` exit and the cleanup landing pad run abandon actions instead. A failing deferred `?` skips the calls deferred before it and abandons their resources (ST-14). No list is kept at run time |
| Calls into C | A `foreign fn` with no capability parameter runs on the worker's OS stack. One with a capability parameter may block, so the task hands the call to a blocking thread and waits for it as on a channel (DOC-SPEC 8 rule 4; not shown by the spikes) |
| Large frames | Probed (`"probe-stack"="inline-asm"`), so a frame larger than the guard page reaches the guard first |

Pasting the table alone leaves four passages of the spec contradicting it. The PR proposes text for each:

- 15, "Counts are atomic only where needed": replace the last sentence with "The handoff of a message that has one owner moves it without touching its own count. Nested storage that still has an owner in the sending task is marked as it crosses."
- 15, "Where this language does less work than Go", first bullet: replace its last two sentences with "Every task runs on a stack of its own, so no function is compiled as a coroutine. A loop with no switch point checks a preemption flag once per strip of iterations."
- 9, trap table: the `StackOverflow` row and the isolation boundary's list say an overflow is a trap that a boundary stops. GT-6 ruled that in compiled code an overflow ends the process. The row should say so: "Call depth passes the configured limit. In a compiled program a stack overflow ends the process (section 15)."
- 10, rule 4: add `Locked` and `par_map` to the ways a value crosses (ruling #703).

## Lowering proofs

**Copy on write (`List`).** A buffer is `{ i64 rc, i64 len, i64 cap, elements }`. `xs.push(v)` with `mut xs`
receives the address of the caller's slot, so a growth or a copy can replace the buffer the caller sees. A
mutation tests `count == 1`. If the count is one, it writes in place, and a full buffer is `realloc`ed. If not,
it copies the buffer once and releases its share of the old one.

In the demo:
- 10^6 pushes made no copy;
- `let ys = xs; xs[0] = -1` copied once, 8 MB, and `ys[0]` stayed 0;
- the next set copied nothing;
- every buffer was freed.

The other branches: a `push` onto a shared list copied once and left `ys` with its 10 elements; a set on a
SHARED list whose other owner had released it wrote in place (the uniqueness test masks the bit); `ys[10]`
trapped with code 2.

A read parameter (`agl_list_get`) is a borrow and touches no count.

**Values crossing tasks.** The count's top bit is SHARED. Every count operation loads the word once and tests
its sign:
- clear: a plain store of count ± 1;
- set: `atomicrmw add`, or `atomicrmw sub` with release ordering and an acquire fence before the free.

The uniqueness test masks the bit, so marked storage whose other owners have all released is updated in place
again (DOC-SPEC 10 "Sharing between tasks"). Before a value crosses (a message, a capture or a task result),
the compiler calls a share function for its type:

| The value | What the share function does |
| --- | --- |
| Unique (count 1, not marked) | It moves, and its own count is not touched. Nested storage can still have an owner in the sending task (an element also bound to a local), so the function walks the nested buffers and marks each one whose count is above one |
| Several owners | The buffer and everything it reaches are marked |
| Already marked | Nothing. Its children were marked when it was, and every write in place into it since then marked what it stored |

Marking uses a plain store. That is sound because, until the send, every owner is in the sending task.

The last row rests on an invariant: everything marked storage reaches is marked. A write in place keeps it, by
marking what it stores. Without that, a task that received a list and became its sole owner could push an
element it also keeps, then send the list on, and the share function would stop at the marked list and leave
the element on plain counts in two tasks. `agl_ls_push` marks the element; the demo pushes onto a received list
whose other owner released it, in place, and the element comes out marked.

Measured:
- A unique `List<String>` of 1000 moved, with 0 marks.
- The same list with one element also held by the sender marked exactly that element.
- A shared list sent to 8 tasks marked all 1001 buffers. The tasks did 8 × 200k retain/release pairs at the
  same time, on the list and on its elements, at 46 to 50 ns a pair, contended. The count came back to exactly
  1, and the root's release freed all 1001 buffers.
- The negative control: 8 tasks doing 2M retains each on one count lost 11.6M to 13.9M updates with plain counts,
  and none once the header was marked SHARED.

**The cost of crossing** is O(1) for a flat value (`String`, `Bytes`, `List<Int>`, a record of scalars). For a
value with nested counted storage it is O(reachable counted buffers), even when the value moves, because a
unique outer buffer does not prove its elements unique. The compiler knows which types nest, so flat types never
walk. DOC-SPEC 10 lets an implementation copy pieces under 256 bytes instead of sharing them; that is the
cheaper choice for many small nested buffers. Not measured: a send of a large nested value.

**`defer`.** The deferred call is emitted inline at each normal exit of the block (`defer.ll` has two: after a
`break` and at a `return`). A `?` exit is an ordinary `ret` in IR, but in the language it is a failure exit, so
it gets the abandon action and not the deferred call. A trap reaches the cleanup landing pad, which also runs the
abandon action. Landing pads differ by region: once the deferred `finish` has taken the resource, a trap inside
it reaches a pad that releases only the counted values. With `defer w.finish()?`, a failing `finish` becomes the
function's `Err`.

All six exits behaved as DOC-SPEC 10 says, and no counted value leaked:

| Exit | `finish` | Abandon |
| --- | --- | --- |
| `return` | 1 | 0 |
| `break` | 1 | 0 |
| `?` | 0 | 1 |
| trap | 0 | 1 |
| failing `finish` | 1 | 0 |
| `finish` traps after taking the resource | 1 | 0 |

The last row exercises the second pad: the trap comes after `finish` took the resource, so it reaches
`lp_taken`, which releases the counted values and abandons nothing. No run-time list of deferred calls exists.

**Traps in a group.** A trap that reaches a `group` with live children cannot wait for them while it unwinds:
waiting is a switch point. So `group` and `task.each` are catch points. The landing pad catches the trap and the
unwind ends; ordinary code then cancels the children, waits for them and raises the trap again in the opener.
The demo traps in a group body while a child blocks on a channel: the catch point waited with no unwind in
progress, the child saw the cancel, and the opener got the same trap code.

**Return traces.** `Result<Int, E>` with its trace inline is `{ i64 tag, i64 payload, i32 n, [16 x i32] sites }`,
88 bytes, so it is returned through `sret`. The caller hands down its own result slot, and an `Err` passed up by
`?` is already in the slot, so the `?` appends one site with two stores and copies nothing. Recording never
allocates. The `Ok` path writes only the tag and the payload.

In the demo:
- 3 hops gave the origin plus three `?` sites, resolved through the emitted table `@agl_trace_sites`;
- 20 hops kept 16 and counted 5 dropped;
- a hot `Ok` call cost the same with the 88-byte `sret` as with a 16-byte register pair (0.94 to 0.97 ns
  natively, within 1%).

The cost that remains is size: a `List<Result<Int, E>>` holds 88 bytes an element.

## The cost of counting (W-7)

One workload: a `Map<Int, Int>` as an ordered tree of counted nodes, the proposed lowering of `Map`. It inserts
N keys through `mut`, looks every key up through a read parameter, folds over the tree recursively, and releases
it. There are five variants (`rcbench.c`):

| Variant | Counting |
| --- | --- |
| `none` | No counts: the floor |
| `elided` | An ownership pass: a read parameter or a borrowed cursor takes no count, and a mutation tests count == 1 |
| `naive_plain` | A count pair on every copy of a reference into a local or an argument |
| `naive` | The same pairs, with the SHARED-bit test the design uses |
| `naive_atomic` | Every pair atomic, as if everything had crossed tasks |

Each run measures every variant once, in turn. The figure is the median over 5 runs, as the time and its
change against `none`.

| Variant | macOS arm64 | Linux arm64 | Linux arm64, static musl | x86-64 (emulated) |
| --- | --- | --- | --- | --- |
| `none` | 78.7 ms | 98.1 ms | 81.9 ms | 97.1 ms |
| `elided` | −0.6% | +3.5% | +5.3% | +1.6% |
| `naive_plain` | +5.6% | +7.5% | +6.7% | +17.3% |
| `naive` | +9.3% | +10.0% | +10.8% | +15.7% |
| `naive_atomic` | +16.5% | +32.4% | +31.2% | +21.2% |

An earlier full run gave `elided` −1.7% to +2.5%, `naive_plain` +5.8% to +9.9%, `naive` +9.7% to +14.0% and
`naive_atomic` +19.4% to +32.6% natively; the ranges below cover both runs.

The tree has 16,384 keys, small enough to fit in cache. Each run inserts every key, looks every key up 64
times, folds over the tree 64 times and releases it. The lookups dominate.

With 2^20 keys the tree no longer fits in cache. Pointer chasing then dominates, and the variants no longer separate cleanly: across platforms and runs they lie within −9% to +13% of `none`, the run-to-run spread on that tree.

A pair that is not inlined costs 4.1 to 4.2 ns unshared and 9.7 to 10.0 ns on SHARED storage on one thread. With 8
tasks contending, it costs 46 to 50 ns.

**The answer to W-7 on the 16,384-key tree:**

| Counting | Cost |
| --- | --- |
| An ownership pass removes the counts on borrows | Within the run-to-run spread (−2% to +5%) |
| No such pass | +6% to +14% (+16% to +29% under x86-64 emulation) |
| Every count atomic | +17% to +33% |

On the 2^20-key tree they do not separate: everything lies within −9% to +13%, the spread there.

So the pass on the compiler's own intermediate form is what matters, as Swift's experience predicts (DOC-SPEC 15,
"Counts are removed before LLVM sees them"). The design's SHARED test costs about 4 points over plain counts
where counts are not elided, and nothing where they are. The atomic switch is worth having: marking only storage
that crossed keeps the +20 to +33% off code that never shares.

This is one workload with one shape, and the pair costs above are not inlined. A program that builds many small
values pays the allocator more than the counts, and the allocator is not measured here.

## The Linux port

- **Context switch, x86-64.** The switch saves rbx, rbp, r12 to r15, MXCSR and the x87 control word, 56 bytes
  under the return address. The first frame leaves rsp 16-aligned before `call` in the trampoline, and it holds
  the default MXCSR (0x1F80) and x87 control word (0x037F). A zero MXCSR would unmask every floating-point
  exception. `ccall_on` keeps rsp in rbx across the call. arm64 Linux reuses the arm64 code unchanged.
- **Overflow.** On Linux it is SIGSEGV (11), where macOS gives SIGBUS (10). The handler finds the fault address
  in the running task's guard page, writes `agl: stack overflow in a task; the process ends`, and aborts. The
  pc/sp redirect of spike 1 is gone: GT-6 settled that overflow ends the process, so no `ucontext` layout is
  needed on any platform.
- **Unwinding** works unchanged on all three targets. On Linux a trap through five frames costs about 10 µs,
  against about 80 µs on macOS. The difference is in the unwinders: libgcc's on Linux, the system libunwind on
  macOS.
- **The static build.** `run-linux.sh <arch> musl` links one static file against musl, on arm64 and on x86-64,
  and every row passes. Rust's musl target supplies no `__gcc_personality_v0`, the C personality the IR named.
  Linking it from Debian's compiler-rt failed: that build needs glibc's `__stack_chk_guard`. Pointing the
  landing pads at Rust's own personality, `rust_eh_personality`, which std exports, works on all four builds
  (macOS, glibc and musl on both architectures). A trap then costs 15.5 µs on arm64 musl, through Rust's bundled
  LLVM libunwind. The compiler should emit the runtime's personality, which removes the libgcc dependency from
  the pure build.
- **Memory per idle task** is 5.2 to 9.5 KiB on Linux arm64 with 4 KiB pages across builds and runs (one page plus
  the task struct at best), against 16.2 KiB on macOS. This confirms spike 1's estimate: the floor is one page.

## The open risks from #697

| Risk | Done | Result |
| --- | --- | --- |
| Frames larger than the guard page | `"probe-stack"="inline-asm"` on the function | Without probes, a 64 KiB frame on a 32 KiB stack wrote into the mapping below the guard with no fault, on all three platforms. With probes it hit the guard, and the handler ended the process with its message. LLVM probes only frames above the probe size, so the attribute can go on every function |
| Overflow inside a runtime call | `check_stack()` on entry to every `rt_*` call that can block or allocate (spawn, yield, the channel calls, `select`, the timer, the buffer and resource allocators): at least 16 KiB must remain above the guard. The task caches its stack's lowest usable address; during a C call the stack pointer is on the worker's stack, so the subtraction wraps and the check passes | A runtime call made within 8 KiB of the guard ended the process with "on entry to a runtime call" before taking any lock. Cost: 1.2 ns (Linux arm64) to 1.9 ns (macOS) a call, most of it the non-inlined TLS call that finds the running task. The cheaper form is described below the table |
| A switch point on a cleanup path | `switch_out` checks `std::thread::panicking()` and ends the process | A landing pad that yields during a trap ended the process with "a switch point was reached while a trap unwinds" |
| `vm.max_map_count` | Mappings counted for each layout | 2.00 mappings for each stack, whether each stack is its own mapping or all are carved from one reservation, since `mprotect` splits the guard off either way. Carving does not help. The limit is about `max_map_count / 2` tasks: 131k at OrbStack's 262144, measured, where the runtime's mmap failed; 32.7k at the stock 65530 |

The cheaper entry check: compiled code already loads the running task's preemption flag once per function, so
the runtime could keep the stack limit beside the flag and pass it, or check only in the calls that take a lock.

Under GT-6 the entry check changes only the message, since an overflow inside the runtime would end the process
anyway. Without it, an overflow inside the runtime is still caught by the guard page, provided the runtime's own
large frames are probed; Rust probes them by default. The check is still worth keeping for two reasons: it gives
a clear message, and it fires before a lock is taken.

**The task limit is a real constraint.** At the stock limit a process holds about 32k tasks, each with a guarded
stack. The options are:

1. document `sysctl vm.max_map_count`, as Elasticsearch and others do;
2. drop the guard page for stacks beyond some count and rely on probes plus a check on function entry, which
   costs on every call;
3. make a failed stack mapping a clean error at `spawn`;
4. raise DOC-SPEC 9's `OutOfMemory` trap in the spawning task, as for any failed allocation.

The spike aborts with a message. Option 3 has no type to fail into, since `spawn` returns `Task<T>`; option 4
is that option through the trap, and is the recommendation (with 1). GT-14 records this as a choice for the user, in
ruling #700.

## Recommendation: the runtime's language

The goal is a self-contained system, as Go's is: a program is one static file that needs nothing from the
machine but the kernel, and in the end the runtime is written in the language itself. Go reached that in stages.
Its runtime was C, built by a C compiler shipped inside the Go toolchain, until Go 1.4 and 1.5 translated it to
Go. On Linux it never used libc: it makes system calls through small assembly stubs and starts threads with raw
`clone`. Threads are the kernel's; the runtime only asks for them.

The recommendation (GT-15) follows the same path in two stages:

1. **Bootstrap: Rust without its standard library (`no_std`).** The runtime makes system calls itself (`mmap`,
   `clone`, `futex`, `sigaltstack`, `write`) and links no libc on Linux, as Go does. macOS and OpenBSD keep a
   stable interface only through the system library, so there the runtime calls it, as Go does too. Rust adds
   nothing to the toolchain, since the bootstrap compiler is already Rust, and Rust compiles through LLVM, as
   the generated code does.
2. **End state: the runtime in AGL.** It is ported once `agl build` exists, as Go's was. That needs a
   runtime-only dialect (raw memory, atomics, inline assembly, system calls, code with no task, counts or traps
   under it), which is a language decision for the user (GT-18, ruling #705).

**What the spike proved, and what `no_std` changes.** The spike runtime uses Rust's standard library. These
parts carry over unchanged: the switch in `naked_asm!`, the guard pages and probes, the entry check, the count
switch, the marking, and the lowering of traps, `defer` and return traces in IR. These do not:

| The spike uses | Under `no_std` |
| --- | --- |
| A trap is a Rust panic, raised by std and caught with `catch_unwind` | The runtime raises the trap with `_Unwind_RaiseException` and catches it at the task's entry with a personality routine of its own, which the landing pads name. The unwinder is LLVM's libunwind, linked statically. Not measured; it is the work this spike avoided by using std |
| `std::thread` for workers | `clone` with a stack the runtime maps, and `futex` to park |
| `malloc` from libc | An allocator of the runtime's own over `mmap` |
| `std::thread::panicking()` to detect a switch while unwinding | A flag the runtime sets in its raise path and clears at the catch |

**The rules for runtime code** stay, restated without std:
1. A switch point is never reached while a trap unwinds (GT-13): the runtime's own flag detects it.
2. No thread-local is cached across a switch: the runtime reads its per-worker state behind a non-inlined call
   (spike 1).
3. Only the raise path and the allocating calls (which raise `OutOfMemory`) may unwind; every other `rt_*` call
   ends the process with a message on failure.

**Alternatives.** C or Zig with the same unwinder would do the same work as `no_std` Rust, in a second language
next to the bootstrap's. A runtime in AGL now is not possible until `agl build` exists.

## Seen, not filed

- `docs/design/README.md` asks for a one-page note. A spike's write-up does not fit that, as with 696.
- Multi-worker scaling in OrbStack's VM is worse than on macOS (sieve n=1000 on 6 workers: 55 ms, against 37 ms
  on 8 macOS workers). The ping-pong stall beside a hot loop is 6.3 ms, against 2.6 ms. VM timer resolution and
  vCPU scheduling are the likely cause; real hardware should decide.
- One full run was cut by the host sleeping. Its Linux arm64 runtime rows were 2 to 3 times slow, and the run
  was repeated. Results files hold only uninterrupted runs.
- Table rows the spikes did not show, written from the spec: `Locked` poisoning in a landing pad, `OutOfMemory`
  raised from the runtime's allocators, a capability-taking `foreign fn` on a blocking thread, `Trap.trace`'s
  call stack, and the integer division and shift checks. The compiler's own tests should pin each.

## Review

- rust-reviewer (spike code, 424e6bf8): fix-then-ship. 4 MAJOR fixed in the PR's commit: an in-place push into
  marked storage now marks what it stores; the crossing rows assert their counts; the second `defer` pad is
  exercised (mode 5); the list branches (push onto a shared list, SHARED and unique again, out of range) run.
  MINORs fixed: the entry check caches the stack bound and covers the allocating calls; the Rosetta wording;
  W-7 scoped to the 16K tree. Nits: `zeroext` is moot (the mode is `i64`); `Res.sites` past `n` stays
  uninitialized, as compiled code would leave it; `llvm.sh` is noted as unpinned.
- spec-reviewer (design, this note and GT-7 to GT-15): fix-then-ship. 2 BLOCKER fixed: `group` and `task.each`
  are catch points (shown by a demo), and a write in place into marked storage marks what it stores. 6 MAJOR
  addressed in the table and the proposed text: the `Locked`, handle and integer rows, `OutOfMemory`, C calls
  that take a capability, and the companion edits. Rulings opened: #702 (`Map` path copying, GT-16), #703
  (`Locked` missing from DOC-SPEC 10 rule 4, GT-17); #700 gained the `OutOfMemory` option. MINORs fixed in the
  table.
