# G2 spikes: green-thread runtime and lowerings on LLVM (#696, #699)

machine: Apple M1 Max, macos | 10 logical CPUs, 8 performance cores | page 16384 B | N = 8 workers | median of 5 runs

| Measurement | Result |
| --- | --- |
| Memory per idle task (100k parked on recv) | 16626 B committed, 256 KiB reserved |
| Spawn + run + end an empty task | 3161 ns fresh stack, 550 ns pooled stack |
| Context switch, bare (`rt_switch`) | 12.2 ns |
| Yield, task to scheduler to task | 56.0 ns |
| Channel hand-off, one way, 1 worker | 64 ns |
| Channel hand-off, one way, 2 workers (the pair stays on one worker: `runnext` is not stolen) | 77 ns |
| coro-prime-sieve n=1000, filter check off (whole run, incl. thread start and stop) | 1 worker 118.4 ms, 8 workers 36.5 ms |
| coro-prime-sieve n=1000, filter check on (whole run, incl. thread start and stop) | 1 worker 124.3 ms, 8 workers 37.4 ms |
| coro-prime-sieve n=2000, filter check off (whole run, incl. thread start and stop) | 1 worker 617.7 ms, 8 workers 125.4 ms |
| coro-prime-sieve n=2000, filter check on (whole run, incl. thread start and stop) | 1 worker 631.1 ms, 8 workers 117.0 ms |
| Fan-in: 8 producers x 250000, select over 9 arms incl. 1 ms timer (whole run) | 1 worker 13.7 M msg/s (115 ticks), 8 workers 1.7 M msg/s (760 ticks) |
| Pure sieve n=20M: check off / every back-edge / once per 4096-iteration strip | 29.8 ms / 39.3 ms (+32.0%) / 31.1 ms (+4.5%) |
| Ping-pong beside a hot pure loop, 1 worker, check off | longest stall 147.57 ms; loop took 148 ms |
| Ping-pong beside a hot pure loop, 1 worker, check every back-edge | longest stall 2.57 ms; loop took 1377 ms |
| Ping-pong beside a hot pure loop, 1 worker, check per strip | longest stall 2.63 ms; loop took 877 ms |
| Dummy C call: on task stack / switched to worker stack | 0.94 ns / 4.12 ns (+3.18 ns) |
| Trap in one task (question 3) | 1 trap (code 7), counted values live 0 -> 0, abandon actions 1, normal closes 4, other tasks finished 1, process alive |
| Trap cost, unwinding 5 frames | 80065 ns per trap |
| Stack overflow, no handler | killed by signal 10 |
| Stack overflow, guard-page handler (GT-6: report, then end the process) | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| List copy on write: 1000000 pushes on a count-one list, then `let ys = xs; xs[0] = -1`, then `xs[1] = -2` | copies during the pushes 0; the first set copies once (1 copy, 8000000 bytes): xs[0] = -1, ys[0] = 0; the second set copies 0; buffers live after both are released 0 |
| List branches: push onto a shared list; set on a SHARED list whose other owner released; `ys[10]` on a list of 10 | push copies 1 (xs has 11 elements, ys 10); the set copies 0; the read traps with code 2 |
| In-place cost on a count-one List<Int> | push 2.60 ns, set 1.47 ns per element |
| A SHARED List<String> whose other owner released it, then `xs.push(s)` with `s` also kept by the sender | count back to 1 with SHARED true; pushed in place (copies 0); `s` marked SHARED true; buffers live after release 0 |
| A unique List<String> (1000 elements) crosses tasks | moved: buffers marked 0, buffers live after the receiver released it 0. With one element also held by the sender: marked 1 (that element: SHARED true) |
| A shared List<String> (1000 elements) sent to 8 tasks, each doing 200000 retain/release pairs on the list and on an element, 8 workers | marked 1001; the list's count after the tasks: 1 with SHARED true; after the root's release: 1001 buffers freed, 0 live; 46.6 ns per pair, contended |
| Negative control: 8 tasks × 2000000 retains on one count, 8 workers | plain counts (storage not marked) lost 13940735 updates; SHARED counts lost 0 |
| One retain/release pair, one thread, not inlined | unshared (plain path) 4.09 ns; SHARED (atomic path, uncontended) 9.68 ns |
| defer, mode 0: `return Ok(i)` (normal exit) | Ok(5); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 1: `break`, then `return Ok(i)` (normal exit) | Ok(3); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 2: `step(i)?` returns Err (failure exit) | Err(41); finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 3: `trap(9)` (failure exit) | trap 9; finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 4: as 0, but `finish` fails, so `defer w.finish()?` returns its Err | Err(77); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 5: as 0, but `finish` traps after taking the resource (failure exit) | trap 13; finish ran 1, abandon ran 0, counted values leaked 0 |
| A trap in a group body while a child blocks: the `group` catch point catches, cancels, waits, raises again | waited while unwinding false; child saw the cancel true; the opener got trap 21 |
| Return trace: Err made 3 calls down, passed up by 3 `?` | tag 1 payload -5; 4 positions recorded, 4 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ? |
| Return trace: Err made 20 calls down, passed up by 20 `?` | tag 1 payload -5; 21 positions recorded, 16 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; … 5 more dropped |
| Ok path of a hot call returning Result<Int, E>: 16 bytes in registers / 88 bytes with the inline trace, through sret | 0.93 ns / 0.93 ns per call (-0%) |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `none` | 78.7 ms (+0.0%): insert 1.2, lookup 69.7, fold 7.5, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `elided` | 78.3 ms (-0.6%): insert 1.3, lookup 69.3, fold 7.4, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_plain` | 83.1 ms (+5.6%): insert 1.3, lookup 73.9, fold 7.7, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive` | 86.0 ms (+9.3%): insert 1.3, lookup 77.3, fold 7.0, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_atomic` | 91.6 ms (+16.5%): insert 1.3, lookup 82.6, fold 7.5, release 0.2 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `none` | 1385.2 ms (+0.0%): insert 380.8, lookup 761.3, fold 215.2, release 50.7 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `elided` | 1381.7 ms (-0.3%): insert 433.0, lookup 693.5, fold 200.4, release 48.5 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_plain` | 1277.8 ms (-7.8%): insert 337.0, lookup 703.6, fold 226.5, release 58.5 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive` | 1560.1 ms (+12.6%): insert 441.5, lookup 826.8, fold 194.9, release 57.9 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_atomic` | 1537.8 ms (+11.0%): insert 487.0, lookup 811.5, fold 217.5, release 53.1 |
| Stack probes: a 64 KiB frame on a 32 KiB stack above a canary mapping, without probes | exit 0; stdout: "no fault; 9 canary bytes below the guard page were overwritten" |
| Stack probes: the same frame with `"probe-stack"="inline-asm"` | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| Runtime call made within 8 KiB of the guard page (entry check, headroom 16 KiB) | killed by signal 6; stderr: "agl: stack overflow in a task, on entry to a runtime call; the process ends (GT-6)" |
| Entry check cost (inlined, plus the non-inlined TLS call that finds the running task) | 1.90 ns |
| A landing pad that yields while a trap unwinds | killed by signal 6; stderr: "agl: a switch point was reached while a trap unwinds" |
