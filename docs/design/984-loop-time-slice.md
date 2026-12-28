# 984: A pure loop gives up its turn after a time slice

**Implements:** DOC-SPEC 11 "Scheduling" (once per strip, a whole time slice); DOC-SPEC 15 row Loop and "A task that only computes yields". **Pitfalls:** IMP-16. **Status:** built

## Scope

Under the real `Io`, a built program's loop that cannot block yields once its task has held the
worker for 1 ms while another task is alive. Statement loops already test `agl_rt_preempt_flag`
once per strip (GT-3), but nothing sets it (BK-114), each loop entry starts its count again, and
the loops emitted for `fold`, `map`, `filter` and `par_map` have no test. One worker stays (BK-35).

Not interrupted: recursion with no loop (the spec asks for a check in loops only), and one call into
the runtime, except by a loop its callback runs. Such a call is a sort, a join of strings, a `copy_to`
from memory into a package sink, or a read of a `Boxed` reader, whose refills the runtime makes itself.

## Design

**When the flag is set (`agl-rt/sched.rs`).** The flag says "another task is alive": `spawn` sets
it (in `new_task`, which `task.each` uses too), and the end of a task clears it when only one is left. Under simulation it is never set. So a
program with one task pays what it pays today.

**What the check does.** `agl_rt_preempt` returns at once while a yield is held off (below), at a
check that need not look (next), or while the clock is less than `Turn::GAP` (1 ms) past
`turn.since`, where the slice began. Otherwise it
calls `yield_now`, a full decision: it looks at the poller, wakes sleepers, fires timers, and puts
the running task behind those it woke (BK-111). With nobody ready the task goes on and its turn
starts again. The flag stays set, so the next strip asks again.
The first turn starts when the world is made, not at 0.

**When the clock is read (#1003).** A read takes about 20 ns. `net-pong` asks at every byte it goes
over, and spent half its time on them. So an ask first reads the processor's counter (`arch::ticks`),
which costs much less, and reads the clock only if `Turn::SHARE` (1/16 ms) or more has gone by since the
worker last did, in the decision or at an ask. If the decision did not, the first ask does. The bound is one of time and not of asks: a
loop asks once in 256 passes if it calls a function, so a count of asks says nothing about how long they
take. A counter that went back or jumped, as it may when a thread changes processors, counts as time
gone by. An AArch64 processor says how fast it counts. An x86-64 one does not, so 1 GHz is assumed: one
that counts faster has the clock read more often, never less.

What a loop can take past 1 ms is thus 1/16 ms and the strip in which that ends. The longest waits of
another task, in ms, medians of 5 runs, with `72178b9d` as the base and `9863e002` letting up to 15 asks by:

| Program | Base | 9863e002 | Now |
| --- | --- | --- | --- |
| 1,000 sorts of 2 items, then 40 of 100,001 | 7 | 49 | 7 |
| 20,000 calls of a function that sorts, 8,000 of them on 2 items, then on 2,001 | 25 | 113 | 24 |
| 5,000 such calls, all on 2,001 items | 24 | 48 | 25 |
| The second one, beside a task that sleeps for 1 ms at a time | 24 | 89 | 24 |

A decision reads the clock only when something first compares an instant with it (`Moment`): a timer or
a parked task's instant in a heap, a sleep or a deadline of a task it judges, a host wait. So it is with
several workers too: the length of a turn (design 997) counts only while a task waits on the host, and
then the clock is read anyway.
When it read none, it notes the counter, and the first ask, or call that may keep its turn, works out
from the clock and the counter of two readings when that was (`Reading::at`). So the slice begins at the
decision either way. Where the counter went back, the slice begins at the last reading, the earliest
it can have been. One that jumped ahead between the two readings, on a machine whose processors do not count
together, can place the start too late, which gives one turn up to a slice more. Simulated, the time does not move in a decision, so nothing changes.

This is not GT-4's monitor thread. The thread would save one clock read per strip while other tasks
live, but would wake 1,000 times a second in every server, idle or not, and add a second thread to
the runtime's rules. A strip of 4,096 passes takes microseconds; a clock read takes about 20 ns.

**What must not be interrupted.** "Code that cannot block touches no shared state" has two
exceptions here, both safe today only because nothing switches in them:

- `Locked.with` takes the value out of its cell and takes no lock (D-73). A second task let in
  would copy an empty slot.
- A constant's first use runs its initializer with the program's hash seed swapped out
  (`agl_rt_seed_const`), and marks it made at the end.

Both already bracket the code with runtime calls that also run on a trap: `agl_rt_with_take` /
`agl_rt_with_put` and `agl_rt_seed_const` / `agl_rt_seed_back`. Each opening that succeeds adds one to a count
`held`, each close takes one off; a `with` that gives `Err(Cancelled)` opens nothing. No switch happens while it is above zero, so one count serves
every task. The first check after the close that reads the clock yields.

Nothing else is exposed. Callbacks the runtime makes (`cmp`, `hash`, JSON hooks) work on data of
the running task. A switch saves the shadow stack, the report and the pending flag (`Regs`). The one
static exception object is in use only from a raise to its catch, and the pads between run no
loop of the program: deferred calls do not run on a trap (BK-29).

**Where the check goes (`agl-llvm/emit/task.rs`).** A loop counts its own passes in a local, from 0 at
its entry, as before, and loads the flag once per strip. How long a strip is hangs on what a pass, the
loop's head included, may cost:

| A pass | Strip |
| --- | --- |
| Calls a std member whose cost grows with the size of a value: a sort, a `map`, `String.len` | 1 |
| Calls a program's function or a function value, makes a closure, steps a `Seq`, or hashes or compares keys | 256 |
| Anything else | 4,096 |

`member_cost` lists the std members of the last two rows. One it does not list counts as costly, so a
new member errs towards a check too many. What a called function costs is not looked
into: when it is slow and has no loop that checks, a helper that sorts say, 256 slow passes go by between
two checks. `==`, `+` and a format string on large
values are not std calls and count as plain. So does a change to a shared collection, which copies it
first (`var ys = xs`, then `ys.push(i)`): 2,000 passes over a list of 200,000 took 118 ms with no yield.
Asking at each `push` would slow every loop that builds a list. The local stays in a register, so a pass costs what it
did. A count per pass in memory made a sum over a list 16% slower.

A switch point in the body does not remove the check: a pass may go past it, on a branch not taken.
This goes past DOC-SPEC 15's row Loop, which asks for the check only where the body has none. Only
`while let` over a switch point itself, such as `inbox.recv(io)?`, has no check: each pass begins there.

Short loops never fill a strip, so there is also one counter for the program, an internal global of the
module, read and written with monotonic atomics as #988's frames are. A loop touches it once, at entry,
and it is never set back there, so nested and called loops add up. A range proved to make at most 4,096
passes of plain arithmetic adds its bound and counts nothing per pass; any other loop with a check adds
64. At 4,096 the counter goes to 0 and the flag is loaded. A short range whose passes do more than plain
arithmetic is never reduced to its bound.

The loops emitted for `map`, `par_map`, `filter`, `find`, `any`, `all`, `fold` and the keys of
`sort_by`, those that drive a `Seq`, and those in a `Seq` adapter that may step its source more than
once for an item, follow the same rule; those of helpers that release, compare or print do not. The
loop in such an adapter begins once per item, so it adds nothing at entry. It adds 256 to the program's
count for each 16 items it leaves out, which makes the program ask once in 256 of them. Counting at each
entry made a pipeline of `filter`, `map` and `fold` 16% slower.

The loop that asks a package `Source` for one more `fill` (design 759) has the check of a loop that
calls. A switch there, or in a loop of the `fill`, finds the read half done, its progress kept on the
reader. That is safe because a reader is a resource with one owner: `spawn` takes it, the function of
`task.each` may not capture it and `Locked` may not hold it, so no other task can read from it.

## Errors and recovery

None: no diagnostic, trap or trace changes.

## Spec gaps

- **How long a slice is, and who measures it.** 1 ms (GT-4), read from the clock at a strip check,
  though not at each, while another task lives. No monitor thread.
- **A long body of `Locked.with`.** It holds off every task, not only those that want the cell, as
  today. DOC-SPEC 11 makes a contended `with` a switch point; that needs a lock with a wait queue and
  matters once a worker can be shared. Recorded, not built.
- **A hand-off chain.** GT-4 has it inherit the slice. Here a turn starts at each decision, and
  BK-111's oldest-first order is what keeps a chain from starving others.
- **Loops in code that holds an `Io`.** One yields at any pass, between a
  `cell.read` and a `cell.with`, say. A program can see that; DOC-SPEC 11's Real row allows it.
- **Order.** Output order may now hang on the clock in a program whose pure loops pass 1 ms while
  another task is ready. BK-110 leaves order undefined.

Rows: a new one replaces BK-114 and amends GT-3 (strips of 256, a count of entries), GT-4 (no monitor thread, no inherited
slice), BK-35 (a loop yields) and BK-112 (order may hang on the clock with no host wait).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-run/0279-build-pure-loop-lets-a-sleeper-wake` | accepts | A task loops until a `Locked` flag is set or a count of passes that takes many slices is done; a task that sleeps 1 ms sets it. `compiled-stdout` says it saw the flag, `stdout` (`agl run`) that it did not |
| `agl-run/0281-build-short-loops-let-others-run` | accepts | The same with nested loops and with loops in called functions, none of which fills a strip (the program's count), and with one `fold` over a long list (its own strip) |
| `agl-run/0286-build-costly-passes-let-others-run` | accepts | The same with a short range that sorts a list in each pass, with a loop that never reaches the `print` in its body, and with one `read_all` that asks a package source 600,000 times |
| `agl-run/0391-build-slow-passes-let-others-run` | accepts | A task beside a loop that sorts a list of 0.7 ms in each of 90 passes gets a turn in 9 passes or fewer |
| `agl-run/0392-build-loop-that-turns-slow` | accepts | A task beside 2,048 slow calls has as many turns after a quick loop as without one, and as many when nothing waits on the clock. At 9863e002 it had 37 and 60 in place of 107 |
| `agl-run/0282-build-locked-body-is-not-interrupted` | accepts | Tasks add to one cell with a loop of several ms inside `with`: no update is lost |
| `agl-run/0283-build-constant-made-once` | accepts | Tasks read a constant holding a list, whose initializer loops for several ms: a second run would leak the first list, which the suite counts |
| `agl-run/0284-build-loop-yields-after-a-failed-with` | accepts | 0279 after a cancelled `with` and a trap caught in a `with` body. A constant that traps is refused by the checker |
| `agl-run/0058-build-pure-loop-beside-printer` | accepts | Changed: its lines must not hang on the clock |
| `agl-run/0258-build-oldest-ready-first` | accepts | Changed: its loop that lets two waits fall due before one decision runs inside `with`, since a loop outside one now yields |
| `run/0009-loop-no-yield` | accepts | Unchanged: no yield under simulation |

There is no rejecting case: the rule refuses nothing. Unit tests: what a loop adds to the counter
and the strip each kind of pass gets (`agl-llvm`); the flag over spawn and end, `held`, when an ask reads the clock
at each pace, and which decisions read the clock (`agl-rt`). The runtime that `sanitize.sh thread`
builds has a slice of 0, so in that CI job every check yields: it finds a switch where none is safe,
and any case whose output hangs on the clock (case 0128 did, in #988, and 0074 here: it now makes its two
calls with no loop).

## Measures

User time against `main`, both at `-O1`: `bench/suite` and nine small loops, alone and beside a sleeping
task, within 2% (sort +2.5% in one run, -0.3% in the next). A `Seq` pipeline whose functions do almost
nothing is 6% slower, 0.3 ns an item, for the count in `filter`. Without it, a filter that lets nothing
through would never ask.

Fewer clock reads (#1003), medians of 11 alternating runs against main at 318e1a98 on an M-series Mac,
`net-pong` in thousands of requests a second:

| Clients | 1 worker | 10 workers |
| --- | --- | --- |
| 50, 16 in flight | 1,361 from 1,091 | 1,317 from 1,181 |
| 1 | 34.3 from 33.3 | 34.3 from 33.0 |
| 50 | 93 from 87 | 91 from 95 |
| 1,000 | 88 from 84 | 91.1 from 90.9 |

The Mac was busy: with 50 clients and 10 workers the runs of main alone go from 80 to 116. On a quieter day
9863e002 answered 1,741 with 16 in flight at one worker, from 1,305. Beside each other, before #1051, it answered
1,421 and the rule built 1,429.

At one worker `tasks` takes 0.501 s from 0.551. `select-fan-in` is 0.6% slower and `dijkstra` 1.0%, `pipeline` is
the same, and `par-map` and `sort` are 1.0% and 2.1% faster. With 50 clients and 10 workers, a worker
leaves the poller to another (`sched/stay.rs`) in 2.1 to 2.6% of the times it lies down, with this change and
without.

## Review

- spec-reviewer (design, 8d1396e8): fix-then-ship; 4 MAJOR and 3 MINOR, all taken into this note
- spec-reviewer (review, fb98aa9d): fix-then-ship; 2 MAJOR, 1 MINOR fixed
- rust-reviewer (review, fb98aa9d): fix-then-ship; 2 MAJOR, 1 MINOR fixed
- spec-reviewer (review, ad43cf35): fix-then-ship; 1 MAJOR, the copy of a shared collection, recorded above
- rust-reviewer (review, ad43cf35): ship
- spec-reviewer (review, 9863e002): fix-then-ship; 1 MAJOR, 2 MINOR fixed
- rust-reviewer (review, 9863e002): fix-then-ship; 1 MAJOR, 1 MINOR fixed
- rust-reviewer (review 2, 355a9200): ship
