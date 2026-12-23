# Methods

A method is a top-level function that names its type, as in
`fn Rect.area(self)`. Its first parameter is `self`, the value it is called
on.

```rust title="AGL"
module app

type Rect = { width: Int, height: Int }

// A method names its type before the dot. Its first parameter is `self`,
// the value the method is called on.
fn Rect.area(self) -> Int {
  self.width * self.height
}

fn Rect.perimeter(self) -> Int {
  2 * self.width + 2 * self.height
}

// `self` is a copy that cannot be assigned. A method that changes the
// value it is called on takes `mut self`.
fn Rect.scale(mut self, factor: Int) {
  self.width = self.width * factor
  self.height = self.height * factor
}

// A method with no `self` is called on the type: `Rect.square(3)`.
fn Rect.square(side: Int) -> Rect {
  Rect(width: side, height: side)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // A `mut self` method needs a `var`.
  var rect = Rect(width: 10, height: 5)
  io.console.print(f"area: {rect.area()}")?
  io.console.print(f"perimeter: {rect.perimeter()}")?

  rect.scale(2)
  io.console.print(f"scaled: {rect.width} by {rect.height}")?

  let tile = Rect.square(3)
  io.console.print(f"tile area: {tile.area()}")?
  return Ok(())
}
```

```text title="agl run"
area: 50
perimeter: 30
scaled: 20 by 10
tile area: 9
```

## Notes

- `self` takes no type: the name before the dot gives it.
- A method that changes its value says so with `mut self`. The call takes
  no marker, but the value must be a `var`: calling `scale` on a `let` is
  `name-binding-immutable`.
- A method sits in the module that declares the type, in any of its files.
  A type has one method of each name. A type declaration holds only data,
  never methods.
- In Go a method is also a top-level function, with its receiver before the
  method name, as in `func (r *rect) scale(factor int)`, and a pointer
  receiver is what lets the method change the struct. Go has value and pointer
  receivers; AGL has `self` and `mut self`, and no pointer in either.

More: [Functions](../language/functions.md).

Next: [Interfaces](interfaces.md)
