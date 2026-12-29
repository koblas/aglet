# tasks: a ring of tasks, then a fan-out and fan-in

Two parts, one after the other: 100 tasks that pass a token round a ring, then one task for each
slice of a list, which all report to one collector.

## Part 1: the ring

`K = 100` tasks, numbered from 0, and `K` channels of integers, each with room for one message. Task
`i` receives from channel `i` and sends to channel `i + 1`; the last task sends to channel 0. Every
task runs concurrently with the others.

`stop = K * N`. The value 0 is put into channel 0 once, to start. Each task repeats:

- receive a value `v`;
- if `v < stop`, send `v + 1` and go on;
- if `v >= stop`, send `v` on unchanged, once, and end with the result `v`.

So the token goes round N times, and then once more to end the tasks. The last value sent is
received by no one: it stays in its channel, whose room for one message takes it.

When all K tasks have ended, `token` is the largest of their results.

## Part 2: the fan-out

Seed 42. First build a list of `100 * N` integers, each the next value of `next()` (not `r`), in
order. Split it into slices of 1,000 consecutive numbers; the last slice holds what is left (never an
empty slice).

- **Slice tasks.** One task for each slice. All may be running at once: do not cap how many are,
  and do not share a smaller number of workers between the slices. A task adds up the numbers of its
  slice and sends the sum, as one message, on a channel that all slice tasks share. It has room for
  16 messages.
- **The collector.** One more task, which runs concurrently with the slice tasks. It receives one
  message for each slice and adds them up. Its result is `total`.

## Concurrency requirements

- Use the language's real primitives: goroutines, tasks, threads or workers, with channels or the
  equivalent. Every task named here is one of its own.
- A sender blocks (or suspends) while its channel is full, a receiver while it is empty. No
  busy-waiting or sleeping.
- The tasks of part 1 are joined before part 2 starts, and those of part 2 before the program prints.

## Output

    <token> <total>

Bounds: `total < 100 * N * 2^31`. That fits a signed 64-bit integer; at the full N it is above
2^53.

## Checks

N = 1 (one slice, of 100 numbers):

    100 100018368138

N = 3:

    300 335799348878

Small N = 1234 (its last slice has 400 numbers):

    123400 132591845527044

Full N = 56000.
