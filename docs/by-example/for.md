# For

`for` is the loop over a range or a collection, and `for` alone is the loop
with no end. `while` is the loop with a condition.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // `while` runs as long as its condition holds.
  var count = 1
  while count <= 3 {
    io.console.print(f"while {count}")?
    count = count + 1
  }

  // `for … in` over a range counts. `0..<3` leaves 3 out.
  for index in 0..<3 {
    io.console.print(f"range {index}")?
  }

  // `for … in` walks a list.
  for fruit in ["apple", "pear"] {
    io.console.print(fruit)?
  }

  // `enumerate` pairs each item with its position.
  for (position, fruit) in ["apple", "pear"].enumerate() {
    io.console.print(f"{position}: {fruit}")?
  }

  // `for` with nothing after it loops until a `break` or a `return`.
  for {
    io.console.print("loop")?
    break
  }

  // `continue` goes to the next pass.
  for number in 0..<6 {
    if number % 2 == 0 {
      continue
    }
    io.console.print(f"odd {number}")?
  }
  return Ok(())
}
```

```text title="agl run"
while 1
while 2
while 3
range 0
range 1
range 2
apple
pear
0: apple
1: pear
loop
odd 1
odd 3
odd 5
```

## Notes

- The C form, `for (i = 0; i < 3; i++)`, is `foreign-c-for-loop`. A loop
  that counts is written over a range.
- The loop name is a `let`. The body cannot assign to it.
- `while true { }` is `format-loop-condition-redundant`: the endless loop is
  `for { }`.
- A range states its end. `0..<3` stops before 3 and `0..=3` includes it.
  [Ranges](ranges.md) shows both.
- In Go `for` is the only loop word: `for i := 0; i < 3; i++`,
  `for i < 3`, `for { }` and `for i, v := range items`. AGL splits the
  condition form off as `while` and has no three-part form.

More: [Control flow](../language/control-flow.md).

Next: [If and else](if-else.md)
