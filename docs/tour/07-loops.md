# Loops

`for` runs its body once for each item of a list, or once for each number in
a range. The name after `for` is bound to the item for that pass.

A range says whether it includes its end: `1..=count` includes `count`, and
`1..<count` stops before it. The body does not run when the list is empty or
the range holds no numbers.

```rust title="AGL"
module app

fn total(prices: List<Int>) -> Int {
  var sum = 0
  for price in prices {
    sum = sum + price
  }
  return sum
}

fn sum_to(count: Int) -> Int {
  var sum = 0
  for i in 1..=count {
    sum = sum + i
  }
  return sum
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"prices total {total([3, 5, 8])}")?
  io.console.print(f"1 to 4 total {sum_to(4)}")?
  return Ok(())
}
```

```text title="agl run"
prices total 16
1 to 4 total 10
```

## Change it

Change the range on line 13 to `1..count`, the form Rust and Kotlin both
have and read differently, and run `agl check`:

<!-- agl: replace src/main.agl:13 `1..=count` with `1..count` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:13:13-13:15: error[syntax-range-end-ambiguous] a range between two bounds says whether it includes its end: write `..<` to stop before the end, or `..=` to include it
  fix (safe): write `..<`
    13:13-13:15 -> "..<"
  docs: agl explain syntax-range-end-ambiguous
```

`agl fix` writes `..<`, and the program then prints `1 to 4 total 6`: the
fix chose the reading that leaves 4 out. You write `..=` by hand to include
it.

The full rules are in [Control flow](../language/control-flow.md), which also
covers `while`, and [Ranges](../language/ranges.md).

Next: [Capabilities](08-capabilities.md)
