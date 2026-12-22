# Traps

A trap is a bug found while the program runs: a false `assert`, a `todo`
that was reached, or an integer result that does not fit its type. A trap
stops the program. It is not an error value, and code cannot catch its own
trap.

```rust title="AGL"
module app

// `assert` states a fact the code relies on. When it is false the
// program has a bug, and it stops: that is a trap.
fn average(total: Int; count: Int) -> Int {
  assert count > 0, "average of nothing"
  return total / count
}

// `todo` stands for code not written yet. Reaching it is a trap.
fn shipping(region: String) -> Int {
  match region {
    "home" => 5,
    _ => todo,
  }
}

// Integer arithmetic never wraps round. A result too big for `Int` traps.
fn doubled(n: Int) -> Int {
  n * 2
}

fn report(outcome: Result<Int, Trap>) -> String {
  match outcome {
    Ok(n) => f"{n}",
    Err(trap) => f"trapped: {trap.message}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `io.isolate` runs a closure as a task of its own and hands back its
  // trap as a value. It is a boundary round a task, not a `recover`.
  io.console.print(report(io.isolate(fn(inner) { shipping("abroad") })))?
  io.console.print(report(io.isolate(fn(inner) { doubled(9_000_000_000_000_000_000) })))?
  io.console.print(f"{average(10, count: 4)}")?
  // No boundary here: the trap ends the program.
  io.console.print(f"{average(0, count: args.len())}")?
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
trapped: reached `todo`
trapped: the result does not fit `Int`
2
src/main.agl:6:3: trap Assertion: average of nothing
  src/main.agl:6:3
  src/main.agl:37:23
  src/main.agl:30:1
```

## Notes

- `agl run` prints the place, the kind of trap and the message, then the
  call stack with the innermost call first. The exit status is 101.
- A trap is for a bug, and a `Result` is for a failure the caller can act
  on. Input that does not parse is an `Err`; a state the code said was
  impossible is a trap.
- An `assert` also teaches the checker. After `assert count > 0`, the
  division by `count` is accepted. Without it the division is
  `contract-divisor-zero`: dividing by zero is not a trap, because the
  program that might do it does not pass `agl check`.
- There is no `recover`. `io.isolate` is the only boundary: it runs a
  whole closure as its own task and returns `Result<T, Trap>`. The code
  that trapped does not continue.
- In Go this is `panic`, and a deferred function can call `recover` to
  carry on. Go's integers wrap round on overflow, and dividing by zero
  panics; in AGL overflow traps and the zero divisor is found by the
  checker.

More: [Errors and traps](../language/errors.md).

Next: [Resources and defer](resources-and-defer.md)
