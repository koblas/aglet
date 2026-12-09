# Tests

Tests live in a file whose name ends in `_test.agl`, beside the file they
test. The test file belongs to the same module, so it sees the module's
private functions. A test is a function whose name starts with `test_` and
which takes one `Test`. `t.equal(got, want: value)` compares two values.

You keep `clamp` in `src/main.agl`:

```rust title="AGL"
module app

fn clamp(n: Int; low: Int, high: Int) -> Int {
  if n < low {
    low
  } else if n > high {
    high
  } else {
    n
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{clamp(12, low: 0, high: 10)}")?
  return Ok(())
}
```

You put its tests in `src/main_test.agl`:

<!-- agl: file src/main_test.agl -->
```rust title="AGL"
module app

fn test_clamp_keeps_a_value_in_range(t: Test) {
  t.equal(clamp(5, low: 0, high: 10), want: 5)
}

fn test_clamp_stops_at_the_bounds(t: Test) {
  t.equal(clamp(-3, low: 0, high: 10), want: 0)
  t.equal(clamp(12, low: 0, high: 10), want: 10)
}
```

`agl test` checks the package, then runs every test:

```text title="agl test"
ok    app.test_clamp_keeps_a_value_in_range
ok    app.test_clamp_stops_at_the_bounds

2 tests: 2 passed, 0 failed
```

## Change it

In the test file, change `want: 10` on line 9 to `want: 12` and run
`agl test`:

<!-- agl: replace src/main_test.agl:9 `want: 10` with `want: 12` -->
<!-- agl: exit 1 -->
```text title="agl test"
ok    app.test_clamp_keeps_a_value_in_range
FAIL  app.test_clamp_stops_at_the_bounds
      src/main_test.agl:9:3: t.equal: the values differ
          got:  10
          want: 12

2 tests: 1 passed, 1 failed
```

The failure gives the file, line and column of the check and both values,
and `agl test` exits with status 1. You change the test back: `clamp` is
right and the test was wrong.

The full rules are in [Tests](../language/tests.md).

Next: [Contracts](10-contracts.md)
