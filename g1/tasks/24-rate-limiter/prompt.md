# Rate limiter

Write `run_limited`, which processes requests one after another so that no more than
`per_second` of them start within any one second, and returns when each request started.

- Request `i` takes `costs[i]`: processing it means sleeping that long on the clock. Requests
  are processed in order, one at a time; a request never starts before the one before it has
  finished.
- The limit is a sliding window: a request may not start earlier than 1 second after the start
  of the request `per_second` places before it. (With `per_second` 2, request 2 starts no
  earlier than 1 second after request 0 started, request 3 no earlier than 1 second after
  request 1, and so on.) The first `per_second` requests are not held back by the limit.
- A request starts as soon as both rules allow. When it must wait, sleep on the clock exactly
  until it may start. Never sleep otherwise.
- Return the start of every request as an offset from the moment `run_limited` was called, read
  from the clock. That moment need not be the clock's zero.
- A failed sleep stops the work at once and its error is returned.

Example, `per_second` 2: costs `[0, 0, 400ms, 0, 0, 0]` start at `0`, `0`, `1s`, `1.4s`, `2s`,
`2.4s`. Request 2 waits for the window (1 second after request 0); request 3 waits for request 2
to finish (at 1.4s, already 1 second past request 1); request 4 waits until 1 second after
request 2, and request 5 until 1 second after request 3. The call returns at 2.4s.

The clock is handed to the function. Tests check the offsets and the total time that passed on
the clock.

## AGL

```agl
import std.time

fn run_limited(clock: Clock, costs: List<time.Duration>; per_second: Positive) -> Result<List<time.Duration>, Cancelled>
```

## Go

The `Clock` interface is in the given `world.go`. An empty result may be nil or empty.

```go
import "time"

func RunLimited(clock Clock, costs []time.Duration, perSecond int) ([]time.Duration, error)
```
