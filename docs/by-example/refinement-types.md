# Refinement types

A refinement type is a base type with a range: `Int in 0..=100` holds
only those 101 values. The checker proves that a value is in range where
it can, and reports the places where it cannot.

```rust title="AGL"
module app

// A refinement type: an `Int` that holds only 0 to 100.
type Percent = Int in 0..=100

// No check is needed inside: `pct` is in range, the type says so.
fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

// `Positive` is built in: an `Int` of 1 or more. A `Positive` is never
// zero, so the division needs no guard. `Natural` is 0 or more.
fn per_item(total: Natural, count: Positive) -> Int {
  total / count
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A literal is proved in range by the checker. Nothing runs to check it.
  io.console.print(f"{discounted(250, 20)}")?
  io.console.print(f"{per_item(90, 4)}")?

  // A value from outside is not proved. `Percent.of` checks it as the
  // program runs and returns an `Option<Percent>`.
  for text in ["35", "250"] {
    let n = Int.parse(text).or(0)
    match Percent.of(n) {
      Some(pct) => io.console.print(f"{discounted(250, pct)}")?,
      None => io.console.print(f"{n} is not a percent")?,
    }
  }
  return Ok(())
}
```

```text title="agl run"
200
22
163
250 is not a percent
```

A plain `Int` is not accepted where a `Percent` is needed, and an `Int`
that may be zero is not accepted as a divisor:

```rust title="AGL, rejected"
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int {
  price - price * pct / 100
}

// `off` is any `Int`, and `count` may be zero.
pub fn unit_price(total: Int; off: Int, count: Int) -> Int {
  discounted(total, off) / count
}
```

```text title="agl check"
src/main.agl:11:21-11:24: error[contract-refinement-not-proved] `off` may lie outside 0..=100
  known:    any Int
  needed:   0 to 100, for `pct: Percent` in `discounted`
  because:  `off` is a parameter of type `Int`
  fix (review): check it with `Percent.of`, which returns an `Option<Percent>`
    11:21-11:24 -> "Percent.of(off)"
  fix (review): clamp it into `Percent`
    11:21-11:24 -> "off.clamp(low: 0, high: 100)"
  docs: agl explain contract-refinement-not-proved
src/main.agl:11:28-11:33: error[contract-divisor-zero] the divisor `count` may be zero; take it as `Positive`, or guard it, as in `if count != 0 { … }`
  known:    any Int
  needed:   `!= 0`, for a divisor
  because:  `count` is a parameter of type `Int`
  docs: agl explain contract-divisor-zero
```

Taking `off` as a `Percent` and `count` as a `Positive` moves both checks
to the callers.

## Notes

- A refined value is accepted wherever its base type is. Arithmetic on it
  gives the base type: `price * pct / 100` is an `Int`.
- A comparison narrows a name. After `if n < 0 { return 0 }`, `n` fits a
  `Natural` with no conversion.
- The checker works with intervals and runs no solver. Some correct code
  needs a guard, a `clamp` or `Percent.of` before it is accepted.
- Integer division by zero is not a trap. A divisor that may be zero is
  `contract-divisor-zero` from `agl check`.
- In Go a percentage is an `int`, and each function that needs 0 to 100
  checks its argument or trusts its caller. Dividing by zero panics at
  run time. Go has no form for a range in a type; a named type with a
  constructor function is the nearest habit.

More: [Contracts and refinements](../language/contracts.md).

Next: [Contracts](contracts.md)
