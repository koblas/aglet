# net-pong

The throughput of a server built with `agl build` (#911). This is not a conformance case.

`src/main.agl` is the smallest server that shows the cap. It listens on the port it is given and,
for each chunk it reads, writes `+PONG` once for every RESP array (`*`) in the chunk. The repro in
#911 answers once per chunk, so under `redis-benchmark -P 16` it sends one reply for sixteen
requests and the client waits forever. That is a fault of the program, not of the runtime.

Run it from the repository root. It needs `redis-benchmark` (`brew install redis`).

```
cargo build --release -p agl
bench/net-pong/run.sh target/release/agl
```

`run.sh` builds the server and runs `redis-benchmark -t ping_mbulk` against it at 1 client, at 50
clients, and at 50 clients pipelining 16. It prints the median over `RUNS` rounds (default 3) of
requests per second, with p50 and p99 latency.

To compare a change, build `agl` before and after, copy each binary out of `target/`, and pass
both: `run.sh OLD NEW`. The two servers run in turn, round by round, so load on the machine hits
both alike. The runtime is linked into `agl` itself (`agl-llvm`'s `RUNTIME`), so the binary
decides which runtime a server gets.

| Variable | Effect |
| --- | --- |
| `RUNS=n` | Rounds per row (default 3) |
| `COUNT=1` | macOS only. Loads `syscalls.c` into each AGL server and prints its host calls per request: kevent polls (zero timeout, with the mean time of one), blocking waits, filter changes, `recv` and `send` |
| `REDIS=1` | Adds `redis-server` as a baseline row |
| `INTERP=1` | Adds `agl run` with the first binary, at a tenth of the requests |

Requests per second move with the load on the machine; `run.sh` prints the load average before
and after. The calls per request from `COUNT=1` barely move with load, so compare those first.
At `93599723` a request at 50 clients took 5.5 kevent polls of about 11 µs each, and that was
the whole of the #911 cap.
