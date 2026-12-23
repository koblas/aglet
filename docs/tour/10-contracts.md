# Contracts

A refinement type is a base type with a range: a `Percent` is an `Int` from
0 to 100. The checker accepts a value at a refinement type only where it can
prove the value is in range. `Percent.of(n)` checks a value it cannot prove
and returns an `Option<Percent>`.

A `requires` clause states what a function needs from its arguments, and an
`ensures` clause states what it promises about `result`. The checker rejects
a call it can prove breaks `requires`. A clause it cannot decide is checked
when the program runs, and a false one is a `Contract` trap: the program
stops with exit status 101.

```rust title="AGL"
module app

type Percent = Int in 0..=100

fn discounted(price: Int, pct: Percent) -> Int
  requires price >= 0
  ensures result <= price
{
  price - price * pct / 100
}

fn sale_price(price: Int; off: Int) -> String {
  match Percent.of(off) {
    Some(pct) => f"{off}% off {price} is {discounted(price, pct)}",
    None => f"{off} is not a percentage",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{discounted(200, 25)}")?
  io.console.print(sale_price(80, off: 50))?
  io.console.print(sale_price(80, off: 140))?
  return Ok(())
}
```

```text title="agl run"
150
50% off 80 is 40
140 is not a percentage
```

## Change it

Change the call on line 20 to `discounted(200, 140)` and run `agl check`:

<!-- agl: replace src/main.agl:20 `discounted(200, 25)` with `discounted(200, 140)` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:20:39-20:42: error[contract-refinement-not-proved] this value is 140
  known:    140
  needed:   0 to 100, for `pct: Percent` in `discounted`
  because:  `140` is a literal
  fix (review): check it with `Percent.of`, which returns an `Option<Percent>`
    20:39-20:42 -> "Percent.of(140)"
  fix (review): clamp it into `Percent`
    20:39-20:42 -> "140.clamp(low: 0, high: 100)"
  docs: agl explain contract-refinement-not-proved
```

The diagnostic says what the checker knew, what the parameter needed and
why. Both fixes are marked `review`, because each changes what the program
does: you write `25` again, or check the value with `Percent.of` as
`sale_price` does. A call with a negative price, `discounted(-200, 25)`, is
`contract-requires-violated`.

A record type takes an `ensures` clause too, over its fields:
[A record's `ensures`](../language/contracts.md#a-records-ensures).

The full rules are in [Contracts and refinements](../language/contracts.md).

Next: [Tasks](11-tasks.md)
