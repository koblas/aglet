# The benchmark suite

Standard programs that measure how fast code built with `agl build --release` runs, each beside a
Go program that does the same work, so a number reads as a ratio to Go. The suite also times the
compiler itself: `agl check` and that build of every program. None of this is a conformance case.

| Benchmark | What it exercises |
| --- | --- |
| `binary-trees` | Building and walking complete binary trees: allocation and reference counting |
| `dijkstra` | Shortest paths over a generated graph of 1.15M nodes and 5.75M edges: lists and the standard library heap |
| `exprs` | Building, simplifying and evaluating expression trees: sum types and allocation |
| `fib` | Naive recursive Fibonacci: function calls and integer adds |
| `file-io` | Writing 8M generated lines to a file, reading them back line by line |
| `groups` | 2M events added to 1,000 lists in a `Map` and 1,000 sets in a `List`: `update` of a collection held in another (#999) |
| `inventory` | A stock ledger applying 6.5M typed commands: records, maps and error values |
| `jsonl` | Writing 210k order records as JSON lines and parsing them back: strings and `std.json` |
| `lru` | 32M operations on a least-recently-used cache of 4,096 entries |
| `nbody` | The n-body simulation: `Float` arithmetic and square roots over a list |
| `net-pong` | A TCP server under `redis-benchmark` PING at 1, 50, 50 pipelined, 400 and 1,000 clients, and at 50 beside 400 idle connections: the scheduler, the poller and socket I/O (#911, #926, #980) |
| `par-map` | A pure CPU-bound function over 200k numbers with `par_map` |
| `pipeline` | A producer, 8 workers and a collector joined by two bounded channels |
| `scan` | 2,000 passes over a text of 1,000 characters by character position, ASCII and mixed: `String.len` and `slice` |
| `select-fan-in` | 8 producers on their own channels, and one loop that takes from them with `select` and a timeout |
| `sieve` | Sieve of Eratosthenes over a `List<Bool>`: indexed reads and writes |
| `sort` | Sorting generated integers with the standard library sort |
| `strings` | Building, splitting, upper-casing and joining 6M generated words |
| `tasks` | A ring of 100 tasks passing a token through channels, then a fan-out and fan-in |
| `word-count` | Counting generated words in a `Map<String, Int>` |
| `worklist` | Emptying a set of 2M items with `pop`, and 4M pops of a set that gets a new item after each (#1015) |

Each of the fourteen programs that count (see *Against Go*) has a `SPEC.md`: enough, with the shared
rules in `SPEC-RULES.md`, to write a version in another language without sight of any program here.

The AGL and Go programs of `dijkstra`, `exprs`, `inventory`, `jsonl`, `lru` and `pipeline` were
written from their spec and the shared rules, without sight of each other, for the suitability review
of December 2026. `select-fan-in` and `par-map` were written the same way, by models that saw their
spec, the shared rules and `agl guide` and no other program. For `file-io`, `net-pong`, `sort`,
`strings`, `tasks` and `word-count` the Go programs came first, and the spec was written from what
they do. Their AGL programs were then written from the spec, on December 28, 2026, by models that saw
the same three things and nothing else.

No AGL program of the fourteen had a tuning round: the speed gate asks how fast code is that a model
writes once. Change one only for correctness, or when the language changes under it.

## Running it

Run from the repository root. It needs Go, and `redis-benchmark` for `net-pong` (`brew install
redis`, or `apt install redis-tools`; or pass `--no-server`).

```
cargo build --release -p agl
bench/run.py --agl target/release/agl --out results.json
```

`run.py` builds every benchmark with the `agl` given and with Go, runs each program once per round
(`--runs`, default 5) and prints a table of medians: AGL time, AGL build time, Go time and the ratio.
The `±` beside a time is half the range of its rounds, as a percentage of the median.
`--out` writes every metric as JSON: wall and CPU seconds, peak memory, `agl check` and `agl build`
seconds, the checksum line, and for `net-pong` requests per second, p50 and p99 latency and host
calls per request at each load. `rounds` holds what every round measured, in order; `agl check` and the builds are timed
once and have none. `--only fib,sort` runs a few. It exits 1 when a program fails, or when the AGL and Go
lines of a benchmark differ.

To measure a change, build `agl` before and after, copy each binary out of `target/`, and pass both:

```
bench/run.py --agl OLD --agl-b NEW --out ab.json
bench/compare.py ab.json
```

Every `agl` makes release builds. The one exception is an `OLD` from before `--release` was built
(#996): it makes plain builds, and the results say so (`build` in `meta`, and a line under each table).

The programs of both run in turn, round by round, so load on the machine hits them alike. The
runtime is linked into `agl` itself (`agl-llvm`'s `RUNTIME`), so the binary decides which runtime a
program gets. Programs run on as many cores as the machine has, both AGL's, which take `AGL_WORKERS`
from your shell, and Go's. More workers take more CPU time for the same work, so an `OLD` from before
that was the default may show less of it for `pipeline` and `par-map`. `compare.py` prints what moved and exits 1 when a program of the change fails, whether
or not the base's passed, or when a metric passed its bound (the table is in its docstring): CPU time 15% higher, peak memory 20% higher, requests per second
30% lower, or host calls per request 10% higher. Builds and checks are timed once, so they never
fail it: the table marks one over 25% higher as `slower`. `compare.py NEW.json --base
OLD.json` compares two separate runs, for example two CI artifacts, though less sharply.

It judges medians, and shows the lowest and highest round behind each. In an A/B run, ranges that do
not meet mean a steady difference, which more rounds will not remove even when it is within its bound;
ranges that overlap may be noise.

On macOS and Linux, `net-pong` loads `syscalls.c` or `syscalls_linux.c` into the AGL server to
count its poller polls, blocking waits, filter changes, `recv` and `send`. Those counts barely move
with load, so they are the sharpest signal for runtime I/O changes. At `93599723` a request at 50
clients took 5.5 zero-timeout polls of about 11 µs each, and that was the whole of the #911 cap.

Two loads ask what a connection costs while it does nothing: `c400` (400 clients) and `c50idle400`
(50 clients while `run.py` holds 400 more connections open, each answered once and then silent).
Host calls per request miss that cost: at `626ac44f` they stayed flat while 400 idle connections took
50 clients from about 60,000 requests a second to 7,000, all of it scheduler time (#926). Read the
requests per second of both against `c50` of the same run. `run.py` raises its soft limit on open files to 2,048 for them and for `c1000`.

`net-pong` prints a second table: requests per second, p50 and p99 of every program at each load.
Latency is where the scheduler's order shows (#980, #983), at `c50` and `c1000` above all. Its Go
program runs twice. `go` has one goroutine per connection, the usual Go server. `go2` has two, one
that reads and passes each chunk over an unbuffered channel to one that answers, which is the work
the AGL server's two tasks do. `compare.py` shows p50 and p99 at those two loads and judges neither.

## Against Go

```
bench/bar.py results.json
```

`bar.py` sets the results against the bar of the speed gate (BK-124, BK-125 and BK-128 in
`docs/decisions.md`). For each of the fourteen programs that count it prints AGL's wall time and peak
memory over Go's, then the geometric mean of each and the worst program. `net-pong` is given as time per
request at 50 and at 1,000 clients. The kernels `fib`, `binary-trees`, `sieve` and `nbody` are listed
below and count toward nothing. It reports, and fails only with `--judge` (see *The speed gate's lines*); a note says when a run could not be the
gate's, for example because a Go program ran for less than half a second.

A `cpu` benchmark runs under `bench/launch.c`, which measures it. On Linux a child of Python never
shows less peak memory than Python's own 19 MiB, which hid what small programs use. Peak memory from
runs before December 26, 2026 has that floor.

## In CI

`.github/workflows/bench.yml` runs the suite on a Linux runner and keeps `results.json`, the table
and any comparison as an artifact named `bench-<commit>-<event>` for 90 days. The job summary shows
the tables.

Every run also times how `agl check` grows, on the head commit alone, and keeps `check-growth.json`.

- **Push to `main`** that touches `crates/` or `bench/`: records `main`.
- **Pull requests** that touch `agl-rt`, `agl-llvm`, `agl-ir` or `bench/`: the merge base against the
  head, and `compare.py` fails the check on a regression. The check is required,
  and is skipped, which counts as passed, when nothing it measures changed.
- **Weekly** (Monday) and **by hand** from the Actions tab: `main` a week ago, or a `base` commit you
  give, against `main` now. A regression opens an issue labelled `perf`, or comments on the open one.

## How check time grows

`bench/check_growth.py` asks a different question: does `agl check` slow down as a program grows? It
writes an AGL package of 10,000 lines and one of 100,000, times `agl check` on both, and compares the
time per line. The bar is at most 1.5 times as long per line at 100,000 lines; over 3 times is a
reason to stop. The script reports where the ratio stands, and fails on it only with `--judge`.

```
python3 bench/check_growth.py --agl target/release/agl
```

The package is made to look like application code: 17 kinds of part (records, state enums,
interfaces, generics, parsers, tests and so on), each drawn with its own number of fields, variants
and statements, in modules of 40 to 431 lines that import about four others. A larger package has
more modules, never larger ones. So the ratio says nothing about one very long file or one very deep
type. `--keep DIR` writes the packages and stops, for a profiler.

*Cold* is a check with an empty cache. *Edited* is a check after a new one-line change in a function
body, with the cache of the check before it. At `33d1e53a` on an Apple M1 Max, medians of five rounds:

| Lines | Files | Cold | Per line | Edited | Per line | Peak memory |
| --- | --- | --- | --- | --- | --- | --- |
| 9,915 | 96 | 0.166 s | 16.7 µs | 0.054 s | 5.4 µs | 33 MiB |
| 99,946 | 888 | 1.630 s | 16.3 µs | 0.416 s | 4.2 µs | 192 MiB |

Time per line at 100,000 lines is 0.98 times that at 10,000 cold, and 0.77 times after an edit.
Starting `agl` takes about 11 ms, which flatters both; without it they are 1.04 and 0.94.

## Tuned versions

The bar is judged on the AGL program that a model wrote cold, with no round of tuning. A
`tuned/` directory beside it holds a second AGL package: the same work under the same spec, in
ordinary AGL, as a good programmer would write it after a look at a profile. It is there to
answer one question: is the bar met only by tuned programs?

`run.py` builds it and runs it in the same rounds on the size in `bench.json`, and its line must be
Go's. In an A/B run only the change builds it. `bar.py` lists it in a table of its own: cold, tuned,
Go, and the ratio of each to Go. It enters no mean, no worst program, no note and no judgement, and
`compare.py` does not read it. One that does not build, does not run or prints another line than
Go's still fails `run.py`: it is a broken program of the suite.

On an Apple M1 Max, medians of seven rounds in one run, with the compiler of `cf00e4f4` and Go
programs that take about a second:

| Program | Cold / Go | Tuned / Go | What the tuned version changes |
| --- | ---: | ---: | --- |
| `dijkstra` | 1.25 | 1.08 | An edge is one record of two `Int32`s, and a node's edges are walked as a slice |
| `file-io` | 1.11 | 0.94 | The reader has a 256 KiB buffer |
| `lru` | 1.59 | 1.42 | Two fields hold the ends of the recency list, in place of a sentinel slot |
| `pipeline` | 0.70 | 0.63 | A worker uses `map`, not `par_map`, and masks in place of remainders |
| `strings` | 1.60 | 1.46 | `map` builds the words of a line, and the hash walks `chars()` with no list |
| `word-count` | 1.43 | 0.91 | A word is joined once from all its syllables, and `Map.update` counts it |

The cold programs of `file-io`, `strings` and `word-count` were written anew since; they take about
as long as the ones in this table. Not every one of these ratios is like for like: the Go program of `file-io` keeps `bufio`'s default
buffer, and that of `word-count` still joins a word syllable by syllable.

Two more were tried and gained less than 5%, so they have no tuned version. `exprs` took as long
when it matched on both children without an `Option` and shared the leaves 0 and 1. `par-map` took
as long with a mask and a shift in place of `% 2` and `/ 2`. `collections.Lru` is not used for
`lru`: it finds a key through a tree, and the spec allows no O(log n) structure.

## The speed gate's lines

`bar.py --judge` and `check_growth.py --judge` print whether the run holds, and exit 1 when it does
not. Without the option neither judges, and both work as the sections above say. The gate passed on
December 28, 2026, at `d95423cf`, in three CI runs of that commit (BK-161):

| Line | At most | EPYC 7763 | EPYC 7763 | Xeon 6975P-C | Judged by |
| --- | ---: | ---: | ---: | ---: | --- |
| Time, geometric mean of the fourteen programs | 1.25 | 0.990 | 0.987 | 0.995 | `bar.py` |
| Time, worst program (`word-count`) | 2.0 | 1.706 | 1.696 | 1.555 | `bar.py` |
| Peak memory, geometric mean | 1.5 | 0.866 | 0.864 | 0.892 | `bar.py` |
| Check time per line, 100,000 lines over 10,000 | 1.5 | 1.03 | 1.00 | 1.04 | `check_growth.py`, cold and edited each; cold is the higher |

A program that is missing or failed, a server load that is missing, or a growth ratio that is missing
fails a judged run, since the line cannot be judged. A Go program under half a second, fewer than
five rounds, fewer than four cores or other package sizes only add a note that this is no gate run.

In `bench.yml` the setting `ENFORCE_SPEED_GATE` turns the option on for pull requests: `suite` then
fails when a line breaks, after it has written the summary and uploaded the artifact.

One run can be wrong. GitHub's runners are virtual machines on shared hardware, so a neighbour can
slow a program for a whole run, and the kind of processor differs from run to run. The worst program
has the least room: a sixth more time there breaks its line. Run it again before you
believe a line is broken.

## Adding a benchmark

One directory per benchmark, `bench/suite/<name>/`:

| File | Holds |
| --- | --- |
| `agl.toml`, `src/main.agl` | The AGL program; the package name and the `module` line match the directory (`-` becomes `_`) |
| `go/go.mod`, `go/main.go` | The Go program, module `bench`, standard library only |
| `bench.json` | How to run it: `{"kind": "cpu", "args": ["<size>"], "what": "<one line>"}` |

`scan` breaks one of the rules below: its Go program runs for less than half a second. It asks
whether a position in a text still costs the same wherever it is (#1004), and when it does not, a
size that kept Go busy for that long would keep AGL busy for minutes. It counts towards nothing in
`bar.py`.

The rules every benchmark keeps:

- **One size argument.** Both programs read the size from their first argument. `bench.json` gives
  the size the suite runs. For a program that counts, it is chosen so that the Go one takes about 1.0 to
  1.3 seconds on the fast Xeons among the CI runners (6973P-C, 8573C), which leaves it well over half
  a second on every machine GitHub hands out. Any other runs for at least half a second.
- **One checksum line.** Both programs print exactly one line, the same for AGL and Go: a value that
  depends on all the work, so no compiler can skip it.
- **No clock, no randomness from the host.** Inputs come from a fixed generator in the program (a
  linear congruential one: `x = (x * 1103515245 + 12345) % 2147483648`), so every run does the
  same work.
- **The same algorithm.** The Go program is a plain translation: the same data structures as far
  as Go has them, no tricks AGL cannot do. The point is the ratio, not Go's best.
- **Standard library only**, in both.

`kind` is `cpu` for a program that runs and exits. `server` is a program that listens on the port
given as its argument and answers RESP PING; `run.py` drives it with `redis-benchmark`.
