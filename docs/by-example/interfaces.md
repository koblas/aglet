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

// A type parameter bounded by the interface: any one type `T` that has
// `Shape`.
fn measure<T: Shape>(shape: T) -> String {
  let area = shape.area()
  return f"area {area}, perimeter {shape.perimeter()}"
}

// The interface as a type: the list holds values of several types.
fn total_area(shapes: List<Shape>) -> Float {
  shapes.fold(0.0, fn(sum, shape) { sum + shape.area() })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let rect = Rect(width: 3.0, height: 4.0)
  io.console.print(measure(rect))?
  io.console.print(measure(Circle(2.0)))?
  let total = total_area([Shape(rect), Shape(Circle(1.0))])
  return io.console.print(f"total {total}")
}
```

```text title="agl run"
area 12.0, perimeter 14.0
area 12.56, perimeter 12.56
total 15.14
```

A value of the interface's type is written `Shape(x)`. A `Rect` is not turned
into one by itself.

```rust title="AGL, rejected"
module app

interface Shape {
  fn area(self) -> Float
}

type Rect = { side: Float }

fn Rect.area(self) -> Float {
  self.side * self.side
}

impl Shape for Rect

fn total_area(shapes: List<Shape>) -> Float {
  shapes.fold(0.0, fn(sum, shape) { sum + shape.area() })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{total_area([Rect(3.0)])}")
}
```

```text title="agl check"
src/main.agl:20:35-20:44: error[type-value-mismatch] expected `Shape`, found `Rect`: write `Shape(Rect(3.0))`
  docs: agl explain type-value-mismatch
```

Write `total_area([Shape(Rect(3.0))])`.

## Notes

- Conformance is explicit. A type with methods named `area` and
  `perimeter` has `Shape` only when an `impl Shape for` line names it.
- An interface is a type only when each method reads `self` and names
  `Self` nowhere else. Any other is `type-interface-value-forbidden`.
- `measure` is compiled once for each type it is used at. The call is
  static. A call on a `Shape` value goes through a function value.
- There is no inheritance. An interface has no fields and no default
  method bodies, and a type does not extend another type.
- In Go a type satisfies an interface by having its methods, with no
  declaration, and a variable of interface type holds any such value. AGL
  asks for the `impl` line, and for `Shape(rect)` where Go's `[]geometry`
  takes the `rect` as it is.

More: [Interfaces and generics](../language/interfaces.md).

Next: [Sum types](sum-types.md)
