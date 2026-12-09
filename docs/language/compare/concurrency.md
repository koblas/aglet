---
hide:
  - toc
---

# Concurrency

Go makes starting concurrent work easy. Rust makes sharing memory between
threads safe. AGL concentrates on what happens after the work starts. Every
task belongs to a group that waits for it, so none can leak. Deadlines and
cancellation are part of the `Io` value every effectful function takes, so
every blocking call can be stopped. Tests run on a simulated clock and a
seeded scheduler, so a concurrent test gives the same answer on every run,
with no real waiting.

The first program runs five one-second jobs with at most three at a time. It
is adapted from Go by Example's
[Worker Pools](https://gobyexample.com/worker-pools) and Rust by Example's
[map-reduce](https://doc.rust-lang.org/rust-by-example/std_misc/threads/testcase_mapreduce.html).
The second gives up on slow work after a deadline. It is adapted from Go by
Example's [Timeouts](https://gobyexample.com/timeouts).

## A bounded pool

### Go

<div class="compare-row" markdown>

```go title="Go"
func worker(jobs <-chan int, results chan<- int) {
    for j := range jobs {
        time.Sleep(time.Second)
        results <- j * 2
    }
}

func main() {
    jobs := make(chan int, 5)
    results := make(chan int, 5)
    for w := 1; w <= 3; w++ {
        go worker(jobs, results)
    }
    for j := 1; j <= 5; j++ {
        jobs <- j
    }
    close(jobs)
    for a := 1; a <= 5; a++ {
        fmt.Println(<-results)
    }
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- Goroutines and channels are cheap and easy to read.
- Bounding the pool takes three workers and nothing else.

<p class="compare-label">Costs</p>

- A bare goroutine has no owner. If `main` returns early or stops reading
  `results`, the workers leak or block, and nothing reports it.
  `sync.WaitGroup` or `errgroup` adds an owner, but only if you use it.
- Results arrive in completion order, so matching them to jobs is the
  caller's problem.
- `worker` sleeps and blocks, but its signature does not say so. Any function
  can start goroutines or do I/O.
- Cancellation is a `context.Context` that each function must accept and
  check by convention. The compiler does not require either.

</div>
</div>

### Rust

<div class="compare-row" markdown>

```rust title="Rust"
use std::{thread, time::Duration};

fn work(job: u64) -> u64 {
    thread::sleep(Duration::from_secs(1));
    job * 2
}

fn main() {
    let jobs = vec![1, 2, 3, 4, 5];
    let results: Vec<u64> = thread::scope(|s| {
        let handles: Vec<_> = jobs
            .iter()
            .map(|&j| s.spawn(move || work(j)))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect()
    });
    for (job, r) in jobs.iter().zip(results) {
        println!("job {job} -> {r}");
    }
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- `thread::scope` joins every thread before it returns. That is structured
  concurrency, with data races ruled out at compile time.
- Results come back in job order.

<p class="compare-label">Costs</p>

- This starts five threads, not three. The standard library has no
  ready-made pool, so a limit means writing three workers over a shared queue
  yourself, or using `rayon`.
- Async Rust is a second world, with its own runtime and function colors.
- A thread cannot be cancelled from outside. Stopping one early needs
  async or a flag the thread checks.
- A worker's panic comes back as an `Err` from `join`, and `unwrap` turns it
  into a new panic in the caller.

</div>
</div>

### AGL

<div class="compare-row compare-row--agl" markdown>

<div markdown>

```rust title="AGL"
module app

import std.task
import std.time

fn work(io: Io, job: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.seconds(1))?
  return Ok(job * 2)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let jobs = [1, 2, 3, 4, 5]
  let results = task.each(io, jobs, fn(t, job) { work(t, job) }, limit: 3)
  for (job, outcome) in jobs.zip(results) {
    let doubled = outcome?
    io.console.print(f"job {job} -> {doubled}")?
  }
  return Ok(())
}
```

```rust title="src/main_test.agl"
module app

import std.task

fn test_five_jobs_three_at_a_time_take_two_seconds(t: Test) {
  let results = task.each(t.io, [1, 2, 3, 4, 5], fn(g, job) { work(g, job) }, limit: 3)
  t.equal(results, want: [Ok(2), Ok(4), Ok(6), Ok(8), Ok(10)])
  t.equal(t.io.elapsed().to_ms(), want: 2000)
}
```

<!-- agl: run check -->
<!-- agl: run test -->

</div>

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- `task.each` has the limit built in and returns results in input order. Its
  tasks finish before it returns.
- `work` takes an `Io`, so its signature shows that it can block and be
  cancelled. A function with no capability parameter is pure.
- Each blocking call returns `Err(Cancelled)` once its scope is cancelled, so
  stopping work needs no extra plumbing.
- The test, in `src/main_test.agl`, runs on virtual time. It checks the
  two-second schedule exactly and finishes at once, with the same result on
  every run. `agl run` on the same program takes two real seconds.

<p class="compare-label">Costs</p>

- A closure cannot capture a capability (`closure-capability-capture-forbidden`). That is why the body is
  `fn(t, job)` and `t` is passed on.
- A task cannot be stored in a list or a field (`capability-storage-forbidden`). A fan-out whose size
  is only known at run time goes through `task.each`.
- Cancellation is cooperative. A long pure loop has to call
  `io.checkpoint()`.

</div>
</div>

## A deadline

### Go

<div class="compare-row" markdown>

```go title="Go"
c := make(chan string, 1)
go func() {
    time.Sleep(2 * time.Second)
    c <- "result"
}()
select {
case res := <-c:
    fmt.Println(res)
case <-time.After(1 * time.Second):
    fmt.Println("timeout")
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- `select` waits on several channels at once, and it is concise.

<p class="compare-label">Costs</p>

- After the timeout, the goroutine keeps running. Stopping it means passing a
  `context` and having the goroutine watch it, which nothing enforces.
- The buffer of 1 is what keeps it from blocking forever on its send.
  Without it, the goroutine leaks.

</div>
</div>

### Rust

<div class="compare-row" markdown>

```rust title="Rust"
let (tx, rx) = mpsc::channel();
thread::spawn(move || {
    thread::sleep(Duration::from_secs(2));
    let _ = tx.send("result");
});
match rx.recv_timeout(Duration::from_secs(1)) {
    Ok(res) => println!("{res}"),
    Err(_) => println!("timeout"),
}
```

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- `recv_timeout` is explicit, and the channel cannot be misused across
  threads.

<p class="compare-label">Costs</p>

- The wait times out, but the spawned thread is detached and keeps running.
- In async Rust, `tokio::time::timeout` drops the future at its next
  `.await`. Blocking calls inside it and tasks it already spawned keep going,
  and the code must be written to be safe to drop at any `.await`.

</div>
</div>

### AGL

<div class="compare-row compare-row--agl" markdown>

```rust title="AGL"
module app

import std.time

fn slow(io: Io) -> Result<String, Cancelled> {
  io.clock.sleep(time.seconds(2))?
  return Ok("result")
}

fn fetch(io: Io) -> Result<String, Cancelled> {
  match io.within(time.seconds(1), fn(inner) { slow(inner) }) {
    Finished(outcome) => outcome,
    TimedOut => Ok("timeout"),
  }
}
```

<!-- agl: run check -->

<div class="compare-notes" markdown>

<p class="compare-label">Gains</p>

- The body runs in a child scope with a deadline. At one second its `sleep`
  returns `Err(Cancelled)`, and `within` waits for it to finish. Nothing is
  left running.
- `Timed<T>` is a closed sum, so the caller must handle both `Finished` and
  `TimedOut`.

<p class="compare-label">Costs</p>

- `io.within` puts a deadline on a body, not on a channel. Waiting on several
  channels is `select`, whose arms are only `recv` and `send` calls
  (`select-arm-invalid`).
- If code ignores cancellation, the timeout waits for it to finish.

</div>
</div>
