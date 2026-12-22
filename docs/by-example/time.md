# Time

A span of time is a `Duration` and a point in time is an `Instant`. The
clock is a capability, `io.clock`: reading the time and sleeping are
effects.

```rust title="AGL"
module app

import std.time

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A `Duration` is made from a number and a unit: `ns`, `us`, `ms`,
  // `seconds`, `minutes` or `hours`. A bare `Int` is never a span of time.
  let lap = time.seconds(90)
  let pit_stop = time.ms(2500)
  io.console.print(f"lap {lap}, pit stop {pit_stop}")?

  // Durations add, subtract, scale and compare.
  io.console.print(f"with a stop: {lap + pit_stop}")?
  io.console.print(f"three laps: {lap.times(3)}")?
  io.console.print(f"over a minute: {lap > time.minutes(1)}")?

  // `to_ms` and `to_seconds` give plain numbers back.
  io.console.print(f"{pit_stop.to_ms()} ms is {pit_stop.to_seconds()} s")?

  // An `Instant` is a point in time, read from the clock.
  let start = io.clock.now()
  // `sleep` waits. It can be cancelled, so it returns a `Result`.
  io.clock.sleep(time.ms(20))?
  // The span between two instants is a `Duration`.
  let spent = io.clock.now().since(start)
  io.console.print(f"slept 20 ms or more: {spent >= time.ms(20)}")?

  // Instants move by durations.
  let deadline = start.plus(time.hours(1))
  io.console.print(f"deadline is {deadline.since(start)} after start")?
  return Ok(())
}
```

```text title="agl run"
lap 90s, pit stop 2500ms
with a stop: 92500ms
three laps: 270s
over a minute: true
2500 ms is 2.5 s
slept 20 ms or more: true
deadline is 1h after start
```

## Notes

- `import std.time` is needed for the functions that make a `Duration`.
- A `Duration` has `Show`, so an f-string prints it. It prints in the
  largest unit that loses nothing: `92500ms`, not `92.5s`.
- `sleep` takes a `Duration`, never a bare number: `clock.sleep(20)` is
  `type-value-mismatch`.
- A function that only needs the time takes a `Clock`, not the whole `Io`.
- In a test the clock is virtual: a `sleep` costs no real time, and
  `testing.advance(t.io, span)` moves the clock by hand. That is why the
  program above prints comparisons and not measured times.
- In Go a `time.Duration` is an integer count of nanoseconds, written
  `90 * time.Second`, and `time.Now()` and `time.Sleep` are callable from
  any function. AGL makes a `Duration` with a function per unit and scales
  it with `times`, and both `now` and `sleep` need the `Clock`.

More: [Concurrency](../language/concurrency.md) covers deadlines and the
virtual clock.

Next: [Strings and scalars](strings-and-scalars.md)
