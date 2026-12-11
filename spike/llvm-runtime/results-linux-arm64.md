# G2 spikes: green-thread runtime and lowerings on LLVM (#696, #699)

machine: Apple M1 Max, aarch64 linux Linux 7.2.12-orbstack-00394-gbecdd6130068 | 6 logical CPUs, ? performance cores | page 4096 B | N = 6 workers | median of 5 runs

| Measurement | Result |
| --- | --- |
| Memory per idle task (100k parked on recv) | 9465 B committed, 256 KiB reserved |
| Spawn + run + end an empty task | 5292 ns fresh stack, 763 ns pooled stack |
| Context switch, bare (`rt_switch`) | 12.3 ns |
| Yield, task to scheduler to task | 55.3 ns |
| Channel hand-off, one way, 1 worker | 67 ns |
| Channel hand-off, one way, 2 workers (the pair stays on one worker: `runnext` is not stolen) | 77 ns |
| coro-prime-sieve n=1000, filter check off (whole run, incl. thread start and stop) | 1 worker 139.2 ms, 6 workers 54.5 ms |
| coro-prime-sieve n=1000, filter check on (whole run, incl. thread start and stop) | 1 worker 134.7 ms, 6 workers 63.6 ms |
| coro-prime-sieve n=2000, filter check off (whole run, incl. thread start and stop) | 1 worker 740.1 ms, 6 workers 186.8 ms |
| coro-prime-sieve n=2000, filter check on (whole run, incl. thread start and stop) | 1 worker 758.7 ms, 6 workers 189.6 ms |
| Fan-in: 8 producers x 250000, select over 9 arms incl. 1 ms timer (whole run) | 1 worker 12.0 M msg/s (59 ticks), 6 workers 1.6 M msg/s (970 ticks) |
| Pure sieve n=20M: check off / every back-edge / once per 4096-iteration strip | 38.2 ms / 50.0 ms (+31.1%) / 41.3 ms (+8.3%) |
| Ping-pong beside a hot pure loop, 1 worker, check off | longest stall 200.52 ms; loop took 201 ms |
| Ping-pong beside a hot pure loop, 1 worker, check every back-edge | longest stall 6.34 ms; loop took 941 ms |
| Ping-pong beside a hot pure loop, 1 worker, check per strip | longest stall 6.37 ms; loop took 701 ms |
| Dummy C call: on task stack / switched to worker stack | 0.94 ns / 2.87 ns (+1.93 ns) |
| Trap in one task (question 3) | 1 trap (code 7), counted values live 0 -> 0, abandon actions 1, normal closes 4, other tasks finished 1, process alive |
| Trap cost, unwinding 5 frames | 9626 ns per trap |
| Stack overflow, no handler | killed by signal 11 |
| Stack overflow, guard-page handler (GT-6: report, then end the process) | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| List copy on write: 1000000 pushes on a count-one list, then `let ys = xs; xs[0] = -1`, then `xs[1] = -2` | copies during the pushes 0; the first set copies once (1 copy, 8000000 bytes): xs[0] = -1, ys[0] = 0; the second set copies 0; buffers live after both are released 0 |
| List branches: push onto a shared list; set on a SHARED list whose other owner released; `ys[10]` on a list of 10 | push copies 1 (xs has 11 elements, ys 10); the set copies 0; the read traps with code 2 |
| In-place cost on a count-one List<Int> | push 2.56 ns, set 1.79 ns per element |
| A SHARED List<String> whose other owner released it, then `xs.push(s)` with `s` also kept by the sender | count back to 1 with SHARED true; pushed in place (copies 0); `s` marked SHARED true; buffers live after release 0 |
| A unique List<String> (1000 elements) crosses tasks | moved: buffers marked 0, buffers live after the receiver released it 0. With one element also held by the sender: marked 1 (that element: SHARED true) |
| A shared List<String> (1000 elements) sent to 8 tasks, each doing 200000 retain/release pairs on the list and on an element, 6 workers | marked 1001; the list's count after the tasks: 1 with SHARED true; after the root's release: 1001 buffers freed, 0 live; 46.0 ns per pair, contended |
| Negative control: 8 tasks × 2000000 retains on one count, 6 workers | plain counts (storage not marked) lost 11551487 updates; SHARED counts lost 0 |
| One retain/release pair, one thread, not inlined | unshared (plain path) 4.17 ns; SHARED (atomic path, uncontended) 9.94 ns |
| defer, mode 0: `return Ok(i)` (normal exit) | Ok(5); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 1: `break`, then `return Ok(i)` (normal exit) | Ok(3); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 2: `step(i)?` returns Err (failure exit) | Err(41); finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 3: `trap(9)` (failure exit) | trap 9; finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 4: as 0, but `finish` fails, so `defer w.finish()?` returns its Err | Err(77); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 5: as 0, but `finish` traps after taking the resource (failure exit) | trap 13; finish ran 1, abandon ran 0, counted values leaked 0 |
| A trap in a group body while a child blocks: the `group` catch point catches, cancels, waits, raises again | waited while unwinding false; child saw the cancel true; the opener got trap 21 |
| Return trace: Err made 3 calls down, passed up by 3 `?` | tag 1 payload -5; 4 positions recorded, 4 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ? |
| Return trace: Err made 20 calls down, passed up by 20 `?` | tag 1 payload -5; 21 positions recorded, 16 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; … 5 more dropped |
| Ok path of a hot call returning Result<Int, E>: 16 bytes in registers / 88 bytes with the inline trace, through sret | 0.94 ns / 0.95 ns per call (+1%) |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `none` | 98.1 ms (+0.0%): insert 1.4, lookup 88.7, fold 7.5, release 0.5 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `elided` | 101.6 ms (+3.5%): insert 1.6, lookup 91.9, fold 7.6, release 0.4 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_plain` | 105.5 ms (+7.5%): insert 1.7, lookup 95.4, fold 8.0, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive` | 108.0 ms (+10.0%): insert 1.5, lookup 98.3, fold 7.9, release 0.2 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_atomic` | 129.9 ms (+32.4%): insert 1.6, lookup 117.8, fold 10.3, release 0.3 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `none` | 3473.7 ms (+0.0%): insert 1096.5, lookup 2047.9, fold 251.7, release 65.1 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `elided` | 3486.9 ms (+0.4%): insert 1097.4, lookup 2010.5, fold 284.5, release 74.0 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_plain` | 3503.4 ms (+0.9%): insert 1033.1, lookup 2193.8, fold 293.6, release 70.0 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive` | 3858.5 ms (+11.1%): insert 1198.1, lookup 2342.3, fold 283.8, release 63.8 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_atomic` | 3872.3 ms (+11.5%): insert 1026.2, lookup 2281.0, fold 315.6, release 63.5 |
| Stack probes: a 64 KiB frame on a 32 KiB stack above a canary mapping, without probes | exit 0; stdout: "no fault; 9 canary bytes below the guard page were overwritten" |
| Stack probes: the same frame with `"probe-stack"="inline-asm"` | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| Runtime call made within 8 KiB of the guard page (entry check, headroom 16 KiB) | killed by signal 6; stderr: "agl: stack overflow in a task, on entry to a runtime call; the process ends (GT-6)" |
| Entry check cost (inlined, plus the non-inlined TLS call that finds the running task) | 1.19 ns |
| A landing pad that yields while a trap unwinds | killed by signal 6; stderr: "agl: a switch point was reached while a trap unwinds" |
| vm.max_map_count | exit 0; stdout: "vm.max_map_count 262144; separate stacks before mmap failed: 131060 (2.00 mappings each); carved from one reservation: 2.00 mappings per stack" |
| 136072 idle tasks under vm.max_map_count = 262144 | killed by signal 6; stderr: "mmap of a task stack failed" |
