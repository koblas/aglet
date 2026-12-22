# Worker pools

A worker pool runs many jobs with a limit on how many run at once.
`task.each` is the whole pool: one task per item, `limit` at a time, and
the results in input order.

```rust title="AGL"
module app

import std.task
import std.time

// One job: any function that takes an `Io` and an item.
fn double(io: Io, job: Int) -> Result<Int, Cancelled> {
  io.clock.sleep(time.ms(100))?
  return Ok(job * 2)
}

// `task.each` runs one task per item, at most `limit` at once, and
// returns when all have ended. The results are in input order, whichever
// task ends first.
fn run_all(io: Io, jobs: List<Int>) -> List<Result<Int, Cancelled>> {
  task.each(io, jobs, fn(t, job) { double(t, job) }, limit: 3)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let jobs = [1, 2, 3, 4, 5]
  let results = run_all(io, jobs)
  // Each job has its own `Result`: one failure does not hide the rest.
  for (job, result) in jobs.zip(results) {
    io.console.print(f"job {job} -> {result?}")?
  }
  return Ok(())
}
```

```text title="agl run"
job 1 -> 2
job 2 -> 4
job 3 -> 6
job 4 -> 8
job 5 -> 10
```

A test shows that the jobs overlap. The file sits beside `src/main.agl`:

```rust title="src/main_test.agl"
module app

import std.time

// In a test the clock is virtual, so the time is exact: five jobs of
// 100 ms, three at once, end after 200 ms.
fn test_three_jobs_run_at_once(t: Test) {
  let results = run_all(t.io, [1, 2, 3, 4, 5])
  t.equal(results.len(), want: 5)
  t.equal(t.io.elapsed(), want: time.ms(200))
}
```

```text title="agl test"
ok    app.test_three_jobs_run_at_once

1 test: 1 passed, 0 failed
```

## Notes

- `import std.task` is needed: `each` is a function of that module, not a
  method of `Io`.
- The function given to `task.each` takes the task's own `Io` first, then
  the item. It does not capture the outer `io`.
- `limit` is labelled at every call. The result is a `List` with one entry
  per item, here a `Result` each.
- A task cannot be stored in a list (`capability-storage-forbidden`), so
  spawning in a loop and joining later is not possible. `task.each` covers
  that case.
- In Go a worker pool is a `jobs` channel, a `results` channel, a fixed
  number of goroutines reading from one and writing to the other, and a
  `sync.WaitGroup`. That form gives control over each worker. AGL's
  `task.each` gives up that control and keeps the order of the results.

More: [Concurrency](../language/concurrency.md).

Next: [Time](time.md)
