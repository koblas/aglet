# Property tests

A property test states a fact that holds for every input, and
`t.forall` tries it on 100 generated values. When a value breaks the
fact, the test runner shrinks it to a smaller one before printing it.

```rust title="AGL"
module app

// Keeps `n` between `low` and `high`.
fn clamp(n: Int; low: Int, high: Int) -> Int {
  if n < low {
    low
  } else if n > high {
    high
  } else {
    n
  }
}

// The point half way between two numbers.
fn midpoint(low: Int; high: Int) -> Int {
  (low + high) / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{clamp(15, low: 0, high: 10)} {midpoint(2, high: 8)}")?
  return Ok(())
}
```

```rust title="src/main_test.agl"
module app

// `t.forall<Int>` runs its body with 100 generated values of `Int`.
// The checks are made on `each`, the first parameter of the body.
fn test_clamp_stays_in_bounds(t: Test) {
  t.forall<Int>(fn(each, n) {
    let c = clamp(n, low: 0, high: 10)
    each.check(that: c >= 0 && c <= 10, reason: "out of bounds")
  })
}

// A tuple type generates several values at once.
fn test_midpoint_lies_between(t: Test) {
  t.forall<(Int, Int)>(fn(each, (a, b)) {
    let low = a.min(b)
    let high = a.max(b)
    let mid = midpoint(low, high: high)
    each.check(that: low <= mid && mid <= high, reason: "not between")
  })
}
```

<!-- agl: exit 1 -->
```text title="agl test"
ok    app.test_clamp_stays_in_bounds
FAIL  app.test_midpoint_lies_between
      seed 0: replay with `agl test --seed 0`
      src/main.agl:16:4: trap Overflow: the result does not fit `Int`
      src/main_test.agl:14:3: t.forall: failed for (-1, -9223372036854775808) after 63 shrinks

2 tests: 1 passed, 1 failed
```

The second test found a bug that no hand-picked example showed:
`low + high` does not fit an `Int` when both are far from zero.

## Notes

- The generated values include the edges of the type, such as the
  smallest `Int`. That is where `midpoint` fails.
- The checks inside the body are made on `each`, not on `t`.
- A run is repeatable: the same seed generates the same values.
  `agl test --seed n` replays a failure, and `agl test --explore n` tries
  `n` more seeds.
- A trap inside the body fails the test, and the report gives the input
  that caused it.
- In Go this is `testing/quick`, or a fuzz test, `func FuzzXxx(f
  *testing.F)`, run with `go test -fuzz`. Go's fuzzer mutates inputs for
  as long as it is left running and keeps a corpus on disk; `t.forall`
  runs a fixed 100 values on every `agl test`.

More: [Tests](../language/tests.md).

Next: [Capabilities](capabilities.md)
