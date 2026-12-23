# Newtypes

`type UserId = new Int` declares a distinct type that holds one `Int`.
The checker keeps it apart from `Int` and from every other newtype over
`Int`.

```rust title="AGL"
module app

// A newtype is a distinct type that holds one value of an existing type.
type UserId = new Int

type OrderId = new Int

type Celsius = new Float

// Both ids hold an `Int`, yet neither is an `Int` nor the other id. The
// two parameters cannot be swapped by mistake at a call.
fn receipt(user: UserId, order: OrderId) -> String {
  // `.value` reads the value inside.
  f"order {order.value} for user {user.value}"
}

// A newtype has no arithmetic of its own: take the value out, compute, and
// build a new one.
fn warmer(temp: Celsius; by: Float) -> Celsius {
  Celsius(temp.value + by)
}

// A newtype belongs to this module, so it can have methods. `Int` and
// `Float` take none from here.
fn Celsius.show(self) -> String { f"{self.value} C" }

impl Show for Celsius

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  // The type's name builds one. The value takes no label.
  let user = UserId(7)
  let order = OrderId(1204)
  io.console.print(receipt(user, order))?

  // `==` compares two values of the same newtype.
  let same = user == UserId(7)
  io.console.print(f"same user: {same}")?

  let room = Celsius(19.5)
  io.console.print(f"{room} then {warmer(room, by: 2.0)}")?
  return Ok(())
}
```

```text title="agl run"
order 1204 for user 7
same user: true
19.5 C then 21.5 C
```

One newtype does not pass for another.

```rust title="AGL, rejected"
module app

type UserId = new Int

type OrderId = new Int

fn greeting(user: UserId) -> String { f"hello, user {user.value}" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let order = OrderId(1204)
  return io.console.print(greeting(order))
}
```

```text title="agl check"
src/main.agl:11:36-11:41: error[type-value-mismatch] expected `UserId`, found `OrderId`
  docs: agl explain type-value-mismatch
```

Pass a `UserId`. Nothing converts one id into the other.

## Notes

- `UserId(7)` builds a value and `.value` reads the `Int` back. There is
  no other conversion in either direction.
- A newtype does not take the operators of the type inside:
  `temp.value + by` is written out. It does not take its methods either:
  `temp.value.round()`, not `temp.round()`.
- AGL has no type alias. A newtype is what it offers in that place, and
  the cost is a `.value` wherever the value inside is needed.
- In Go `type UserID int` is also a distinct type, and passing an
  `OrderID` for it is a compile error there too. Go keeps the operators of
  `int` on the new type and lets an untyped constant such as `7` stand for
  one; AGL asks for `UserId(7)`.

More: [Types](../language/types.md).

Next: [Generics](generics.md)
