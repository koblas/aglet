# select-fan-in: many producers, one loop that selects

Eight producers, each with a channel of its own, and one collector that waits on all eight channels
at once.

    producer 0 --(channel 0, 16)--\
    producer 1 --(channel 1, 16)---+--> collector
    ...                           /
    producer 7 --(channel 7, 16)-/

## Producers

Producer `i`, for `i` in 0 .. 7, has a generator of its own with seed `1000 + i`. It sends
`floor(N * (8 + i) / 8)` messages on its own channel and then closes the channel. Each message is one
integer: the next value of `next()` (not `r`), in order. The channel holds at most 16 messages, and a
producer blocks while its channel is full. All eight run concurrently with each other and with the
collector.

## Collector

One loop in one task. Each pass waits, with the language's `select` or its equivalent, on every
channel that has not ended and on a timeout, and takes exactly one of what is ready:

- **A message `v` from producer `i`.** `messages += 1`, `xor = xor ^ v` (`^` is bitwise xor), and fold
  `v` into `h[i]`, a hash kept for that producer.
- **The end of channel `i`.** The collector stops waiting on that channel.
- **The timeout**, 10 seconds counted from the start of this wait. `timeouts += 1`, and the loop goes on.

The loop ends when all eight channels have ended. Then fold `h[0]`, `h[1]`, .. `h[7]`, in that order,
into `hash`. All counts and hashes start at 0.

The messages of one producer arrive in the order it sent them, so no total depends on scheduling.

## Concurrency requirements

- Use the language's real primitives: goroutines, tasks, threads or workers, with channels or the
  equivalent.
- The collector waits on the channels directly. Do not merge them into one channel first, and do not
  give each channel a forwarding task.
- A timeout is part of every wait. Do not drop it because it is not expected to fire.
- Every producer is joined before the program prints. No busy-waiting or sleeping.

## Output

    select-fan-in messages=<messages> xor=<xor> hash=<hash> timeouts=<timeouts>

## Checks

The first message of producer 0 is 1856145921.

N = 1:

    select-fan-in messages=8 xor=527375896 hash=640613304 timeouts=0

N = 3:

    select-fan-in messages=31 xor=1023050772 hash=846570166 timeouts=0

Small N = 1234:

    select-fan-in messages=14188 xor=371862032 hash=397996273 timeouts=0

Full N = 200000.
