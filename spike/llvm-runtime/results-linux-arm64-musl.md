# G2 spikes: green-thread runtime and lowerings on LLVM (#696, #699)

machine: Apple M1 Max, aarch64 linux Linux 7.2.12-orbstack-00394-gbecdd6130068 (static musl build) | 6 logical CPUs, ? performance cores | page 4096 B | N = 6 workers | median of 5 runs

| Measurement | Result |
| --- | --- |
| Memory per idle task (100k parked on recv) | 5301 B committed, 256 KiB reserved |
| Spawn + run + end an empty task | 2692 ns fresh stack, 690 ns pooled stack |
| Context switch, bare (`rt_switch`) | 12.1 ns |
| Yield, task to scheduler to task | 55.9 ns |
| Channel hand-off, one way, 1 worker | 64 ns |
| Channel hand-off, one way, 2 workers (the pair stays on one worker: `runnext` is not stolen) | 77 ns |
| coro-prime-sieve n=1000, filter check off (whole run, incl. thread start and stop) | 1 worker 75.0 ms, 6 workers 41.7 ms |
| coro-prime-sieve n=1000, filter check on (whole run, incl. thread start and stop) | 1 worker 75.3 ms, 6 workers 46.7 ms |
| coro-prime-sieve n=2000, filter check off (whole run, incl. thread start and stop) | 1 worker 358.0 ms, 6 workers 135.0 ms |
| coro-prime-sieve n=2000, filter check on (whole run, incl. thread start and stop) | 1 worker 346.0 ms, 6 workers 144.1 ms |
| Fan-in: 8 producers x 250000, select over 9 arms incl. 1 ms timer (whole run) | 1 worker 12.6 M msg/s (52 ticks), 6 workers 1.2 M msg/s (1109 ticks) |
| Pure sieve n=20M: check off / every back-edge / once per 4096-iteration strip | 38.8 ms / 48.8 ms (+25.6%) / 38.5 ms (-0.8%) |
| Ping-pong beside a hot pure loop, 1 worker, check off | longest stall 192.08 ms; loop took 192 ms |
| Ping-pong beside a hot pure loop, 1 worker, check every back-edge | longest stall 6.62 ms; loop took 3478 ms |
| Ping-pong beside a hot pure loop, 1 worker, check per strip | longest stall 6.53 ms; loop took 2948 ms |
| Dummy C call: on task stack / switched to worker stack | 0.95 ns / 2.85 ns (+1.90 ns) |
| Trap in one task (question 3) | 1 trap (code 7), counted values live 0 -> 0, abandon actions 1, normal closes 4, other tasks finished 1, process alive |
| Trap cost, unwinding 5 frames | 15527 ns per trap |
| Stack overflow, no handler | killed by signal 11 |
| Stack overflow, guard-page handler (GT-6: report, then end the process) | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| List copy on write: 1000000 pushes on a count-one list, then `let ys = xs; xs[0] = -1`, then `xs[1] = -2` | copies during the pushes 0; the first set copies once (1 copy, 8000000 bytes): xs[0] = -1, ys[0] = 0; the second set copies 0; buffers live after both are released 0 |
| List branches: push onto a shared list; set on a SHARED list whose other owner released; `ys[10]` on a list of 10 | push copies 1 (xs has 11 elements, ys 10); the set copies 0; the read traps with code 2 |
| In-place cost on a count-one List<Int> | push 4.33 ns, set 1.85 ns per element |
| A SHARED List<String> whose other owner released it, then `xs.push(s)` with `s` also kept by the sender | count back to 1 with SHARED true; pushed in place (copies 0); `s` marked SHARED true; buffers live after release 0 |
| A unique List<String> (1000 elements) crosses tasks | moved: buffers marked 0, buffers live after the receiver released it 0. With one element also held by the sender: marked 1 (that element: SHARED true) |
| A shared List<String> (1000 elements) sent to 8 tasks, each doing 200000 retain/release pairs on the list and on an element, 6 workers | marked 1001; the list's count after the tasks: 1 with SHARED true; after the root's release: 1001 buffers freed, 0 live; 47.1 ns per pair, contended |
| Negative control: 8 tasks × 2000000 retains on one count, 6 workers | plain counts (storage not marked) lost 11541710 updates; SHARED counts lost 0 |
| One retain/release pair, one thread, not inlined | unshared (plain path) 4.15 ns; SHARED (atomic path, uncontended) 9.86 ns |
| defer, mode 0: `return Ok(i)` (normal exit) | Ok(5); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 1: `break`, then `return Ok(i)` (normal exit) | Ok(3); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 2: `step(i)?` returns Err (failure exit) | Err(41); finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 3: `trap(9)` (failure exit) | trap 9; finish ran 0, abandon ran 1, counted values leaked 0 |
| defer, mode 4: as 0, but `finish` fails, so `defer w.finish()?` returns its Err | Err(77); finish ran 1, abandon ran 0, counted values leaked 0 |
| defer, mode 5: as 0, but `finish` traps after taking the resource (failure exit) | trap 13; finish ran 1, abandon ran 0, counted values leaked 0 |
| A trap in a group body while a child blocks: the `group` catch point catches, cancels, waits, raises again | waited while unwinding false; child saw the cancel true; the opener got trap 21 |
| Return trace: Err made 3 calls down, passed up by 3 `?` | tag 1 payload -5; 4 positions recorded, 4 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ? |
| Return trace: Err made 20 calls down, passed up by 20 `?` | tag 1 payload -5; 21 positions recorded, 16 kept: quotes/quote.agl:2:23 Err(E(x)); quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; quotes/quote.agl:7:29 ?; … 5 more dropped |
| Ok path of a hot call returning Result<Int, E>: 16 bytes in registers / 88 bytes with the inline trace, through sret | 0.95 ns / 0.95 ns per call (-0%) |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `none` | 81.9 ms (+0.0%): insert 1.5, lookup 72.7, fold 7.5, release 0.5 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `elided` | 86.3 ms (+5.3%): insert 1.5, lookup 76.6, fold 7.7, release 0.5 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_plain` | 87.4 ms (+6.7%): insert 1.5, lookup 77.4, fold 7.9, release 0.4 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive` | 90.7 ms (+10.8%): insert 1.5, lookup 81.2, fold 7.7, release 0.4 |
| Map<Int, Int> of 16384 keys: insert all, 64× look up all, 64× fold, release — `naive_atomic` | 107.4 ms (+31.2%): insert 1.5, lookup 96.2, fold 9.2, release 0.4 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `none` | 2094.8 ms (+0.0%): insert 507.9, lookup 1127.3, fold 301.4, release 98.3 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `elided` | 1908.3 ms (-8.9%): insert 508.5, lookup 1098.1, fold 281.8, release 95.8 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_plain` | 1942.0 ms (-7.3%): insert 521.0, lookup 1057.1, fold 255.7, release 92.3 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive` | 2046.2 ms (-2.3%): insert 490.4, lookup 1162.4, fold 275.9, release 85.2 |
| Map<Int, Int> of 1048576 keys: insert all, 2× look up all, 8× fold, release — `naive_atomic` | 2159.5 ms (+3.1%): insert 567.2, lookup 1142.6, fold 348.5, release 89.5 |
| Stack probes: a 64 KiB frame on a 32 KiB stack above a canary mapping, without probes | exit 0; stdout: "no fault; 9 canary bytes below the guard page were overwritten" |
| Stack probes: the same frame with `"probe-stack"="inline-asm"` | killed by signal 6; stderr: "agl: stack overflow in a task; the process ends (GT-6)" |
| Runtime call made within 8 KiB of the guard page (entry check, headroom 16 KiB) | killed by signal 6; stderr: "agl: stack overflow in a task, on entry to a runtime call; the process ends (GT-6)" |
| Entry check cost (inlined, plus the non-inlined TLS call that finds the running task) | 1.19 ns |
| A landing pad that yields while a trap unwinds | killed by signal 6; stderr: "agl: a switch point was reached while a trap unwinds" |
| vm.max_map_count | exit 0; stdout: "vm.max_map_count 262144; separate stacks before mmap failed: 131065 (2.00 mappings each); carved from one reservation: 2.00 mappings per stack" |
| 136072 idle tasks under vm.max_map_count = 262144 | killed by signal 6; stderr: "mmap of a task stack failed" |
