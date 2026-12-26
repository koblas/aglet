# pipeline: bounded queues and a worker pool

One producer, `W = 8` workers and one collector, joined by two bounded queues of capacity 16
messages each. Seed 99.

    producer --(work queue, 16)--> 8 workers --(result queue, 16)--> collector

## Producer

The items are N successive values of `next()` (not `r`), in order. Split them into chunks of 1,000
consecutive items, numbered from 0; the last chunk holds what is left (never an empty chunk). Send
each chunk as one message: its index and its items. The producer runs concurrently with the
workers and blocks while the work queue is full; do not generate all items first.

## Worker

Take a chunk, compute `mix(v)` for each item, and send one message to the result queue: the chunk
index and the list of all its results, in item order. A worker does not reduce the results.

`mix(v)`, with `v` below 2^31 (`^` is bitwise xor, `>>` a right shift), for `k = 1, 2, .., 100`:

    v = v ^ (v >> 15)
    v = (v * 739982445) mod 2147483648
    v = v ^ (v >> 12)
    v = (v * 695872825) mod 2147483648
    v = (v + k) mod 2147483648

The products stay below 2^61. Checks: `mix(0) = 297610996`, `mix(1) = 1980149294`,
`mix(2147483647) = 240546110`. The first item is 1873839200.

## Collector

Combines results as they arrive, in any order. All totals start at 0. For a message with chunk index
`i`, `s` is the sum of its results mod P; then `chunks += 1`, `items +=` the number of results, `sum = (sum + s)
mod P`, `weighted = (weighted + (i + 1) * s) mod P`, and every result is
combined into the field `xor` with bitwise xor.

## Concurrency requirements

- Use the language's real primitives: goroutines, tasks, threads or workers, with channels or the
  equivalent. The `mix` work must be able to run on several OS threads at once; a single-threaded
  event loop does not qualify.
- Both queues are bounded at 16 messages and block (or suspend) a sender when full. If the standard
  library has no bounded queue or channel, build one from its primitives and say so in your report.
  Where workers share no memory, a scheme that allows at most 16 undelivered messages in each
  direction (credits, for example) counts.
- Shut down in order: the producer finishes, workers drain the work queue and end, the collector
  sees the end of the results. Every worker is joined before the program prints. No busy-waiting,
  sleeping, or ending by process exit with workers still running.

## Output

    pipeline chunks=<chunks> items=<items> sum=<sum> xor=<xor> weighted=<weighted>

Bounds: `(i + 1) * s` stays below 2^53 for N up to 10^9.

## Checks

N = 3:

    pipeline chunks=1 items=3 sum=283896739 xor=498945087 weighted=283896739

Small N = 12345 (its last chunk is partial):

    pipeline chunks=13 items=12345 sum=290956093 xor=2023083692 weighted=613571301

Full N = 3000000.
