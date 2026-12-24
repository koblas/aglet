# 980: Built programs run the oldest ready task first

**Implements:** DOC-SPEC 11 (Scheduling, the Real row of its table). **Amends:** design 926, `agl-rt` only.
**Decisions:** BK-110 (the ruling), new BK-111 to BK-114; TK-2, TK-3, TK-5, SIM-1, AR-22, AR-68, AR-82.
**Pitfalls:** IMP-16. **Status:** built

## Scope
#980 and #983: a built server's p50 and p99 within 25% of its Go twin's at 50 and 1,000 clients, with no
loss of throughput. `agl run` and every simulated world, compiled tests included, stay as they are. Out:
several workers, DOC-SPEC 11's yield of a loop that cannot block (BK-114, #984), `accept` batching (#931), the switch points of files and `http`.

## Why
A decision draws among the ready tasks, so an unlucky one waits many rounds. And a request to a server
that reads through `g.chunks` waits for four turns, not #983's two: the socket wakes the reader; `send`
gives up its turn before it queues; the channel wakes the session; `flush` gives up its turn before it
writes. Medians of seven rounds of a prototype (PING, macOS arm64, load average 5):

| Clients | | Today | Oldest first | and sockets keep the turn | and channels too | Go, one / two goroutines |
| --- | --- | --- | --- | --- | --- | --- |
| 50 | requests/s | 96,061 | 104,493 | 98,425 | 98,619 | 78,309 / 77,640 |
| 50 | p99 ms | 0.98 | 0.64 | 0.69 | 0.72 | 0.62 / 0.65 |
| 1,000 | requests/s | 82,919 | 100,402 | 96,432 | 101,317 | 78,003 / 77,399 |
| 1,000 | p50 ms | 10.65 | 9.75 | 9.62 | 5.82 | 6.78 / 6.82 |
| 1,000 | p99 ms | 30.73 | 13.45 | 13.52 | 9.81 | 12.84 / 11.90 |

As built, with the channel queue below (medians of seven rounds, load average 7):

| Clients | | Before | Built | Go, one / two goroutines |
| --- | --- | --- | --- | --- |
| 50 | requests/s | 109,649 | 103,950 | 78,493 / 77,519 |
| 50 | p50, p99 ms | 0.33, 0.93 | 0.35, 0.62 | 0.38, 0.64 / 0.38, 0.64 |
| 1,000 | requests/s | 88,652 | 105,932 | 78,740 / 76,220 |
| 1,000 | p50, p99 ms | 9.66, 29.47 | 5.39, 17.74 | 6.70, 17.92 / 6.83, 17.82 |

Throughput at 50 clients is 5% lower, inside the spread of the rounds (77,101 to 113,507 before, 87,108 to
107,527 built).

Running a task that a channel woke next, as Go does and DOC-SPEC 15's Channel handoff row says, gained
nothing beside this, so it is not built.

## Design
**The ready set (`wake.rs`).** `Board::new` takes an `Order`:
- `Drawn`, for a simulated program: today's id-ordered array, one draw, the trace. Unchanged.
- `Oldest`, under the real `Io`: a queue linked through a `next_ready` field of `Node`, with a tail and
  a length. The first is picked, with no draw. `Next::Run`, `ready_at` and `take` serve both;
  `Board::forgot` looks in both. `sched.rs` picks the order by `crate::simulated()` once, in `world()`.

**What counts as oldest.** Order in the queue now shows, so each step that feeds it keeps arrival order:
- The candidates' `Queue` becomes first in, first out, and `Waiters` keeps a tail, so of several tasks
  waiting on one channel the longest waiting goes first. Tasks due at one instant go by id
  (`Node`'s heap key becomes `(due, id)`).
- A task that gives up its turn joins the queue *after* `settle`, behind the tasks it has just woken.
  Before it, a `checkpoint` with nothing else ready would pick the same task again. The board holds it
  aside from `pause` to the end of `settle`, and the audit runs after it has joined.
- A new task joins at the back. A cancellation judges every live task, so those it wakes go by id.
- `after` timers fire before sleeps are judged, so a receiver of one goes ahead of a sleeper due earlier.

**Keeping the turn (`sched.rs`).** `soft_yield()` replaces `yield_now()` in `agl_rt_send`, `agl_rt_recv`, `agl_rt_select`,
`net.rs` `host_fill` and `host_drain`. It goes on with no decision, unless one of these holds, when it is
`yield_now()`:
- the program is simulated;
- the task has kept its turn 32 times since it was last picked (`switch_to` resets the count, also when
  a task follows itself);
- 1 ms has passed since the last decision, and the program has at some time waited on the host or the
  clock, or made an `after` timer. The board latches that, since a task such a wait woke is ready, no
  longer waiting, and must still not sit behind 32 long calls of each task ahead of it. A decision is where the poller is looked at and timers fire. The clock is read
  only once that is so. AR-82's bound on the poller becomes about 2 ms plus the work up to the
  next call.

Each call still checks its scope after it, so cancellation and deadlines act as before (TK-5). A call
that cannot complete parks, which is a decision. `checkpoint`, `print`, `sleep`, `join`, `accept`, `finish`
and files always give up the turn.

**A channel side is a queue (`chan.rs`, `Oldest` only).** With no draw, "every waiter wakes and the first to
run takes it" repeats one pattern for ever: of two producers on a channel of capacity 1, one sent a
million messages and the other one. So places and messages go to waiters in the order they began to wait:
- *Available* is the messages queued, for `recv`, and the free places, for `send`. A parked waiter can go
  on when fewer than *available* waiters are ahead of it in its list. A `send` on a closed channel, and a
  `recv` with nothing queued and no sender left, can always go on.
- A woken waiter counts in the lists of what it was woken for until `Board::take`, so that stays
  reserved. It is no longer linked there, so no walk passes it again; it leaves its other lists at once.
- A new call that finds any waiter on its side parks behind it, even when something is available, unless
  it can always go on. A call back from its park takes what was reserved for it without asking again.
- When a waiter leaves a list, as it runs, its list is woken: it may have been cancelled, or be a `select`
  that takes another arm. The next decision judges the rest after it took what it took.
- `Waiters::wake` queues only the first *available* waiters, or all when all can go on, which includes the
  receivers of a channel with no sender left once its last message is taken.
- A `select` new to its arms counts an arm as ready only when nobody waits on that side, or it can always
  go on. Woken, it draws among the arms the judging found it could have, kept in their `Link`s.

**No starvation.** Every ready task runs before any runs twice, a turn ends after 32 kept calls, and a
waiter is passed by nobody. The bound of 32 is a count, so a program with no host wait and no timer prints
the same each run. A `sleep` that has to wait parks at once, with no turn offered first.

## What a program can see
Task order, as DOC-SPEC 11 allows. A group cancels what still runs when its body returns (Groups rule 4),
so a program whose result depends on order may print less than under `agl run`, or end before a task
would have trapped. The docs page on tasks says so.

## Errors and recovery
No diagnostic is added or changed. A wrong list is still `internal`, found by the audit of debug builds.

## Spec gaps
| Row | Choice |
| --- | --- |
| BK-111 | The order above: oldest ready first, no draw, under the real `Io` in builds. Amends BK-32, BK-35, AR-11, AR-22. A `select` among several ready arms still draws (TK-16), so its picks shift, as the stream has fewer draws |
| BK-112 | Which switch points may keep the turn, and when they may not. Amends TK-3, NS-8 for builds, BK-36 and AR-82 |
| BK-113 | Harness: `compiled-stdout` and `compiled-stderr` are also allowed with a `compiled-why` file, one line saying why the modes differ. Without `tls` or it, they still fail the suite; so does a `compiled-why` with no `compiled-*` beside it, or an empty one. `compiled-status` stays forbidden. Amends AR-68 |
| BK-114 | A loop that cannot block still never yields in a build: #728, which said why, is replaced, so this is put off, not ruled |

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0258-build-oldest-ready-first` | accepts, `compiled-stdout` | three tasks take turns; a task yields behind one it woke; the longest waiting receiver goes first |
| `agl-run/0259-build-busy-channels-let-others-run` | accepts | a task that sends to and receives from itself, and a pair handing one item back and forth, do not starve a third (BK-112) |
| `agl-run/0266-build-deadline-over-busy-channels` | accepts | `within` ends a chain of calls that always complete |
| `agl-run/0267-build-stdin-beside-busy-channels` | accepts | a host wait is seen beside such a chain (AR-82) |
| `agl-run/0268-build-channel-as-lock` | accepts | a waiting receiver gets a token its holder keeps sending and taking back |
| `agl-run/0269-build-timers-beside-busy-channels` | accepts | a sleep and an `after` timer end on time beside two tasks that work between kept calls |
| `agl-run/0274-build-select-cancelled-while-waiting` | accepts | whatever order the tasks run in, a waiting `select` that its group's end cancels |
| `agl-run/0275-build-channel-shared-evenly` | accepts | two and three producers, two receivers, and a `select` beside a `recv` loop, at capacities 1, 2 and 40, with no `checkpoint`: each gets at least a quarter of an even share |
| `agl-run/0273-real-net-busy-sockets` | accepts | a chain of socket writes and reads that complete lets a ready task run and ends at a deadline |
| `run/0002`, `0015`, `0025` and every other trace | unchanged | simulation |
| `agl-run/0055`, `0071`, `0128` | `compiled-*` with `compiled-why` | order is what they show |
| `agl-run/0079` | rewritten: after each assignment the writer waits for the listener's close before its next line | a late release deadlocks |
| `agl-run/1064` | rewritten: `bad` sleeps briefly before it traps | the sibling is parked in `sleep` when it is cancelled |
| `agl-run/1068` | rewritten: the inner group ends only once the watcher has read the cell | a `read` after the trap still sees `item0` |

A harness test in `build_suite.rs` gives BK-113's three failing shapes. `0178` stays as it is if it passes.
Unit tests in `wake.rs` and `sched.rs`: `Oldest` order and removal; candidates and waiters in arrival
order; a yielding task behind those it woke; no draw; the count of 32 resets.

**Benchmark.** `net-pong` gains a load of 1,000 clients, p50 and p99, and a Go server with two goroutines.

## Seen, not filed
- #983 says a request takes two turns; it takes four (above).

## Review
- spec-reviewer (design, aef96063): fix-then-ship, 5 MAJOR and 3 MINOR, all taken into the note
- spec-reviewer (review, 326cf6c6): fix-then-ship, 3 MAJOR (a waiter passed for ever, a woken sleeper held up, cases that miss both) and 2 MINOR; the channel queue and the latch above answer them
- rust-reviewer (review, 326cf6c6): fix-then-ship, 3 MINOR (a case that could flake, a tiny sleep with no switch point, a safety comment), all fixed
- spec-reviewer (round 2, 6b920e09): ship
- rust-reviewer (round 2, 6b920e09): fix-then-ship, 1 MAJOR: each message walked past every woken waiter, so 8,000 receivers and 8,000 messages took 1.27 s; fixed, now 0.26 s and linear
