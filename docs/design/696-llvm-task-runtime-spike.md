# 696: G2 spike 1, a green-thread task runtime on LLVM

**Implements:** nothing in `agl`; answers DOC-SPEC 15 "Questions for the spike" (rev 827), against
DOC-SPEC 11 "Shared state" and "Scheduling", D-72, D-73 and W-8. **Status:** built

## Scope

A standalone prototype in `spike/llvm-runtime/`, its own Cargo workspace so the gate never builds
it. It does not build `agl build`. It holds:

- **A runtime in Rust** (GT-1, a spike choice: DOC-SPEC 16 leaves the runtime's language open).
  Stacks are mmap'd per task: 256 KiB reserved, committed by the kernel as touched, the lowest
  page a guard. The context switch is hand-written for arm64. The scheduler is M:N, with a run
  queue and a `runnext` slot per worker, work stealing, and a monitor thread for preemption.
  Channels hand a value straight to a waiting receiver, which runs next. `select` locks its
  channels in address order. A timer thread backs timers.
- **The two DOC-SPEC 15 workloads as hand-written LLVM IR** calling the runtime's C ABI:
  coro-prime-sieve (a chain of filter tasks) and fan-in through `select` with a 1 ms timer arm.
  There is also a pure sieve of Eratosthenes, which is where the back-edge check applies.
- **Question 3**: a trap in one task, and stack overflow with and without a handler.

D-73 holds by construction: the runtime locks only its own structures (channels, run queues, the
idle and timer state), in one fixed order: channel locks by address, then one run-queue lock at a
time, then the idle mutex. The timer heap is never held with a channel lock. No user value is
ever locked; channels carry copies.

The stackless-coroutine variant of the sieve (LLVM `coro` intrinsics) was not built. It was
optional, and the memory comparison below is an estimate for that reason.

Reproduce every number with:
`devenv shell -- cargo run --release --manifest-path spike/llvm-runtime/Cargo.toml` (about 25 s).

## Numbers

Apple M1 Max (8 performance and 2 efficiency cores), macOS, 16 KiB pages, clang 21.1.8 at `-O2`,
release Rust 1.100.1. N = 8 workers, the median of 5 runs. Raw output is in
`spike/llvm-runtime/results.md`.

| Measurement | Result |
| --- | --- |
| Memory per idle task (100k parked on `recv`) | 16.2 KiB committed (one 16 KiB page plus about 200 B of task struct and closure); 256 KiB of address space reserved |
| Spawn, run and end an empty task | 2.8 µs with a fresh stack (mmap and mprotect), 0.46 µs with a pooled stack |
| Context switch, bare `rt_switch` | 12 ns |
| Yield, from task to scheduler to task | 52 ns |
| Channel hand-off, one way | 66 ns on 1 worker; 78 ns with 2 workers (the pair stays on one worker, since `runnext` is not stolen: this is not a cross-thread hand-off) |
| coro-prime-sieve, n = 1000 (whole run, thread start and stop included) | 129 ms on 1 worker; 31 to 42 ms on 8 across runs (3 to 4×) |
| coro-prime-sieve, n = 2000 (whole run) | 685 ms on 1 worker, 94 to 126 ms on 8 (5.4 to 7.3×) |
| Fan-in: 8 producers × 250k, `select` over 9 arms (whole run) | 13.8 M msg/s on 1 worker; 4.8 on 2, 2.7 on 4, 2.1 on 8 |
| Back-edge check, pure sieve n = 20M | off 28.7 ms; on every back-edge 38 to 43 ms (+33 to +49%); once per 4096-iteration strip 28.8 ms (+0.3%; −3 to +16% across runs) |
| Back-edge check, sieve filter loop | no measurable difference (the loop blocks on every iteration anyway) |
| Ping-pong beside a hot pure loop, 1 worker | check off: one 151 ms stall, the whole loop; check on, either form: worst stall 3.1 ms |
| A dummy C call | 0.94 ns direct on the task stack; 4.12 ns switched to the worker's OS stack (+3.2 ns) |
| Trap unwinding five frames | about 80 µs a trap |

## Question 1: does D-72's stack-per-task default hold?

**On time, yes.** A switch costs 12 ns, a yield 52 ns and a hand-off 66 ns. Spawning from the
pool costs 0.46 µs. A C call pays 3.2 ns to switch to the worker's stack. Nothing here argues for stackless
coroutines.

**On memory, the floor is one page per task.** On 16 KiB-page arm64 macOS that is 16 KiB for each
idle task, eight times Go's 2 KiB starting stack. 100k idle tasks commit 1.6 GiB. On 4 KiB-page
x86-64 Linux it should be about 4 KiB, but that was not measured. A stackless filter frame would
hold its live values (two handles, a prime, a slot): tens of bytes. This argues for the fallback
only if G2 must hold around 10^5 or more idle tasks per process on 16 KiB-page machines. The
defaults hold for the workloads measured. If DOC-PLAN's G2 criteria set a task count, check it
against "one page per idle task". The mitigations that keep stacks are: return a pooled stack's
pages with `madvise`, or carve stacks from one large mapping (see the Linux risk below).

**Multi-worker fan-in scales badly.** One consumer fed from 8 workers runs at a sixth of its
single-worker rate. The cost is cross-core wake-ups, not `select`: on 1 worker `select` over 9
arms sustains 13.8 M msg/s. Three scheduler choices helped and are kept:
- A victim's `runnext` is never stolen. This halved the 2-worker ping-pong (195 to 93 ns), mostly by keeping the pair on one worker.
- Idle workers spin for 50 µs before they sleep. This took the 8-worker sieve from 50 ms to about 35 ms.
- Idle workers look for work through per-worker queue-length counters rather than by taking every queue's lock. This took 8-worker fan-in from 1.6 to 2.1 M msg/s. A single shared counter instead made the sieve slower, from 33 to 48 ms.

None of them fixed fan-in. This
is a runtime-tuning problem, not a stack-model one, and stackless coroutines would meet it too.

## Question 2: the back-edge check

The check is a `load atomic i8 … monotonic` of the running task's preemption byte (its address is
fetched once per function, since it is constant for the task's life) and a branch to a cold
`rt_yield`. On every back-edge it costs two instructions (`ldrb`, `cbnz`), but it blocks
vectorization: the sieve's counting loop loses its NEON body, 23 vector instructions to 0, and the
pure sieve gets 33 to 49% slower. **Strip-mined** (check once per strip of at most 4096
iterations), the cost is within noise and the strip bodies vectorize again. Either form bounds
starvation: on one worker a ping-pong pair beside the hot loop stalls 3.1 ms at worst, against
143 ms (the whole loop) with no check. 3.1 ms is three 1 ms slices: the monitor samples once a
slice, then the hand-off pair runs a slice of its own before it is preempted.

When the flag is set is a runtime choice (GT-4). A monitor thread wakes every slice. A worker
whose scheduling tick has not moved since the last sample has run one task, or one hand-off
chain, for a whole slice. If a task waits for that worker (its queue, its `runnext`, or the
inject queue), the monitor sets the running task's flag. The worker clears it when it next picks
a task. Switch points (channel operations, `select`) honour a set flag by yielding first, so a
hand-off chain cannot keep a worker forever. Task structs are pooled for the runtime's life, so a
monitor that writes the flag of a task that has just ended costs at most a spurious yield.

## Question 3: how a trap releases what a task holds

**Unwinding with landing pads (GT-2), shown working.** A trap is `rt_trap(code)`, a Rust panic
with a typed payload (`extern "C-unwind"`). Every frame that holds a counted value or a resource
makes its calls through `invoke`. The `cleanup` landing pad, under `__gcc_personality_v0` (which
runs cleanups for any exception class), runs the resource's abandon action, releases the counted
values and `resume`s. The unwind stops at `catch_unwind` in the task's entry frame, on the task's
own stack: the isolation boundary. In the demo a task holds five counted values across five frames
and one resource, then traps five frames down. Afterwards no counted value is live (0 before,
0 after), the abandon action ran once, four non-trapping tasks closed their resources normally,
an unrelated ping-pong pair finished, and the process went on.

This needs the stack per task: the unwinder walks the trapping task's own stack up to its entry
frame. Landing pads cost nothing until a trap, unlike a per-task record of live values, which
costs a store on every acquire and release. A trap is slow, about 80 µs on macOS for five frames
(libunwind looking up compact unwind info, not tuned). Traps are the exceptional path.

What the compiler must do:
- emit `invoke` for every call that can trap while the frame holds a counted value or resource,
  and never mark such functions `nounwind`;
- emit no `thread_local` access that is cached across a call that can switch tasks (the runtime
  keeps its own TLS read behind a non-inlined function);
- keep the unwind from crossing C: a foreign wrapper catches at the boundary (DOC-SPEC 15 "The
  operating system and foreign code").

**Stack overflow (GT-5).** With a guard page and no handler, the fault ends the process: SIGBUS
(signal 10) on macOS. Unwinding cannot start from a fault. With a handler on an alternate signal
stack, the runtime sees that the fault address is in the running task's guard page and rewrites
the saved pc and sp so the thread resumes in an escape function on the worker's own stack, which
ends that task. In the demo the process survived and another task finished. The task's frames are
abandoned unreleased, though: counted values leak and abandon actions do not run. A task that
overflows inside a `Locked` cell's `with` would leave that cell locked for good, unless the
runtime tracks held cells per task and poisons them. The handler is platform code (the `ucontext`
layout differs by OS and architecture). The compiler must also emit stack probes
(`"probe-stack"="inline-asm"`) for frames larger than the guard page, so a big frame cannot skip
over it. Which behaviour to promise is the user's call; the release-notes sentence DOC-SPEC 15
asks for applies either way.

## The lowering table, restated for LLVM (rows the spike touched)

| Source | LLVM |
| --- | --- |
| Function with a second-class or resource parameter | A plain function with the C calling convention on the task's stack. No coroutine transform: a blocking operation is a call into the runtime (`rt_chan_send`, `rt_chan_recv`, `rt_select_recv`) that may switch stacks and return on another thread |
| Pure function | A plain function. Each loop checks the task's preemption byte once per strip of at most 4096 iterations (`load atomic i8 monotonic`, cold branch to `rt_yield`), and drops the check where the interval proves the trip count small |
| `Int` | `i64`, with `llvm.sadd.with.overflow.i64` (and its siblings) branching to `rt_trap` |
| Task group | `rt_spawn(entry, env)` with a heap environment the task frees. Joining the group was not prototyped |
| Trap | `rt_trap(code)` raises a typed unwinding exception. Frames release through `invoke` and `landingpad cleanup`, and the task's entry catches it |
| Resource | A value whose normal exit calls its close and whose `cleanup` landing pad calls its abandon action |
| `select` | One call, `rt_select_recv(arms, n, &value, &ok)`, which returns the arm. It locks the channels in address order and picks at random among ready arms. Receive arms only in the spike |
| Calls into C | `ccall_on`: move sp to the worker's OS stack, call, move it back (+3.2 ns) |

Not touched: strings and collections, records and sums, parameter modes, interfaces, capabilities,
return traces, values that cross tasks (only `i64` crossed), and `defer`.

## Open risks

- **arm64 only.** The switch, the initial frame and the overflow handler's `ucontext` offsets are
  arm64 and were run only on macOS. x86-64 and Linux are not done.
- **Linux mapping limit.** Each stack is two mappings (stack and guard). The default
  `vm.max_map_count` of 65530 caps a process at about 32k tasks unless stacks are carved from one
  large reservation.
- **Memory floor is one page per task** (question 1). It needs a G2 task-count target to judge.
- **Multi-worker fan-in** loses throughput as workers are added (question 1).
- **Stack overflow** either ends the process or leaks the task's frames, and can leave a `Locked`
  cell held (question 3).
- **Overflow inside runtime code.** If the guard page is hit inside an `rt_*` call (in `send`, `spawn` or malloc), the escape abandons a held runtime lock, and the runtime hangs instead of ending one task. A real runtime would check headroom on entry to each `rt_*` call and trap before it takes a lock. Frames larger than the guard need stack probes, or they skip into the neighbouring mapping; the spike's IR does not emit them.
- **No switch point during unwinding.** Rust's panic count is per thread. A landing pad or abandon action that reaches a switch point could resume on another worker and corrupt that count. The compiler must not put a switch point in a cleanup path; nothing in the spike enforces this.
- **Trap cost** is about 80 µs on macOS.
- **Spin locks** guard runtime structures. A holder descheduled by the OS makes others spin, then
  `yield_now`. Fine for a spike; production wants a futex fallback.
- **No unwind info for the trampoline**, so backtraces stop at a task's entry. The trap path does
  not need more.
- **An abandon action must not block**, for the reason in the unwinding item above. The spec says
  nothing on this yet.
- **The monitor thread** wakes every millisecond even when idle (a power cost); slice length is a
  tuning knob.
- **Stackless variant not built**, so the question 1 comparison is measured on one side and
  estimated on the other.

## Seen, not filed

- `docs/design/README.md` asks for a one-page note; a spike's write-up does not fit that, and this
  one is longer.

## Review

- rust-reviewer (spike code, d559b8a): fix-then-ship. The following findings were fixed:
  - BLOCKER: an unbuffered receive read the sender's value after waking it.
  - MAJOR: the inject queue was starved by a busy local queue; every 61st pick now polls it first.
  - MAJOR: `yield_cost` counted the root task's yields.
  - MAJOR: a yield did not wake idle workers, and idle workers spun on queue locks.

  The overflow-in-runtime and probe findings are recorded under open risks, since they need the
  real runtime. The MINOR findings were fixed by relabelling rows (hand-off on 2 workers, the
  whole-run timings) or recorded as risks (no switch point while unwinding).
