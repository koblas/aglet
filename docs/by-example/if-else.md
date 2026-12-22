# If and else

`if` tests a `Bool`. With an `else` it is an expression and gives a value,
which is what AGL has in place of a ternary operator.

```rust title="AGL"
module app

// An `if` with an `else` is an expression: it gives a value.
fn size(number: Int) -> String {
  if number < 0 {
    "negative"
  } else if number < 10 {
    "one digit"
  } else {
    "several digits"
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The condition has no parentheses. The braces are required.
  if 7 % 2 == 0 {
    io.console.print("7 is even")?
  } else {
    io.console.print("7 is odd")?
  }

  // An `if` used as a statement needs no `else`.
  if 8 % 4 == 0 {
    io.console.print("8 is divisible by 4")?
  }

  // `&&` and `||` join conditions.
  if 8 % 2 == 0 || 7 % 2 == 0 {
    io.console.print("either 8 or 7 is even")?
  }

  // In place of a ternary operator: an `if` on the right of a `let`.
  let count = 3
  let noun = if count == 1 { "item" } else { "items" }
  io.console.print(f"{count} {noun}")?

  for number in [-4, 9, 12] {
    io.console.print(f"{number}: {size(number)}")?
  }
  return Ok(())
}
```

```text title="agl run"
7 is odd
8 is divisible by 4
either 8 or 7 is even
3 items
-4: negative
9: one digit
12: several digits
```

## Notes

- The condition is a `Bool` and nothing else. A number or a list is not a
  condition: `if items.len() { }` is `type-value-mismatch`.
- An `if` used as a value needs an `else`, and both branches give the same
  type.
- `c ? a : b` is `foreign-ternary-operator`.
- In Go `if` is a statement, so a value chosen by a condition takes a
  variable and an assignment in each branch. Go's `if` also takes a
  statement before the condition, `if n := f(); n < 0`. AGL has no such
  form: the `let` goes on the line before.

More: [Control flow](../language/control-flow.md).

Next: [Match](match.md)
