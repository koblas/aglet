# G2 spike: green-thread runtime on LLVM (#696)

machine: Apple M1 Max | 10 logical CPUs, 8 performance cores | page 16384 B | N = 8 workers | median of 5 runs

| Measurement | Result |
| --- | --- |
| Memory per idle task (100k parked on recv) | 16611 B committed, 256 KiB reserved |
| Spawn + run + end an empty task | 2789 ns fresh stack, 461 ns pooled stack |
| Context switch, bare (`rt_switch`) | 12.2 ns |
| Yield, task to scheduler to task | 52.1 ns |
| Channel hand-off, one way, 1 worker | 66 ns |
| Channel hand-off, one way, 2 workers (the pair stays on one worker: `runnext` is not stolen) | 78 ns |
| coro-prime-sieve n=1000, filter check off (whole run, incl. thread start and stop) | 1 worker 129.5 ms, 8 workers 36.3 ms |
| coro-prime-sieve n=1000, filter check on (whole run, incl. thread start and stop) | 1 worker 127.8 ms, 8 workers 41.6 ms |
| coro-prime-sieve n=2000, filter check off (whole run, incl. thread start and stop) | 1 worker 684.7 ms, 8 workers 125.6 ms |
| coro-prime-sieve n=2000, filter check on (whole run, incl. thread start and stop) | 1 worker 682.2 ms, 8 workers 123.5 ms |
| Fan-in: 8 producers x 250000, select over 9 arms incl. 1 ms timer (whole run) | 1 worker 13.8 M msg/s (94 ticks), 8 workers 2.1 M msg/s (630 ticks) |
| Pure sieve n=20M: check off / every back-edge / once per 4096-iteration strip | 28.7 ms / 38.7 ms (+34.9%) / 28.8 ms (+0.3%) |
| Ping-pong beside a hot pure loop, 1 worker, check off | longest stall 150.67 ms; loop took 151 ms |
| Ping-pong beside a hot pure loop, 1 worker, check every back-edge | longest stall 3.12 ms; loop took 804 ms |
| Ping-pong beside a hot pure loop, 1 worker, check per strip | longest stall 3.10 ms; loop took 496 ms |
| Dummy C call: on task stack / switched to worker stack | 0.94 ns / 4.12 ns (+3.19 ns) |
| Trap in one task (question 3) | 1 trap (code 7), counted values live 0 -> 0, abandon actions 1, normal closes 4, other tasks finished 1, process alive |
| Trap cost, unwinding 5 frames | 79885 ns per trap |
| Stack overflow, no handler | process killed by signal 10 |
| Stack overflow, guard-page handler | process survived; overflows ended as tasks: 1; other task finished: true |
