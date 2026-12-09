# Sum types

A sum type is a closed set of variants. A `Shape` is a `Circle`, a `Rect` or
a `Dot`, and nothing else. A variant may carry fields. A variant with one
field takes its value without a label, `Circle(1)`, and one with two or more
takes every label.

`match` reads a sum type: one arm per variant, and each arm binds the
variant's fields to names. The arms must cover every variant.

```rust title="AGL"
module app

type Shape =
  | Circle(radius: Int)
  | Rect(width: Int, height: Int)
  | Dot

fn area(shape: Shape) -> Int {
  match shape {
    Circle(radius) => 3 * radius * radius,
    Rect(width, height) => width * height,
    Dot => 0,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let shapes = [Circle(1), Rect(width: 3, height: 4), Dot]
  for shape in shapes {
    io.console.print(f"area {area(shape)}")?
  }
  return Ok(())
}
```

```text title="agl run"
area 3
area 12
area 0
```

## Change it

Delete line 12, the `Dot` arm, and run `agl check`:

<!-- agl: delete src/main.agl:12 -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:9:3-12:4: error[match-arms-not-exhaustive] match does not cover `Dot`
  related 6:5-6:8: variant declared here
  fix (safe): add arm Dot => todo
    12:1-12:1 -> "    Dot => todo,\n"
  docs: agl explain match-arms-not-exhaustive
```

`agl fix` adds the missing arm as `Dot => todo`. `todo` stands for code that
is not written yet and traps when the program reaches it, so you replace it
with `0`. When you add a variant to `Shape` later, this diagnostic lists
every `match` that has to change.

The full rules are in [Types](../language/types.md) and
[Match and patterns](../language/match.md).

Next: [Option and Result](06-option-result.md)
