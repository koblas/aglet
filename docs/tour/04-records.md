# Records

A record type names its fields. You build a record of two or more fields by
calling the type with every field labelled, in the order the type declares
them. A record of one field takes its value without a label. You read a field
with `.`.

You change a record by assigning to a field of a `var`. Values copy:
`var end = start` makes `end` its own record, so the assignment to `end.x`
leaves `start` as it was. AGL has no references and no pointers.
`Point(y: 5, ..start)` builds a new record with the field you write, and takes
the others from `start`.

```rust title="AGL"
module app

type Point = { x: Int, y: Int }

fn show_point(p: Point) -> String { f"({p.x}, {p.y})" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let start = Point(x: 1, y: 2)
  var end = start
  end.x = 10
  let above = Point(y: 5, ..start)
  io.console.print(f"start {show_point(start)}")?
  io.console.print(f"end {show_point(end)}")?
  io.console.print(f"above {show_point(above)}")?
  return Ok(())
}
```

```text title="agl run"
start (1, 2)
end (10, 2)
above (1, 5)
```

## Change it

Build the record without labels: change line 8 to `let start = Point(1, 2)`
and run `agl check`:

<!-- agl: replace src/main.agl:8 `Point(x: 1, y: 2)` with `Point(1, 2)` -->
<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:8:20-8:26: error[call-arguments-mismatch] this call does not match `Point(; x: Int, y: Int)`: a constructor with two or more fields takes each one by label, in declaration order, as `Point(x: …, y: …)`
  fix (safe): label the arguments
    8:21-8:21 -> "x: "
    8:24-8:24 -> "y: "
  docs: agl explain call-arguments-mismatch
```

The message shows the form the call must take: both fields come after the
`;`, so both are labelled. The fix is marked `safe`: you run `agl fix`, and
it puts `x:` and `y:` back.

The full rules are in [Types](../language/types.md).

Next: [Sum types](05-sum-types.md)
