# 997: Built programs run on several cores

**Implements:** DOC-SPEC 10 "Sharing between tasks", 11 Scheduling and Data parallelism, 15 rows Value crossing tasks, `Locked`, `select`, and "Lessons from Go's runtime". **Pitfalls:** IMP-19, IMP-20, IMP-27, W-7; INV-10, IMP-16 unchanged. **Status:** reviewed

## Scope

A built program under the real `Io` runs its tasks on up to one worker thread per core, and `par_map` uses idle workers. Seven PRs, 0 to 6 (last section); one worker stays the default until the last (BK-126). What may be shared between tasks does not change. Simulated `Io` keeps one thread, `par_map` included, so INV-10 holds as it does now. No invariant is weakened.

Not here: a lock per channel, direct hand-off to a waiting receiver, `agl run`.

### Numbers behind the choices

M-series, 8 fast and 2 slow cores; best of 3 (programs) or one run (the rest); `agl` built from e04feb36 in release mode.

| Program | AGL now | Go | Go, one core | Bar (2x Go) |
| --- | --- | --- | --- | --- |
| `pipeline` 3000000 | 1.87 s | 0.33 s | 2.37 s | 0.65 s: 2.9 times faster than now |
| `par-map` 200000 | 3.08 s | 0.26 s | 2.17 s | 0.53 s: 5.9 times faster than now |
| `tasks` 40000 | 0.51 s | 0.57 s | 0.47 s | 1.13 s |
| `select-fan-in` 200000 | 0.49 s | 1.01 s | 0.54 s | 2.01 s |

`net-pong` was not measured for this note.

| Step | Cost |
| --- | --- |
| Waking a parked thread, one way | 1,660 ns |
| One pass of the `tasks` ring (4M passes in 0.5 s) | about 125 ns |
| Lock and unlock, nobody else there | 6.6 ns |
| The same lock, 10 threads, 4.2 µs of work between uses | 5.3 µs a round, against 4.2 alone |
| The same lock, 0.4 µs of work between uses | best at 4 threads; at 10 threads slower than one thread |
| Call frame opened and closed: global / address from the stack pointer / thread-local / thread-local through a call | 1.76 / 1.75 / 1.99 / 2.47 ns a call |

## Design

### 1. A task may move to another worker at any switch

Each worker has a line of ready tasks. A task that becomes ready joins the line of the worker that woke it. An idle worker takes a ready task from another line, whether or not that task has run before.

*Rejected: fixing a task to the worker that first runs it.* `pipeline`'s eight pool tasks start, find an empty channel and park within a microsecond each, before a second thread is awake. All eight would be fixed to one worker. Spreading tasks at spawn avoids that but makes each pass of the `tasks` ring a thread wake: 4M × 1.66 µs = 6.6 s against a bar of 1.13 s.

Moving is safe because no address of a thread's is held across a switch (GT-15), which choice 2 makes true of emitted code.

### 2. Task state sits at the top of the task's own stack

Stacks are rounded up to a power of two and aligned to their size, so the stack pointer and a mask give a `Head` in the stack's top bytes. It holds what is now global and swapped at each switch: frames, pending flag, report, trap data. It also takes `@agl_exc`, `@agl_passes`, the table seed and the `HELD` count. PR 2 adds the last two: the debug ledger, and a `worker` pointer that is written each time the task resumes, which the heap per worker needs at each allocation and free.

The address never changes, so LLVM may keep it across a switch; `worker` is an ordinary load, which any call makes stale. The mask is an immediate in emitted code and an emitted constant to the runtime. Switches get cheaper, since `Regs` is no longer copied.

- `main` runs on such a stack too. So does each worker's idle loop, with a head of its own.
- Default stacks are 1 GiB of address space, so to waste little on alignment they are cut from slabs of 64, or singly when a slab is refused; a refusal of one is `OutOfMemory` as now (GT-14). Ended stacks are reused after their used pages are given back. Linux keeps at most 256 and unmaps the rest, so a slab may lose stacks from its middle, which nothing records or needs to; macOS, where a kept one costs 300 bytes and unmapping is slower, keeps all. Sanitizer builds map each stack alone and reuse none.
- Poller helper threads and signal handlers run on other stacks and must not ask for the head. Each worker has its own alternate signal stack, which starts with its worker pointer.
- As PR 1 built it, and what PR 3 must change with it:
  - Emitted code reads and writes the head plainly. `cap` needs atomic accesses on both sides once another thread stores 0 there (choice 7).
  - Those accesses are `!nosanitize`, so the thread sanitizer says nothing of a race on the head.
  - `@agl_head` is `memory(none)`, which holds only while a task keeps its stack. Code that goes on on another stack must not be inlined into code that has asked for the head.
  - Nothing yet stops a helper thread without a task stack from asking for the head, and what it gets is then a wild address. PR 3 adds a debug check.

*Rejected:* thread-local storage (13 to 40% slower on calls, and LLVM may reuse a stale address after a move); a reserved register (prebuilt `core` does not know it); a hidden parameter (every closure and release helper changes shape).

### 3. One scheduler lock

`SCHED` guards the board, lines, channels, wait lists, groups, joins, cancellation, timers and the poller's records. It is a word of our own: an acquiring swap, a short spin, then a sleep on a gate (a pthread mutex and condition used only by sleepers and never held across a switch). A pthread mutex would be released on another task's stack, a foreign unlock to the thread sanitizer.

On Linux a worker may own it (`bias.rs`, #1056). One that took it 1,000 times in a row then takes it with plain stores: it says that it is inside, and looks whether it still is the owner. Another that wants it takes the word, which the owner no longer does, ends the ownership, has the host order the stores of every thread (`membarrier`), and waits until the owner is out. Whether a worker is inside is noted with the worker and not with the lock. Else one that was the owner long ago, and goes on only now, could say of the next owner that it left. Without `membarrier`, which macOS does not have and a sandbox may refuse, nobody owns the lock. The host's calls for a task's stack run without it: opening a new one, and emptying those of ended tasks, up to 16 at a time.

No user code and no counted release runs under it, since a release can drop a `Sender`, which takes the lock. Each place that releases today detaches the value under the lock, unlocks, then releases:

- `drop_queued`, and the poller's `drain` for an abandoned job;
- `agl_rt_cancel` and `agl_rt_task_release`, through `empty`: the value and the group link are detached together;
- `finish`: when nothing can take the value it detaches and releases it, takes the lock again, looks again (a handle may have gone or a cancel come meanwhile), and only then publishes `Done`.

- **No lost wake.** A task tests its condition, links itself and parks under one hold of the lock. Whatever ends a wait changes state under the same lock.
- **Parking.** `pause` now decides, and even sleeps, on the parked task's stack; another worker could resume that task before its registers are saved. The lock is instead held across `arch::switch` and released by the side that arrives. A worker with nothing to run switches to its idle stack first. So nobody sees `Done` before the ended task is off its stack.
- **`select`** tests and links all arms under the one lock (Spec gaps).
- **Cancellation.** `cancelled` becomes atomic. It is set under the lock and read without it at switch points; a park reads it again under the lock.
- **`Locked`.** The cell gets a word: free, held, held with waiters. Uncontended `with` and `read` are one compare-and-swap to take the cell and one, held to free, to let it go. Otherwise the task takes `SCHED`, takes the cell if it is free by then, else sets the waiters bit, links itself last and parks. An unlock whose swap fails, the bit being set, takes `SCHED` and hands the cell to the first waiter (BK-115's rule) with the word never free, or stores free if the list is empty by then. So a task that loops on `with` cannot starve one that waits. A waiter that is cancelled gives `Err(Cancelled)` (TK-5) and, if the cell was already its own, hands it on. A trap in a body unlocks the same way. The new holder joins the unlocker's line, so a hand-over needs no thread wake. A body cannot take a second cell, having no capability, and does not yield (BK-122).
- **`Locked.read` has a use after free waiting in it.** The runtime copies the value out and the emitted code adds the owner afterwards (`emit/chan.rs:314-324`). Another task's `with` can free the value between the two. A retain helper passed to `agl_rt_read` adds the owner before the unlock.
- **Poller.** One idle worker at a time waits in the kernel, with `SCHED` released, then records the events under it. `poll.rs` assumes one thread in three places:
  - `record` follows the `Watch` address in an event, which `release_sock` or a closed listener may have freed since the wait. While a wait is in flight, `free_watch` puts the watch on a retired list, freed once that wait's events are recorded.
  - `drain` reads each word of the wake pipe as a finished job. Word 0 is reserved as an interrupt, with at most one in the pipe. An earlier timer, a changed watch or work for the poller's worker sends it.
  - `Watch::park` clears the ready bit *after* the call that would block, and so loses an event that arrives in between. It is cleared before the call, and a park that finds it set calls again.
- **Sockets.** Two halves may be in calls on two threads. An abort shuts the socket down at once; the last call to leave closes the descriptor, so its number is not reused under a running `read`.
- **Output.** `agl_rt_print` makes two writes, so lines could tear. One lock per stream covers a whole line.

Lock order: cell word, then `SCHED`, then the pool's page lock. Stream locks are taken alone.

*Rejected for now: a lock per channel.* It needs the select order, and a protocol between channel locks and the lines. One lock is enough at a few µs of work between uses, `pipeline`'s shape and, we expect, `net-pong`'s. It is bad at 0.4 µs, traffic that choice 4 keeps on one worker. It is reopened if workers in PR 5 wait for `SCHED` over 10% of their time on any suite program.

As PR 4 built it, and what PR 5 must know:

- **The lock is a value.** `sched::run::lock()` gives a `Guard`, and only a `Guard` reaches the `World` (board, stacks, timers, random draws, poller). `pause`, `block`, `yield_now` and `soft_yield` take or give one, so a call goes on in the hold in which it was picked. A switch forgets the guard and `arrive` adopts it on the other stack. What one worker alone uses (the running task, its turn, the task that just ended) is `Own`, reached from the `Worker`.
- **A debug build stops** when a counted owner goes, a task's value is released or a message is dropped with the lock held (`sched::unlocked`, first in `count::give_up`), when a wait list is woken without it (`sched::locked`), and when `pause` starts with `held()` true. The last was planned for PR 5. Unit tests pin the checks at a counted owner and at a message, and the one in `lock` that a worker does not take the lock twice. No test pins the others: at a task's value, a cell's value and a job's record, at a wait list, and in `pause`. The unit tests leave out `sched::run`, with a task's value and `pause`, and `locked`, as they wake lists without the lock.
- **A release leaves the lock as a value too**: `chan::Left` (messages of a closed channel), `chan::Gone` (a channel nobody holds), `sched::Value` (a task's result), `poll::GivenUp` (an abandoned job). Each is made under the lock and released after it.
- **`finish` wakes the joiner and the group's end before it releases the value** that nobody can take, and again when it publishes `Done`. Without the first wake, a task that the release wakes would run before them, which is not today's order (BK-111; `agl-run/0376`). A waiter judged in between stays in its list.
- **`par.rs` has no lock of its own.** The last helper to leave queues the parked caller itself and wakes the worker that sleeps (`World::rouse`): an interrupt of the poller if it waits there, else the gate. `latch`, `ENDED` and `END` are gone.
- **A socket is not shut down on an abort**, against the plan above. A `shutdown` sends FIN, and the peer would read the end of the stream where NS-4 wants `Reset`. Descriptors never block, so the last call to leave closes soon after, with a reset.
- **A host call runs without the lock** (`net::run::host_call`): it clears the ready bit under the lock, calls, and a park that finds the bit set again calls again. Exceptions: `stdin` reads a ready descriptor under the lock, and `net::accept` on a listener that closed during the call stops the program as an internal error. One worker reaches neither problem. Nor does it reach two branches of `host_call`, which PR 5's cases must cover: `closes(fd)` after `leave`, and the `is_over()` arm after a host error.
- **`Poller::begin` answers `None` while another worker waits**, and `decide` then looks again at once. With several idle workers that spins: all but one must sleep on the gate.
- **`World::asleep` is one field**, for one worker that sleeps. PR 5 needs one per worker, and `rouse` a choice between them. A worker that sleeps to a timer with nothing on the host (`cap::sleep_until`) cannot be woken at all.
- **An interrupt is sent once until it is seen.** `Poller::interrupted` is set under the lock, before the write. The pipe's write end blocks, so where the pipe is full the sender waits for a `drain`, and until then no other interrupt is sent.
- **The poller is made at its first use**, for `std.proc` now after the child is spawned, not before. One that cannot be made stops the program with that child running.
- **Nobody borrows a whole `Locked` cell.** `chan::Cell`'s functions take the pointer, since another worker may take the word or add an owner while one has the lock.
- **What several owners share is read through `&Head`**, whose count is atomic: `head()` in `list.rs`, `table.rs` and `tree.rs` gave a `&mut` before, even to read. `head_mut()` is for the caller that alone owns the object. `slots.rs` had the same fault in one call.
- **What it costs at one worker**, medians of 11 alternating runs against main: `tasks` 0.532 s from 0.503, `select-fan-in` 0.501 from 0.458; `net-pong`, `pipeline`, `groups`, `file-io`, `binary-trees`, `fib` and `par-map` even, the last at 10 workers too. A `Locked` value is 11% slower with the plain loads and stores of the next point: 80 million uncontended `with` calls take 1.29 s from 1.16, 1.6 ns a call.
- **Until a second thread is made, the lock and a cell's word use plain loads and stores** (`lock::share`, called before the thread is created). Two read-modify-writes for each use cost far more on x86-64 than on the Mac: `select-fan-in` was 32% slower on GitHub's Intel 6973P and 9% on the Mac. Without them it is 2% slower on the Mac. With several workers the cost is back, so count the uses for each message.
- **Not done here, as one worker cannot reach it**: the retain helper for `agl_rt_read` (`emit/chan.rs`), a lock for a whole printed line, and the listeners of a simulated network, which `sim/net.rs` keeps in a static.
- **A thread that runs tasks calls `races::starts()` before it takes the lock.** The thread sanitizer then does not see the lock's own order, so it still finds a hand-off that only the lock covers.

### 4. A worker is woken for a task that has waited, not for a task that is ready

Each worker has its own queue of candidates as well as its line, so a task goes to the worker that woke it, whoever judges it.

- **The watcher** is one idle worker. Any enqueue, a spawn or a woken candidate alike, wakes one if none is watching: `g.spawn(work)` before `fib(45)` has no later decision that could. It sleeps 100 µs, then under `SCHED` settles every candidate and marks what is ready. What it finds marked already has waited 100 µs, about 60 thread wakes, and it takes that task, after waking the next watcher if more is ready. So no clock is read at an enqueue. PR 5 tries 20 to 200 µs.
- **Its cost.** While nothing is old it doubles its sleep to 1 ms, and it stops after 10 ms with nothing ready. An enqueue costs its worker one load and a branch, and a thread wake at most once per 10 ms. The `tasks` ring keeps a watcher looking 1,000 times a second, by estimate under 1% of another core, and its tasks never wait long enough to move. An idle server enqueues nothing, so nothing wakes there (BK-122's objection to a monitor). When only the poller's worker is idle, it watches too, by bounding its wait.
- **Before it parks**, an idle worker looks again under `SCHED` for work it may take, and joins the idle list in the same hold. If nobody is watching and any line or candidate queue is not empty, it watches instead of parking: the enqueue may have found every worker busy.
- Threads are made at the first wake, so a program with one task and no `par_map` never has a second.
- **Deadlock** is judged under `SCHED` by the last worker to go idle: tasks alive, none running or ready, no candidate, no timer, no host wait, no open `par_map` job. That is every source of a wake, so the report stays exact (BK-37).

With one worker the order is BK-111's, unchanged. With several, it holds within a line.

As PR 5 built it (`sched/run/idle.rs`, whose head explains the parts), and what PR 6 must know:

- **An idle stack is no worker's own.** A pausing task decides on its own stack and keeps the lock for that. If nothing is ready, its worker goes to an *idle stack*, a record like a task's but on no board, and only there lets the lock go. A worker takes any spare one. Each worker brings one, the first when the first task is spawned: once tasks have used up what the host maps, a wait would find none. A worker that comes to one does not repeat the decision that sent it there.
- **Four ways to sleep.** One worker, the keeper, waits on the poller. One watches. One of the sleepers has promised to see to the first timer. The rest are parked. With `AGL_WORKERS` unset or 1, `lie_down` takes the old path: no watcher, no gate, an unbounded wait on the poller.
- **Who wakes the watcher.** Whoever lets the lock go while nobody watches (`Guard::drop`). `Crew::quiet` says whether that is so and a worker could come, so that it costs one load and a branch. Workers are made one at a time, off the lock.
- **A cancellation is work too.** `Task.cancel` may end any wait, and the caller may go on for long in calls. It marks the canceller's lane (`Lane::rescan`), which is not empty then, and whoever next looks after that lane judges every live task there. So the task goes to the canceller's line, as a woken one does (BK-149).
- **What is old** is a mark in each lane: the watcher counts what it leaves ready there, and takes only a task that was ready at its last look.
- **A worker that goes on leaves nothing unseen.** If nobody watches then and a lane has a task, it sets `Crew::more`, so that the next to let the lock go wakes another. That holds for one that never watched: while a worker is being made nobody else is woken, all count on it, and it may go straight to an item of a `par_map`. If the thread is refused, whoever asked for it does the same, and the keeper has to look.
- **`rest()`** is the end: `main` waits until every other worker sleeps, and none looks for work again. No worker exits before the process.
- **`par_map`'s helpers are these workers** and run items on their idle stack. `helps()` is gone from `agl_rt_preempt`. An item may yield, and `par.rs` has no threads or sleep of its own.
- **`lock::share()` comes before `pthread_create`** in `make_worker`, the one place that makes a thread which takes a lock. The poller's job threads take none. Whoever gives one a lock must call it in `Made::start` too.
- **Descriptors.** `poll::new_fds()` is held from the call that makes one until it is marked close-on-exec, and around `posix_spawnp`. Without it a child started by another worker would inherit it, where the host has no call that does both.
- **A listener cannot close during its `accept`**: it is a resource, `accept` borrows it, and it has no `close` (SL-17). So the internal error for that stays.
- **`die` is for one worker.** libc's `exit` may not be called twice, so the second waits in `pause`. Two workers that fail at once may both write their line.
- **Stress.** With `AGL_RT_STRESS=<seed>` in a debug build, half of the ready tasks are taken at once, the watcher naps 1 µs, and one unlock in 8 is followed by `sched_yield`. Each seed has a stream of its own (`SplitMix64::start_of`). `build_suite` runs each case that starts tasks or calls `par_map` on four workers, and then under three seeds, or those in `AGL_STRESS_SEEDS`. The `stress` workflow, started by hand, runs as many as asked. Under stress a case is judged by its whole output if its `env` says `AGL_WORKERS=4`, else by its status, its counts and the debug checks.
- **Under the thread sanitizer** `build_suite` stays at one worker, and the step `tasks` runs the same cases on four with real ordering visible.
- **At 10 workers** all bars are met, medians of 11 runs on an M-series Mac: `pipeline` 0.23 s, `tasks` 0.58, `select-fan-in` 0.52, `par-map` 0.37. `net-pong` in thousands of requests a second (6 rounds twice, 11 at 1,000 clients):

  | Clients | Go | 1 worker | 10 workers |
  | --- | --- | --- | --- |
  | 1 | 34.5 | 34.2 | 33.9 |
  | 50 | 80 | 128 | 90 |
  | 50, 16 in flight | 1,148 | 1,317 | 1,234 |
  | 1,000 | 80 | 124 | 87 |

- **More workers make `net-pong` slower, by 30% at 50 and at 1,000 clients.** Its handlers do almost nothing, so spreading them buys nothing, and `redis-benchmark` has one thread. PR 6 makes this the default, so it should look at this first.
- **The choice of one lock is due for another look (choice 3's 10%).** In a build that counts each use of a runtime lock, those for lines and descriptors too, all workers together waited for one 23% of the time in `net-pong` at 1,000 clients, 1.7% at 50 with 16 in flight, 0.4% at 50, and 1.5% in `pipeline`. A request takes it 10 times (0.6 with 16 in flight), a message of `tasks` twice, one of `select-fan-in` 7 times. A host call takes it before and after itself, and again to park: joining the end of one with the start of the next would be the first thing to try.
- **#1003**: with 16 in flight the median latency is 0.57 ms at one worker, against Go's 0.39, while more requests are answered. The one thread is busy all the time, so 50 clients wait in line for it. At 10 workers it is 0.39 too.
- **At one worker** against 456a4a0d: `tasks` 0.547 s from 0.529, 3.5% slower, over the bar of 3%; `dijkstra` 3.0% and in CPU time 2.0%, `word-count` 2.0%, `par-map` 1.3%, `select-fan-in` 2.9% faster, the other programs within 1.2%. Against `main` with `lock::share`, `par-map` is even, and `tasks` and `select-fan-in` are 3.4% slower. A ring pass retires 10% more instructions. The code that judges a candidate has two callers now, the decision and the watcher, so the compiler no longer inlines it all. Forcing that, and a plainer `Guard`, gained nothing.

As PR 6 built it, first half (`net.rs`, `lock.rs`, `sched/run/idle.rs`), measured with `net-pong`:

- **Where the time went at 10 workers.** Not to the lock at 50 clients: 0.2 µs of wait for each request, out of 4.7 µs more CPU time. Two thirds of all resumed tasks changed worker (129,000 of 200,000), but only 2,100 of those had waited and were taken. The rest moved with the poller: while the keeper ran the tasks of one batch, the watcher found nobody at the poller and took it over, and with it the next batch. So batches were smaller (2.6 events a wait, from 4.2), and `redis-benchmark` too spent 40% more on each request. At 1,000 clients all workers were awake, and the lock was the cost: 22,000 sleeps for it in 100,000 requests, and 19 µs of wait for each request.
- **Short tasks stay with one worker.** While the mean turn takes under 7 µs (`SHORT`), a worker with nothing to run leaves the poller to another that came from it in the last 100 µs, if somebody watches and another worker is awake (`sched/stay.rs`, whose unit test covers each condition; BK-153). The last one awake always takes the poller, and the watcher does once nobody has looked for 100 µs, so an event beside a long call is seen within about 1 ms. No program pins that bound: with it gone, the watcher gives up after 10 ms and the poller is taken then. The worker that came from the poller last never leaves it: nobody else is on the way back there. Before that was so, 5,000 round trips beside a long recursion took 855 ms, from 58 (`agl-run/0390` compares the pace beside such calls with the pace without them; it asks for 3 workers, not 4, so that `build_suite` does not judge its times under stress, whose yields make a round take up to 10 ms on a busy machine). `net-pong` has turns of about 5 µs on the Mac this was measured on. `SHORT` was chosen there: a machine 1.4 times slower would go past it, so measure it on the Linux runners before the default changes. Without the bound on the mean, a server whose handler works for 50 µs answers 30,000 requests a second to 10 clients, from 51,000: `net-pong` alone does not show that.
- **One hold of the lock covers a switch point and the start of a host call, the end of a call and the park, and the wake and the next call** (`Socket::next`). A request takes the lock 7 times, from 10. What is left: a message 2, the switch point and start of a read or write 2, the end of one that did its work 2, and the end of a read that found nothing, with the park, 1. A hold is never kept over the call.
- **Who lets the lock go wakes one sleeper, not all.** The one woken takes the word as awaited, so it wakes the next. At 1,000 clients that saves a quarter of the CPU time on macOS. On Linux it still wakes all: glibc before 2.41 can lose a `pthread_cond_signal` (its bug 25847), and Ubuntu 24.04 has 2.39. Trying 400 times before the sleep, not 100, gained nothing.
- **At 10 workers**, thousands of requests a second, medians of 11 alternating runs:

  | Clients | 1 worker | 10 workers before | 10 workers now |
  | --- | --- | --- | --- |
  | 1 | 35.5 | 35.1 | 35.4 |
  | 50 | 128 | 91 | 126 |
  | 50, 16 in flight | 1,314 | 1,221 | 1,238 |
  | 1,000 | 124 | 86 | 117 |

  The last column is from 72178b9d. With the rule that the last one back never leaves the poller, 1, 50 and 50 clients with 16 in flight give 35.4, 125 and 1,233. At 1,000 clients four runs on a busier machine gave 93 to 103, between 5% more and 7% less than 72178b9d in the same run, and 79 to 85 before PR 6.

  A handler that works for about 10, 50 or 450 µs answers as many as before, within 4% (the most is 75,800 from 78,400, at 10 µs and 10 clients). `par-map`, `pipeline` and `select-fan-in` are within 1% with one worker and with ten, and `tasks` is 3% and 6% faster. `par-map` retires the same instructions as before; earlier builds of this change were 1% slower on it by where the code lay.
- **Not built, as each is a new decision.** With the call count, the ready bits and *given up* in one atomic word, a call that need not park would take no lock. And a read that filled only part of its buffer could park without the read that finds nothing, if the end of the stream, which may come in the same event, were remembered.
- **#1003 comes from BK-122's clock, not from the scheduler's lock.** With 16 in flight one worker answers 1,310,000 requests a second, as at 25c95e07, and 6b4f06aa 1,780,000: 0.75 and 0.48 µs of CPU time each. Half of the server's time is `agl_rt_preempt` reading the clock. `net-pong` goes over each byte it read, and its loop calls `Writer.write`, which counts as a member that is not cheap, so it asks at every pass. In a trial where one ask in 16 reads the clock, one worker answered 1,747,000 and ten 1,790,000. A count of asks lets a loop with slow passes keep its worker for 15 checks more than 1 ms. What was built bounds the time between two reads instead (BK-122, design 984).
- **At one worker a ring pass is cheaper.** `tasks` took 0.515 s of CPU time before PR 5, 0.540 with it and 0.525 now; it retires 3% more instructions than before PR 5, from 11%. `select-fan-in` took 0.456, 0.472 and 0.468.
  - A task that parks in a `send` or `recv` which found nothing to take or no room is not queued to be judged (`chan::has_nothing`). Its call found that in the same hold, and also that the scope is not cancelled, so only a wake or a deadline ends the wait, and the deadline goes to the clock at once (`run/0113` to `0115` deadlock without that). A channel that has something, all of it for tasks ahead, does not count as nothing: the judging decides whether this one gets some.
  - Letting the lock go is in line where nobody may have to be woken.
  - Forcing the judging into the decision, in line, retired more instructions.
  - A decision reads the clock, for 15% of a ring pass. In a trial where a program that never waited on the host or the clock does not read it there, `tasks` took 0.464 s. Built with #1003: the decision then notes the processor's counter, so a loop's 1 ms still starts there (BK-122).

*Rejected: waking at each ready task, as Go does.* Go then takes 1.01 s on `select-fan-in`, against 0.54 s on one core.

### 5. The pool: a heap per worker

A page belongs to the worker that cut it, named in its header. The owner allocates and frees in it as now. Another worker pushes a freed block on the owner's one atomic list, which the owner takes whole when a size runs out and before it parks. Fresh and empty pages move through a shared list under a lock.

`LIVE`, `ALLOCS` and `COPIES`, atomic today, become per-worker and are summed at exit. The release worklist, the crossing walk's state and the quarantine of freed objects (debug and stats builds) move to the worker too; nothing switches inside them. A ledger is found through the head, not `world().running`. The debug check "off the worker" becomes "on no worker". Exit in a debug build waits for every worker to park, then checks the ledgers.

*Rejected:* a lock on the pool, which all cores would share; a list of freed blocks per page.

**Writing in place stays safe.** Every such write asks `count::owners` (lists, boxes, tables, trees, deques, slots; no emitted code tests a count itself). A marked count of one, read acquiring (MS-8), means the asker holds the only owner, and only an owner can add one. Two owners that both see two both copy, and the last release frees the original. Unmarked storage can be reached from one task alone, so its plain counts stay right; choices 3 (`read`) and 7 (the environment) close the two places where that would fail.

As PR 2 built it, and what PR 3 must do with it (`worker.rs`, `gate.rs`):

- **A worker's record** is static for the first. Another's needs memory that is never freed, since pages, heads and the list of workers name it, and `begin()` on its own thread before it makes or frees an object. A helper kept across jobs keeps its record.
- **The head's `worker`** is written by whoever resumes a task (`sched.rs`, `resume`). A helper's own stack, on which it looks for work, needs a head with it too. No code may hold a `&Worker` over a switch.
- **Before a worker sleeps** it calls `pool::waits` on its heap, as `decide` does when idle and `konst.rs` before it awaits a constant, or blocks that others freed stay with it.
- **Exit** must wait until each worker sleeps before it sums the counts and checks the ledgers. The sums are relaxed loads, ordered by nothing else.
- **`TASKS`, `VIEWS` and their peaks** are still one number each, changed by a plain load and store: a peak is no sum of the workers' peaks. `par_map` strips make views, so PR 3 has to make these atomic, or keep them per worker and say what the peak then means. `TABLES` is atomic.
- **The debug check** finds a thread that is no worker only where it asks for its worker. Asking for the head alone (`head()`) is still unchecked.
- **Each worker keeps a page for each size it has used**, so memory grows with the workers: at most 8 MiB each, beside pages others still hold blocks of.
- **The thread sanitizer** sees the pool in `agl-rt`'s unit tests only. Compiled programs still leave it out. Threaded tests use `worker::threads::at_once`: `std` is not built with the sanitizer, so what its threads and locks order is not seen.

### 6. Constants, exceptions, traps

- `@cd<id>` gets a third state, *being made*. A second reader sleeps on it until it is made. No cycle can form, as E0260 refuses cyclic constants. A trap, or a give-up (choice 7), puts it back to *not made*, so the next reader makes it. Computing it twice is ruled out by `agl-run/0283-build-constant-made-once`.
- As PR 2 built it (`konst.rs`, BK-142), the second reader's whole worker sleeps, on one gate for all constants. So in PR 3 a caller of `par_map` that waits for its job inside an initializer must not run another job's strips meanwhile: one could read the constant that this worker is making, and sleep for ever.
- An initializer runs on an empty frame stack of its own, so its call depth starts at zero, as under `agl run` (TL-5). Today a build counts from the reader's depth: with `calls = 1000` and a constant 800 calls deep, `[-1, 500, 0].par_map(down)` traps only when built, and with several workers the first reader would decide. PR 0 fixes it.
- The exception object is in the head, one per task.
- Of several traps in a group, the first to take `SCHED` in `finish` is the group's failure (TK-7). The others are dropped; DOC-SPEC 11 leaves the order undefined.

### 7. `par_map`

The caller starts as plain `map`. After 20 µs, once help would save it 20 µs by what the last items took, it opens a job: the input, `f`, an output buffer and an atomic next index.

- **Who helps.** Only idle workers. Opening a job wakes one for each 40 µs of work, at most one for each item beside the caller's, and whoever ends a chunk wakes more when the items turn out longer. Each is on a hidden task record that appears in no count, id or deadlock report. The caller takes chunks too. With none left it parks in a state of its own, which only the last participant to leave ends: no cancellation, deadline or broken poller does. An open job counts as something to wait for, so `main` alone is no deadlock. The last to leave sends the poller's interrupt; with a broken poller the worker sleeps on the gate instead.
- **The job's state** is guarded by `SCHED`'s word, which PR 3 brings in. The unlocking store is a helper's last access to the job; word, gate and interrupt are the program's, so the caller may free the job at once.
- **Nested.** A `par_map` inside an item of another runs as plain `map`.
- **Chunks** aim at 50 µs from the measured time per item, and at most the rest divided by twice the helpers.
- **Marking.** At opening, the caller adds an owner to the environment and the input, and crosses them. The environment is not marked today. Each result is crossed by the task that made it, before it is published.
- **Traps (SR-16).** Indexes are handed out in order, so every item below a trapping one has been taken. A chunk's entry catches a trap or a give-up, the caller's own chunks included: it drops the report and trap data, restores the call depth and pending flag, and for a trap lowers the job's *stop* index. So only the caller reports it. When all have left, the caller goes on as plain `map` from that index. `f` is pure, so that item traps again, with the report, trace and frames of `map`. Should it not, the result is still `map`'s; a debug build ends with an internal error. Helpers start at the caller's call depth, so the `calls` limit traps at the same item.
- **Giving up.** `map` never reaches the items after a trap, and one may take for ever. So any participant, the caller included, gives up an item above *stop*: it raises with no report, and the usual cleanup pads release what it holds. It looks in three places:
  - before each item;
  - at a loop's strip check. The preempt flag is up while a job is open, and `agl_rt_preempt` asks this first, before its returns for a held body and an unfinished slice. It then returns true and the emitted code raises, so in programs that use `par_map` strip checks become calls that may unwind (`call_eh`);
  - at a call's frame. `fib(90)` meets no loop and stays 90 deep. Whoever lowers *stop* also stores 0 as every participant's frame room, so its next call goes to `agl_rt_push`, whose true result the emitted code raises on already.
- **The race on the frame room.** The true size is kept beside it. The trapping side stores *stop*, then the zero; the owner, when it sets the room (after growth, a constant's initializer or a needless visit), stores it, then reads *stop*. All four are sequentially consistent, so one of the two always sees the other. A zero only means "look", so a participant below *stop* restores its room and goes on; one that finds *stop* lowered where it cannot raise (`agl_rt_seed_back`) stores zero again. Participants join and leave under the lock that the trapping side holds, so it never writes to a head that is gone. The inline test is BK-117's, so a call costs what it does now.
- **Nothing outlives the call.** The caller waits for every participant, then drops the environment itself, so a `Sender` that `f` captured closes when it would under `map` (INV-6, IMP-20).
- **Results** go into the job's buffer with a finished length per chunk. After a trap the caller releases them.
- **Plain `map`** is used under simulation, with one worker, in a `with` body and in a constant's initializer, neither of which may switch.

As PR 3 built it (`par.rs`, `lock.rs`, `emit/par.rs`), and what PRs 4 and 5 must know:

- **The emitted loop calls `agl_rt_par` first**, with a record of the input, `f`, the output buffer and a helper function that runs items `from` to `to` and catches a raise. It gives the index the loop goes on from: 0 where this is `map`, the count when every item ran, or the one that trapped. The helper function is the emitted code's only new one, made once per type of `f`. An `f` that never returns, or whose parameter is not of the items' type, runs as `map`; the checker lets none of the second kind through, as function types do not vary.
- **A worker's part** is a `Turn` in the frame of whoever runs the item, named by the head, with the item's index, a pointer to *stop* and the head's frame room. A trap inside a turn writes no report.
- **When a job opens** (`helpers`, `par.rs`) was tuned on 20,000 short calls: seconds at 1, 10 and 256 workers, best of 3 before and of 5 now. Before, a job opened for any item left after 20 µs and woke every helper.

  | Items, time of a call at one worker | Before | Now |
  | --- | --- | --- |
  | 5, 51 µs | 1.03, 1.43, 8.60 | 1.05, 1.05, 1.05 |
  | 4, 66 µs | 1.32, 1.65, 6.61 | 1.34, 1.34, 1.34 |
  | 10, 83 µs | 1.67, 1.54, 9.68 | 1.66, 1.42, 1.40 |
  | 20, 160 µs | 3.25, 1.85, 10.77 | 3.27, 1.85, 1.87 |
  | 100, 410 µs | 8.23, 2.70, 11.58 | 8.16, 2.64, 2.76 |

  Where a job only just pays (3 items of 22 µs) it takes 1.32 s at 10 workers and 1.34 at 256, from 1.31. Nobody helps with the first item, so 4 or 10 items of 50 ms take 0.1 s at 10 workers, and so do 2, as at one worker. Helpers are made when first called for, so a program with small jobs has few, whatever `AGL_WORKERS` says; it asks no more once the program is at its end.
- **What a helper makes** is crossed by the helper. The caller's own results are not: they stay with the task that made them, as `map`'s do. Input and results of a `par_map` that opens no job are no longer marked at all (BK-36's D-77 did both).
- **A helper has no task record.** Its stack has a head with a worker, call depth, base and seed of the caller, and no more. It never enters `world()`, which a debug build checks. PR 5 gives workers tasks, and `helps()` in `agl_rt_preempt` goes.
- **`TASKS`, `VIEWS` and their peaks** are atomic now, one number each: a peak is the most that all workers together had at one time.
- **`SCHED` guards jobs and turns only.** The board, the lines and the ended caller's `Parked` are still the first worker's: the last helper sets `ENDED`, and `latch`, at the start of each decision, queues the caller. PR 4 can do both under the lock.
- **Sites that cannot raise** (a constant's `seed_back`, the walk that drains a stream) leave the loop counter high, so the next loop or call asks again.
- **Raising strip checks cost only programs that use `par_map`** on the real `Io`; the code of every other program is unchanged but for the order of two checks in loops over lists and streams, which now come before an item is owned or after it has an owner.
- **A sleeping helper's remote list** is put back in its pages by whoever is about to take a page that no worker uses (`Space::wring`, `pool.rs`), under a lock that a helper takes as it falls asleep and as it wakes. Without that, 4M short strings built in `par_map`, dropped, and built again with `map` had a peak of 369 MB at 1 worker, 558 at 4 and 628 at 10; now 358, 379 and 400. The call is in `pooled::more`, before a block is taken: inside `Heap::take` it changed the registers of every release, and `binary-trees` ran 6% slower at one worker. Only `par_map`'s helpers sleep that way: PR 5 has to call `pool::sleeps` wherever a worker parks.
- **An exited worker strands its remote list.** No worker exits yet. If PR 5 lets one end, another has to take over its pages first.
- **`pause` needs the check that `held()` is false** (see "Pull requests"). `agl_rt_par` asks `held()` itself before it opens a job, and that is all that keeps the caller from parking there.
- **Memory and native stack are not given back.** An item above *stop* that uses up either before it is given up ends the program, where `map` would have trapped. A `calls` limit below what the stack holds rules out the second.
- **Several items hold memory at once**, so where no item traps the program can still need more than under `map`: eight items that each build 20,000,000 Ints have a peak of 431 MB at 1 worker, 1.7 to 1.9 GB at 4 and 3.0 GB at 8. It may end a program that `map` would not (ruled 28 Dec 2026, #1037; BK-145), and the docs say so.

*Rejected:* one spawned task per chunk (stacks for work no worker is free to do); passing the report between tasks; letting a helper outlive the call (it would hold a captured `Sender`).

### 8. How many workers

The cores the process may use: `sched_getaffinity` and the cgroup quota on Linux, online cores on macOS. `AGL_WORKERS=n` overrides it, from 1 to 256; anything else is ignored. Simulated `Io` always has one.

As PR 6 built it, second half (`cores.rs`, `par.rs`, `sched/run/idle.rs`; BK-146):

- **What is counted.** On Linux the CPUs in the affinity mask, but no more than the CPU quota pays for, rounded up, 1 at least. The quota is the least of those of the process's control group and of each group above it: `cpu.max`, and in version 1 `cpu.cfs_quota_us` over `cpu.cfs_period_us`. The walk ends at the mount's own group, which is the container's where the path in `/proc/self/cgroup` is the host's. A file that cannot be read or holds something else is no quota. On macOS the cores online. 256 at most.
- **When.** Before the first task is made, and in a `par_map` once its items have run for 20 µs and there are others left. Until then `Crew::most` is 1, so a program with neither goes the way of one worker, asks the host nothing and makes no thread. Each count comes before there is a second worker, so nothing guards it. A quota changed later is not seen.
- **What runs where in the tests.** `build_suite` gives a case one worker unless its `env` says how many, so that the result is the same on every machine; `AGL_WORKERS=` with nothing after it, which the runtime ignores, stands for the default. A case that may start tasks runs on 4 as well, and there under the stress seeds. `sim_suite`, `test_build_suite` and `leaks` run under the simulated `Io`, with one worker always. `workers` sets the cores that the host seems to have. The others (`cli`, `counts`, `hash_suite`, `constant_trap`) run a program as a user does, by default. `gen_suite` builds each program for the real `Io` too, and runs it on one worker, by default, and by default under stress. All three must end well with their counts right, and a program that starts no task and has no deadline must print the same. Few such programs call `par_map` by chance, so each gets three calls of 200 items, work enough for helpers. `sanitize.sh address` does all of that; `sanitize.sh thread` leaves the last out, as its runtime there has one worker, and runs the task cases on 4 with another. `bench/run.py` measures the default.
- **Cases.** `0393` shows a spawned task that runs beside its spawner's calls, and a `par_map` quicker than `map`, both by default; `0394` shows neither with `AGL_WORKERS=1`. `0395` counts to 40,000 with two tasks that read and change a cell in one `with`; with the read before the `with` the count is short on several workers. `0373` and `1177` now time a `par_map` too, for they passed if no other worker ever took an item: on one worker they are red. Each compares the quickest of many alternating calls and asks for a quarter less, so that a busy machine with three cores does not fail it. `0373`, `1177` and `0393` go on for 10 s at most until they see it, but only where the test says that others are to help (`AGL_TEST_HELPED`), so that `agl run` and one worker give their `false` after 300 ms. Under stress the line is not compared.
- **`par_map`'s first item still runs alone**, so 2 items of 50 ms take 100 ms on ten cores. A call loses the time of one item at most. No fix is both small and a help to such a call, and most cost something where calls are cheap:
  - *Waking a worker as the call begins* costs a wake, about 2 µs, or a thread, about 20, for a call that may take 100 ns. That is what the 20 µs of BK-145 are there to avoid.
  - *Having the watcher look for a first item that goes on for long* needs somebody who watches. So each program that calls `par_map` makes a thread, and each call puts itself on a list and takes itself off: two holds of the lock, about 13 ns each, on the shortest calls. The watcher cannot open the job either: it may not mark what the running item owns, so it has to have that item do it at its next call or loop check.
  - *Opening the job from the first item's own loop checks* costs least. But the flag that makes loops ask is one for the program, so it would be up in every short call. Each strip of those would then read the clock, and a loop whose passes call a function asks at every pass (#1003). The job has to move out of the frame that opens it now, and an item that recurses, like `fib`, is not helped.

  - *Remembering how long the last item of each function took*, and opening the job at once when that was a millisecond or more, is small and costs next to nothing. But it helps only a program that calls the same `par_map` again, not the single call above.

  The third is worth a try if a program shows up that has a few long items with loops. Until then the docs say what the first item costs.
- **To compare two runs under the real `Io`**, a debug build takes the seed of its tables from `AGL_RT_SEED`. Else each process walks a set in an order of its own (HM-2).
- **A turn is timed only while a task waits on the host.** The mean turn has one use: to choose who waits on the poller (`Crew::leaves`). There the decision reads the clock anyway. #1003 read it at each decision once there might be several workers, which by default is in every program with a task. Without that `tasks` takes 0.499 s in place of 0.549. `select-fan-in` stays as it was. Where the decision that began a turn read no clock, the turn's length comes from the processor's counter, as its time slice does (BK-122).

Measured at 892a5290, which has the #1003 fix, on the Mac with ten cores: release builds, runs in turn, medians of 7 (11 for the last four, 9 for `net-pong`). Time is wall time, memory the peak.

  | Program | Default | `AGL_WORKERS=1` | Go | Default over Go | Memory: default, one, Go (MiB) |
  | --- | --- | --- | --- | --- | --- |
  | `word-count` | 0.792 s | 0.785 s | 0.395 s | 2.01 | 13, 13, 16 |
  | `strings` | 0.601 s | 0.603 s | 0.375 s | 1.60 | 199, 199, 180 |
  | `sort` | 0.855 s | 0.847 s | 0.413 s | 2.07 | 257, 257, 103 |
  | `jsonl` | 1.509 s | 1.511 s | 1.756 s | 0.86 | 448, 448, 409 |
  | `exprs` | 0.535 s | 0.534 s | 0.499 s | 1.07 | 2, 2, 11 |
  | `inventory` | 0.406 s | 0.407 s | 0.508 s | 0.80 | 3, 3, 12 |
  | `lru` | 0.751 s | 0.750 s | 0.481 s | 1.56 | 3, 3, 5 |
  | `dijkstra` | 0.873 s | 0.863 s | 0.506 s | 1.73 | 351, 351, 97 |
  | `file-io` | 0.529 s | 0.529 s | 0.446 s | 1.19 | 2, 2, 11 |
  | `net-pong`, 50 clients | 120,800/s | 126,100/s | 79,800/s | 0.66 | 61, 59, 18 |
  | `net-pong`, 1,000 clients | 118,300/s | 123,800/s | 78,700/s | 0.66 | as above |
  | `tasks` | 0.493 s | 0.483 s | 0.580 s | 0.85 | 162, 176, 83 |
  | `select-fan-in` | 0.514 s | 0.486 s | 1.005 s | 0.51 | 2, 2, 5 |
  | `pipeline` | 0.224 s | 1.852 s | 0.323 s | 0.69 | 4, 3, 13 |
  | `par-map` | 0.360 s | 2.915 s | 0.256 s | 1.41 | 9, 9, 10 |

- **Two of the three bars hold.** The four parallel programs take at most 1.41 times as long as Go's, and peak memory is 0.78 times Go's in the geometric mean. The third is that no other program is over 2% slower than with one worker. The nine without tasks hold it: they are within 1.2% and run as many instructions either way, to 0.2%. **`net-pong` misses it**, with 4% fewer requests at 50 and at 1,000 clients. Rounds overlap, but at 1,000 clients four runs in a row showed 4 to 7% fewer.
- **Its slowest 1% at 1,000 clients** takes 17.6 ms by default (13.4 to 21.4 over the rounds), 17.2 with one worker (9.3 to 19.4), and 19.3 in Go (16.3 to 22.5). So this Mac shows no difference in it. At 50 clients it is 0.61 ms either way.
- **`tasks` is 2% and `select-fan-in` 6% slower than on one worker.** Both pass values between tasks that do next to nothing, so other workers have nothing to give.
- **CPU time rises with the workers**: 2.17 s against 1.85 for `pipeline`, 3.48 against 2.91 for `par-map`. That is 17% and 19%, more than the 15% that `bench/compare.py` allows. The PR that makes this the default has a base with one worker, so its check compares the two. Run here on 318e1a98 against c87a1d58 with ten workers it fails, on those two rows alone. Later PRs compare like with like. With 4 workers `pipeline` took 1.96 s of CPU time and `par-map` 3.57.
- **Where a loop lies in memory moves `par-map` by 17%.** 34097c16 and c87a1d58 needed 3.4 s on one worker, 318e1a98 and 892a5290 2.9, for the same instructions. With functions added that never run, which move the hot loop, the program of c87a1d58 takes 14 to 15% fewer cycles at each of four other addresses. The slow one has the loop across a 4 KiB boundary. So the 3.57 above is of the slow kind.

These are from 34097c16, with nothing since that bears on them:

- **A program with no task pays nothing**: `hello` takes 3.2 ms either way, one task that is joined 3.4 ms either way. 1,000 tiny tasks under `task.each` take 10.7 ms against 9.8.
- **The mark tests and atomic counts** (W-7), against a runtime built without them, both on one worker. Cycles: `inventory` 4.6%, `dijkstra` 4.2%, `lru` 3.3%, `word-count` and `tasks` 2.5%, `file-io` 1.8%, `strings` 1.4%, the others under 1%, `par-map` aside, where the address of the loop hides it. Instructions: `dijkstra` 8.6%, `inventory` 6.4%, `word-count` 4.5%, `lru` 4.2%, the others under 2%, and none for `par-map`.
- **`par_map` with few items** (quickest of 200 calls, `map` then `par_map`): 2 of 0.4 ms, 805 and 805 µs; 3, 1,236 and 836; 4, 1,615 and 859; 10, 4,027 and 1,010. With 10 items of 40 µs, 403 and 138. With 10 of 0.4 µs, 3 and 4.

Not run at 892a5290: anything on a Linux machine. The Linux half of `cores.rs` was compiled with the systems swapped, and its walk of the files run on the Mac. Nor was the turn time under which short tasks stay with one worker (`SHORT`, 7 µs) measured there, or the 400 stress seeds of each spawning case run, which CI does when started by hand.

On Linux (#1056), `tasks` and `select-fan-in` lost more to the default than on the Mac: 22% and 19% on a Xeon 6973P-C. GitHub's machines have four cores. What it was:

- **`select-fan-in`: the locked instructions of the lock.** 2.3 million messages take it 5 times each. With one worker, but the lock's words changed atomically, it is already as slow as with four: 4% on an EPYC 7763, 17% on a Xeon 8370C, 18% on a 6975P-C. Naps, steals and wakes add nothing that shows. The other workers sleep.
- **`tasks`: that, and sleeps for the lock.** While a task starts or ends, the host opens or empties its stack. That was done under the lock, so that starting 4,000 tasks beside other workers made 3,000 to 5,400 sleeps for it, 12,000 to 20,000 switches between threads, and 57% to 113% more CPU time for that part. Watchers that woke for nothing are some 700 of those.

So the lock may be owned, and the host's calls for stacks run without it (choice 3). Neither is enough alone. Moving only one of the two calls out of the lock gains little. The three together, medians of 15 alternating runs, against `main` with its one worker:

  | Machine | `tasks` wall before, now | CPU before, now | `select-fan-in` wall before, now | CPU before, now |
  | --- | --- | --- | --- | --- |
  | Xeon 6973P-C | +22%, 0% | +38%, +12% | +19%, +8% | +20%, +9% |
  | Xeon 8573C | +27%, -2% | +40%, +10% | +23%, +7% | +24%, +8% |
  | Xeon 8370C | +11%, +1% | +24%, +11% | +17%, +3% | +18%, +5% |
  | EPYC 9V45 | +15%, -7% | +32%, +4% | +26%, +4% | +27%, +5% |
  | EPYC 9V74 | +3%, -8% | +21%, +2% | +5%, +5% | +6%, +5% |
  | EPYC 7763 | +10%, -3% | +31%, +7% | +5%, +8% | +6%, +9% |
  | Neoverse N2 (ARM) | +14%, -5% | +25%, +5% | +14%, +6% | +14%, +6% |

  The first and the last row are of a build that asked for the worker's seat at each hold, on one worker too, which cost that one 3%. The code since then does not, and one worker is as fast as before. `pipeline` and `par-map` are within 1% of what they were, peak memory within 1 MiB. `net-pong` answers as many requests as with four workers before, within what the rounds differ by. Against one worker it still answers fewer at 1,000 clients, 3% in the median of eleven runs and 13% at most. That is of the build before the last change, and no Xeon was among the machines. On an EPYC 7763 `select-fan-in` is 1% to 3% slower than before in three runs of five, as a locked instruction costs little there.

A debug build takes ownership after 20 holds and not 1,000, so that the task cases under stress change owners all the time. They ran on Linux under 60 seeds, and with both sanitizers. On a Mac nobody owns the lock, so what passes there says nothing about it.

## Errors and recovery

No new diagnostic. If a thread cannot be made, the program goes on with the workers it has.

## Spec gaps

Rows for `docs/decisions.md`, numbered when built.

| Question | Reading |
| --- | --- |
| May a task change threads (DOC-SPEC 11 says "several threads" only) | Yes, at any switch; no program can see it |
| `select` "locks the channels in address order" (15) | One lock for all, same result; replaces BK-36's reason |
| Ready order and time slice with several workers | BK-111 and BK-112 per line; BK-122's slice per worker, plus the watcher |
| When a contended `with` switches, who gets the cell, and what `read` does while a body runs | Both park, and the one that waited longest gets it (BK-115). DOC-SPEC 11 names only `with` as a switch point; a `read` has to wait too, and no program can tell. Amends BK-36 and D-73 |
| `par_map` in parallel | As above; amends SR-16 and BK-36. Items after a trap are given up; nested runs as `map` |
| Does a spawn past the heap limit trap when workers end tasks meanwhile (TK-13a, BK-24a) | The limit counts tasks alive at the spawn. With several workers that depends on timing, so a loop of short tasks may pass it or not, and tasks that are all alive always trap. Amends BK-24a |
| The call depth of a constant's initializer in a build | From zero, as `agl run` (TL-5); PR 0 |
| The pool's lock | Heap per worker; amends BK-123 |
| What orders two tasks | MS-7 stands; the scheduler lock is not to be relied on for it |

## Conformance plan

Numbers come from `next-case.sh` at build time. Until PR 6 each case for PR 3 or 5 has an `env` file with `AGL_WORKERS=4`. PR 0's case is red on `main`. PR 1's guards it and is green before; the others pass on one worker, so each is first shown red against the build with its rule left out, as the seeded faults of `sanitize.sh` are.

| Case (`agl-run/`) | Accepts / rejects | Pins | PR |
| --- | --- | --- | --- |
| `build-constant-own-call-depth` | accepts | The program of choice 6 prints its list | 0 |
| `build-deep-recursion-in-task-and-main` | rejects | Overflow still reported from both stacks | 1 |
| `build-par-map-first-trap` | rejects | Lowest index wins when a later item traps sooner, and when the caller's own chunk traps; exact stderr, one report | 3 |
| `build-par-map-gives-up-loop` | rejects | Trap at once with an endless loop above it: run by a helper, run by the caller, in a nested `par_map` | 3 |
| `build-par-map-gives-up-recursion` | rejects | `[30, 0, 90].par_map(work)` over `fib` traps at once | 3 |
| `build-par-map-where-nothing-switches` | accepts | In a `with` body whose cell another task wants, and in an initializer whose constant another task reads, each while the caller would be parked | 3 |
| `run/`: `par-map-simulated` | accepts | Same result and trace as `map`; `sim_suite.rs` passes `AGL_WORKERS=4` | 3 |
| `build-par-map-past-a-deadline` | accepts | `within` 5 ms around slow items: the sum is logged, then "timed out" | 3 |
| `build-par-map-gives-up-in-constant` | accepts | Item 1 traps while item 2 makes `big`; the trap is isolated, then `big` prints | 3 |
| `build-par-map-main-waits` | accepts | `main` alone waits for a long last item; no deadlock report | 3 |
| `build-par-map-beside-sleeper` | accepts | The last helper interrupts the poller, on which another task's minute of sleep would keep the caller | 3 |
| `build-par-map-trap-closes-sender` | rejects | After a caught trap, a `Sender` that `f` captured is closed | 3 |
| `build-par-map-calls-limit` | rejects | Same trap as `map` near the limit | 3 |
| `build-par-map-counted-nested` | accepts | Captured, shared and nested values; no leak | 3 |
| `build-par-map-several-callers` | accepts | Six tasks in `par_map` at once, some items trapping: an older job ends while a newer one is open | 3 |
| `build-par-map-gives-up-in-steps` | accepts | Items given up in each step of a sequence, each method of a list and each walk that has a strip check; no leak | 3 |
| `build-par-map-never-returns` | accepts | A function that never returns; over no items too | 3 |
| `build-par-map-raises-again` | rejects | Items that call `trap.raise()`: the first one's report, once, with the trap's own trace | 3 |
| `build-locked-read-beside-with` | accepts | The read's owner; red under the address sanitizer at 4 workers | 5 |
| `build-locked-contended` | accepts | A count kept by 8 tasks is exact | 5 |
| `build-locked-waiter-cancelled` | rejects | Three tasks want one cell and one is cancelled; the last still gets it | 5 |
| `build-locked-trap-with-waiter` | rejects | A body traps while a task waits; the waiter gets the cell | 5 |
| `build-locked-shared-evenly` | accepts | A task looping on `with` does not starve a waiter | 5 |
| `build-spawn-then-recursion` | accepts | A spawned task, and a woken receiver, run while the body is in `fib(45)` | 5 |
| `build-spawn-while-all-busy` | accepts | Every worker is busy at the spawn; one then goes idle while the spawner is in `fib(45)`, and the task runs | 5 |
| `build-task-limit-tasks-alive` | rejects | 1,000 waiting tasks under 4 MiB trap at any worker count | 5 |
| `build-deadlock-many-workers` | rejects | BK-37's report, 100 times | 5 |
| `build-print-lines-whole` | accepts | No torn line from 8 tasks | 5 |
| `build-cancel-then-recursion` | accepts | A parked task that is cancelled goes on while the canceller is in calls | 5 |
| `build-log-lines-whole` | accepts | No torn log line from 8 tasks, each line written in two parts | 5 |
| `build-many-workers-by-default` | accepts | With no count given, a spawned task runs beside its spawner's calls and `par_map` beats `map`; neither on a machine with one core | 6 |
| `build-one-worker-when-told` | accepts | The same program under `AGL_WORKERS=1` does neither | 6 |
| `build-locked-read-and-change` | accepts | Two tasks that read and change a cell in one `with` lose no change (BK-149) | 6 |

**Cases that rest on one worker** get an `env` file with `AGL_WORKERS=1`, which `build_suite.rs` reads already. Since PR 6 the plain run has one worker anyway, and the file keeps the case out of the runs on 4:

| Cases | Why |
| --- | --- |
| `0055`, `0258` | They pin the one-worker order |
| `0071` | Its lines come from three tasks in turn |
| `1067`, `0186`, `1084`, `1099` | Short tasks could end, and give back their charge, before the loop reaches the limit |
| `1081` | As those, and its bodies must not run before the group is cancelled |
| `1095` | As `1099`; found in PR 5 |
| `1076` | The body that sleeps has to start before the other traps: with several workers the trap may come first, and `each` then starts no more (BK-42). Under the thread sanitizer on a loaded machine that was so in 30 of 50 runs |
| `0005`, `0057`, `0072` to `0075`, `0077`, `0124`, `0178`, `0193`, `0376`, `1069`, `1093`, `1098` | Found in PR 5, nearly all under stress: they pin the order in which one worker prints the lines of several tasks |
| `0096`, `0127`, `0275`, `0356`, `0358`, `1068` | Found when the thread sanitizer failed on GitHub (`0127`: the reader may have sent its first line by when the group ends), and by 17,000 runs of all such cases with 20 to 24 programs at once: each pins which of two tasks comes first |
| `0197`, `0325` | `0197` failed on GitHub: two connections' handlers trap, and either may log first. `0325` has the same shape, found by reading every server case; no Mac run showed it |

`1079` keeps several workers: its bodies sleep a minute in place of 1 ms, so all are alive at the limit and the cancel ends them. `0184` and `0185` fit their limits however tasks run. `0005`, `0056`, `0059`, `0303` and the BK-122 cases (`0279`, `0281`, `0284`, `0286`) run 200 times at 4 workers in PR 5; one that varies gets the file only if it pins an order, else it is rewritten.

**Finding races.** The `thread` job stays on one worker: it checks the hand-offs of MS-7, which a real lock would hide. Added:

- `thread` and `address` runs at 4 workers with real ordering visible;
- `AGL_RT_STRESS=<seed>` in debug builds: tasks may be taken at once, victims drawn, extra yields at unlocks. Every spawning case (129 today) runs 3 seeds per PR, and as many as asked in a run started by hand;
- the pool, which both sanitizers leave out, gets a threaded unit test built with it under the thread sanitizer;
- the suite at 1 and at 4 workers from PR 5 on.

## Pull requests

Each passes `verify.sh`, both sanitizers and the fourteen programs, none over 3% slower at one worker unless its row says so.

| PR | Files | Red first | Done when | Risk |
| --- | --- | --- | --- | --- |
| 0. `fix(cli)`: a constant's initializer counts its own calls | `table.rs` (`agl_rt_seed_const`, `agl_rt_seed_back`), `lib.rs` | `build-constant-own-call-depth` | The case passes | Small; the trap exit must restore the frames too |
| 1. `refactor(rt)`: task state on its stack | `lib.rs`, `sched.rs`, `unwind.rs`, `fiber.rs`, `table.rs`; `emit.rs`, `emit/task.rs` | Unit tests: head of a stack, slab reuse | `fib` even, `tasks` no slower | Address space with 5,000 tasks (`0184`); overflow handler |
| 2. `refactor(rt)`: heaps and counters per worker | `pool.rs`, `count.rs` (quarantine too), `sched.rs` (ledger), `konst.rs`, `lib.rs`; `sanitize.sh`, which matches the text of a constant's flag | Threaded tests: pool, quarantine, two readers of one constant | `binary-trees` within 3%; stats equal | Remote list; largest unseen cost is the owner test at each free |
| 3. `perf(cli)`: `par_map` on several cores, behind `AGL_WORKERS` | `emit/list.rs`, `emit/task.rs`, new `rt/par.rs`, `lib.rs` (frame room), `sched.rs` (the lock's word, the caller's wait, flag, `agl_rt_preempt`), `poll.rs` (interrupt word), `sim_suite.rs` | The `par-map` cases; unit test of the frame-room race | `par-map` ≤ 0.53 s at 10 workers | Marking; helpers' call depth; loops that assumed a strip check never unwinds, and what the pads cost the fourteen programs |
| 4. `refactor(rt)`: all shared state under the lock, still one task worker | `sched.rs`, `chan.rs`, `wake.rs`, `poll.rs`, `net.rs`, `stdin.rs` | Unit tests: event between call and park; a watch freed during a wait; close during a read; cell word; an ended task whose value holds a `Sender` | `tasks`, `select-fan-in`, `net-pong` within 20%: two or three lock uses at 6.6 ns in a 125 ns ring pass | The largest diff; a release under the lock, which a debug build checks for |
| 5. `feat(cli)`: tasks on several workers, behind `AGL_WORKERS` | `sched.rs`, `chan.rs`, `emit/chan.rs`, `sanitize.sh`, `rust.yml`, cases' `env` | The PR 5 cases | At 10 workers `pipeline` ≤ 0.65 s, `tasks` ≤ 1.13 s, `select-fan-in` ≤ 2.0 s, `net-pong` ≤ 2x Go at 1, 50 and 1,000 clients | Rare races; the watcher's 100 µs |
| 6. `perf(cli)`: one worker per core by default | `sched.rs`, `decisions.md`, docs site | Suite with no override | The same bars by default; 14 programs at 1 and 10 workers recorded, with mark tests and atomic counts (W-7); at least 400 stress seeds of every spawning case clean, in CI runs started by hand | Programs that leaned on task order |

PR 3 comes first so that marking, heaps and stacks meet real threads early. In PRs 3 and 4 the extra threads run `par_map` helpers only, whose strip checks look for a give-up and never read the board or yield. From PR 5 a helper yields like any task.

PR 4 also adds a debug check in `pause` that `held()` is false. `hold` stops `agl_rt_preempt` alone, not `pause` or `yield_now`; what keeps an initializer from switching is that it has no `Io`. For the same reason it cannot park on a `Locked` cell, since every operation on one takes an `io`. So no deadlock can form between a cell and a constant.

## Open risks

- One lock may be too slow for servers with many cores. `net-pong` in PR 5 decides; a lock per channel is the way out.
- `rescan` after a cancellation looks at every live task under the lock.
- Storage marked by one `par_map` keeps atomic counts for good (GT-7). In PR 6's table nothing shows it: `par-map` is the one program with a `par_map`, and it counts next to nothing.
- `SHORT` (choice 4) was set on a Mac. On Linux a wake costs something else. It has no part in `tasks` or `select-fan-in`, which wait on nothing of the host's, so #1056 did not measure it either. `net-pong` would show it.
- The ratios to Go here (5.7 and 11.7) are above those first reported (4.3 and 6.8). Run `bench/compare.py` before PR 3.

## Review

- spec-reviewer (design, dba2a721): fix-then-ship; 5 MAJOR and 3 MINOR, settled in 2b91b2cd
- concurrency reviewer (design, dba2a721): fix-then-ship; 1 BLOCKER and 5 MAJOR, settled in 2b91b2cd
- spec-reviewer (design, 2b91b2cd): fix-then-ship; 3 MAJOR, settled in the commit after it
- concurrency reviewer (design, 2b91b2cd): fix-then-ship; 1 BLOCKER and 3 MAJOR, settled in the commit after it
- spec-reviewer (review, 11032af1): fix-then-ship
- rust-reviewer (review, 11032af1): fix-then-ship
- rust-reviewer (PR 2, 17d664ef): fix-then-ship; 1 MAJOR and 4 MINOR, all settled in PR 2:
  - MAJOR, `Space::page` ended the cutting of pages without the lock after the host refused one, so another worker could cut a page past the last. It takes the lock now. A unit test sees it in 118 to 267 of 3,000 rounds without the lock, and in none with it.
  - The missing lock in `Space::put` was seldom reported. `workers_pass_pages_on` reports it in 10 of 10 runs of the thread sanitizer, and the older test in 2.
  - A page's owner shares no cache line with what the owner writes: `owner` at offset 128, blocks from 256. A page holds at most 0.2% fewer blocks, and peak memory of `binary-trees` and `dijkstra` is the same. The gain is small: a remote free into the page its owner works in takes 2.99 ns, from 3.06, and one scattered over 64 pages 4.39 ns, from 4.41.
  - `konst.rs` calls `pool::waits` before it sleeps. No test covers it: with one worker nothing sleeps there, and the unit tests' `waits` does nothing.
  - `konst.rs` credited `sched::hold` with what the missing `Io` ensures. The comment is right now, and PR 5 has the check in `pause`.
- spec-reviewer (review, cbdb567b): fix-then-ship — 1 MAJOR and 3 MINOR fixed; ruling asked (#1037)
- rust-reviewer (review, cbdb567b): fix-then-ship — 3 MAJOR fixed, MINORs fixed: a sleeping helper's freed blocks, the exit that waited for every helper to be made, and the race test that stored *stop* by hand
- rust-reviewer (review, 7c6f7ed5, round 2): fix-then-ship — 1 MAJOR fixed: after some 500 quick items the caller took all the rest as one chunk, slow ones too, and no job opened. A step is now a sixteenth of the items left, or 250 ns of work where that is more, and never over half of them. 1,000 quick items and then 100 of 4 ms take 0.08 s at 10 workers, from 0.41
- Found after the merge with `main`: `some_at` (`update` on `Lru` and `Slots`) called `agl_rt_box_unique` without the drop function it takes here, which nothing said. It is read only when another worker drops the last other owner during the copy. A debug build now compares each runtime call it emits with the `declare` (`miscalled`)
- `nbody` ran 22.5% slower in one run on GitHub: the longer argument list of `agl_rt_list_unique` cost each write more. The copy is out of the function now, and `nbody` takes 0.194 s on an M-series Mac, from 0.239, and 0.242 on `main`
- spec-reviewer (review, 10b82136): ship
- spec-reviewer (9d5c3aa3 against main, run on both): ship. 1,200 fuzz programs, 1,500 simulated runs and 37 socket and stdin cases show no difference
- rust-reviewer (review, 10b82136): fix-then-ship — 1 MAJOR and 3 MINOR, fixed in bf7a7a48:
  - MAJOR, the debug checks against a release under the lock and against taking it twice could go with every unit test passing. Two tests pin the checks in `count::give_up` and `lock` now. Those that still have none are named under choice 3
  - `chan::Cell`'s functions borrowed the whole record. They go through the pointer now; `tasks` and `select-fan-in` are even over 11 alternating runs
  - The batch test gives up a watch before each batch is recorded, and the `Socket` test sees `enter` clear the ready bit
  - `a_watch_freed_during_a_wait_outlives_its_events` could read what another test's thread freed. The note of the last freed block is now one per thread
- spec-reviewer (review, 99394eb2): fix-then-ship — 2 MAJOR and 1 MINOR, fixed in the commit after it:
  - MAJOR, `Task.cancel` woke no worker: `Lane::rescan` counts as work in the canceller's lane (`agl-run/0388`)
  - MAJOR, a lane was left unwatched when a newly made worker went straight to a `par_map`, or could not be made: `leave_lanes` sets `Crew::more` whenever nobody watches (two tests in `workers.rs`, with a host that is slow to make a thread and one that refuses the third)
  - MINOR, nothing pinned that a log line is whole: `agl-run/0389`, torn in 34 of 40 runs without the lock
- rust-reviewer (review, 99394eb2): fix-then-ship — 1 BLOCKER, 3 MAJOR and 3 MINOR, fixed in the commit after it:
  - BLOCKER, no Linux build: `mod os` in `poll.rs` names `core::ptr::null` in full
  - MAJOR, `clock_gettime` declared twice: `gate.rs` uses `cap::monotonic`. The runtime and its unit tests, compiled on a Mac with the systems' `cfg`s swapped, give no error or lint
  - MAJOR, seeds 2n and 2n+1 were one: `SplitMix64::start_of`. The cases ran under 96 seeds, all clean
  - MAJOR, `par_map` cases never ran under stress: `starts_tasks` looks for `.par_map(`
  - MINOR, a wait could end the program for want of a stack: `keep_a_stack` makes the first idle stack before the first task (a test in `workers.rs`, with a host that maps 64 stacks)
  - MINOR, a `Worker` was not aligned: `worker::room` asks `posix_memalign`
  - MINOR, `errno` was read after the lock's calls when `pipe` failed: it is read before. `LockedHost::with` keeps it across the unlock for `register` and `rearm`
- spec-reviewer (review, 72178b9d): fix-then-ship, 2 MAJOR
- rust-reviewer (review, 72178b9d): fix-then-ship, 2 MAJOR and 2 MINOR handled here
- spec-reviewer (review, 0eaae571): fix-then-ship; 1 MAJOR, 3 MINOR fixed
- rust-reviewer (review, 0eaae571): fix-then-ship; 1 MAJOR, 3 MINOR fixed
