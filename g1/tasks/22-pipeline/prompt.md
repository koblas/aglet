# Pipeline

Build a three-stage pipeline joined by channels: a producer, a transform stage and a collector.
Write three functions.

**`produce`** sends each of `items` on `out`, in order, then closes `out`.

**`transform`** receives numbers from `input` until `input` is closed and drained. For each
number `n` it calls `step(n)`: a result is sent on `out`, and no result drops the number. Order
is kept. When `input` is done, it closes `out`.

**`run_pipeline`** wires the stages: it makes two channels, runs `produce` and `transform` in
their own tasks, and itself collects every number that comes out of the transform stage until
that channel is closed. It returns the collected numbers in order.

Channel capacities are up to you, but `run_pipeline` must work for any number of items, so it
cannot rely on a buffer holding them all. `step` is pure. Closing is what ends each stage: a
stage that does not close its output leaves the next one waiting for ever, and a test that
does so fails.

Example: `run_pipeline([1, 2, 3, 4, 5], step)` where `step` gives `n * n` for odd `n` and nothing
for even `n` returns `[1, 9, 25]`.

## AGL

A send can fail. When one does, `produce` or `transform` stops and returns that error. Once
collecting ends, `run_pipeline` waits for both tasks and returns the first error either gave,
producer first.

```agl
import std.task

fn produce(io: Io, items: List<Int>, out: Sender<Int>) -> Result<(), task.Closed | Cancelled>

fn transform(io: Io, input: Receiver<Int>, out: Sender<Int>, step: fn(Int) -> Option<Int>) -> Result<(), task.Closed | Cancelled>

fn run_pipeline(io: Io, items: List<Int>, step: fn(Int) -> Option<Int>) -> Result<List<Int>, task.Closed | Cancelled>
```

## Go

`RunPipeline` may return an empty result as nil or empty.

```go
func Produce(items []int, out chan<- int)

func Transform(in <-chan int, out chan<- int, step func(int) (int, bool))

func RunPipeline(items []int, step func(int) (int, bool)) []int
```
