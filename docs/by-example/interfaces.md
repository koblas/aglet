# Interfaces

An interface is a named set of method signatures. A type has the interface
when it has those methods and an `impl` line says so. A function asks for
the interface with a bound on a type parameter.

```rust title="AGL"
module app

// An interface lists method signatures.
interface Shape {
  fn area(self) -> Float

  fn perimeter(self) -> Float
}

type Rect = { width: Float, height: Float }

type Circle = { radius: Float }

// A type's methods are its own. The `impl` line below them says that they
// make it a `Shape`.
fn Rect.area(self) -> Float {
  self.width * self.height
}

fn Rect.perimeter(self) -> Float {
  2.0 * self.width + 2.0 * self.height
}

impl Shape for Rect

fn Circle.area(self) -> Float {
  3.14 * self.radius * self.radius
}

fn Circle.perimeter(self) -> Float {
  6.28 * self.radius
}

impl Shape for Circle

// An interface is not a type: no parameter is "a `Shape`". A function
// takes a type parameter bounded by it, here any `T` that has `Shape`.
fn measure<T: Shape>(shape: T) -> String {
  let area = shape.area()
  return f"area {area}, perimeter {shape.perimeter()}"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(measure(Rect(width: 3.0, height: 4.0)))?
  return io.console.print(measure(Circle(2.0)))
}
```

```text title="agl run"
area 12.0, perimeter 14.0
area 12.56, perimeter 12.56
```

An interface cannot stand where a type is expected.

```rust title="AGL, rejected"
module app

interface Shape {
  fn area(self) -> Float
}

fn total_area(shapes: List<Shape>) -> Float {
  shapes.fold(0.0, fn(sum, shape) { sum + shape.area() })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{total_area([])}")
}
```

```text title="agl check"
src/main.agl:7:28-7:33: error[type-interface-value-forbidden] `Shape` is an interface, not a type: no value has an interface's type; take a type parameter bounded by it, as `T: Shape`
  docs: agl explain type-interface-value-forbidden
```

Write `fn total_area<T: Shape>(shapes: List<T>) -> Float`. A list that
holds both rectangles and circles is a list of a
[sum type](sum-types.md).

## Notes

- Conformance is explicit. A type with methods named `area` and
  `perimeter` has `Shape` only when an `impl Shape for` line names it.
- An interface is not a type: `List<Shape>` and `fn measure(shape: Shape)`
  are `type-interface-value-forbidden`.
- `measure` is compiled once for each type it is used at. The call is
  static: no value carries its type at run time.
- There is no inheritance. An interface has no fields and no default
  method bodies, and a type does not extend another type.
- In Go a type satisfies an interface by having its methods, with no
  declaration, and a variable of interface type holds any such value. AGL
  asks for the `impl` line, and has no interface values: Go's `[]geometry`
  holding a `rect` and a `circle` is a list of a sum type in AGL.

More: [Interfaces and generics](../language/interfaces.md).

Next: [Sum types](sum-types.md)
