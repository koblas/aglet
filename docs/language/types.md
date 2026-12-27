# Types

A `type` declaration makes a new type, distinct from every other: a record, a
sum type, a newtype or a refinement. There are no type aliases and there is no
`null`. A value that may be absent is an `Option`, and `==` compares any two
plain values by their structure.

## The problem

Each of these rules answers a habit that compiles elsewhere and fails later.

- **`null`.** A Go pointer may be `nil`, a Java reference may be `null`, and a
  TypeScript value may be `undefined`. The type does not say which values may
  be missing, so the check is left to memory and the failure happens at run
  time.
- **Aliases.** Go's `type UserId = int`, Rust's `type UserId = i64;` and
  TypeScript's `type UserId = number` give a second name to one type. A
  function that takes a `UserId` and an `OrderId` accepts them in either
  order.
- **Equality that someone wrote.** Java's `equals`, Python's `__eq__` and a
  hand-written `PartialEq` in Rust may compare anything. JavaScript's `===`
  on two objects compares identity, not content. A reader cannot tell what
  `a == b` does without finding the definition.
- **Open sets of cases.** A Go interface or a class hierarchy may gain a case
  that no existing `switch` handles.

## The form

```rust title="AGL"
module app

type UserId = new Int

type User = { id: UserId, name: String }

type Lookup =
  | Found(user: User)
  | Suspended(user: User, reason: String)
  | Missing

fn find(id: UserId) -> Lookup {
  match id.value {
    1 => Found(User(id: id, name: "ada")),
    2 => Suspended(user: User(id: id, name: "bob"), reason: "unpaid"),
    _ => Missing,
  }
}

fn describe(result: Lookup) -> String {
  match result {
    Found(user) => f"found {user.name}",
    Suspended(user, reason) => f"{user.name} is suspended: {reason}",
    Missing => "no such user",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for n in 1..=3 {
    io.console.print(describe(find(UserId(n))))?
  }
  let first = User(id: UserId(1), name: "ada")
  var second = first
  second.name = "grace"
  let rebuilt = User(id: UserId(1), name: "ada")
  io.console.print(f"{first.name} {second.name} {first == second} {first == rebuilt}")?
  return Ok(())
}
```

```text title="agl run"
found ada
bob is suspended: unpaid
no such user
ada grace false true
```

`UserId` is a newtype, `User` is a record and `Lookup` is a sum type. The last
line shows two more rules. Assigning `first` to `second` copies it, so the
change to `second.name` leaves `first` alone. `first == rebuilt` is `true`:
two records with equal fields are equal, wherever they were built.

## The four forms

| Form | Declaration | Built with | Read with |
| --- | --- | --- | --- |
| Record | `type User = { id: UserId, name: String }` | `User(id: id, name: "ada")` | `user.name` |
| Sum type | `type Lookup = \| Found(user: User) \| Missing` | `Found(user)`, `Missing` | `match` |
| Newtype | `type UserId = new Int` | `UserId(7)` | `id.value` |
| Refinement | `type Percent = Int in 0..=100` | A value the checker proves in range, or `Percent.of(n)` | As its base type |

A refinement is a subset of an existing type, and
[Contracts and refinements](contracts.md) gives its checking rules. The other three are
described below.

### Records

A record has named fields. Its constructor is the type's name, and every
field is labelled, in the order of the declaration. A record with one field
takes its value without a label, `Name("ada")`, and a label there is
`call-arguments-mismatch`.

A field is read with `.`. A field of a `var` is assigned with `=`; a field of
a `let` is not, as [Bindings](bindings.md) describes. A record is a value: an
assignment or a call copies it, and no two names share one mutable record.

A record type may end with an `ensures` clause over its fields, such as
`type Span = { low: Int, high: Int } ensures low <= high`. It is checked wherever
a value of the type is made or changed:
[A record's `ensures`](contracts.md#a-records-ensures) covers each place.

#### Record update

`Config(port: 8080, ..base)` builds a new record: it has the fields written,
and every other field comes from `base`.

```rust title="AGL"
module app

type Config = { host: String, port: Int, tags: List<String> }

fn show_config(c: Config) -> String { f"{c.host}:{c.port} {c.tags.len()}" }

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let base = Config(host: "localhost", port: 80, tags: ["dev"])
  let local = Config(port: 8080, ..base)
  io.console.print(f"base {show_config(base)}")?
  io.console.print(f"local {show_config(local)}")?
  return Ok(())
}
```

```text title="agl run"
base localhost:80 1
local localhost:8080 1
```

| Part | Rule |
| --- | --- |
| Written fields | One or more, each labelled, in the order of the declaration. Writing every field is [`call-update-rest-unused`](#every-field-written-in-an-update) |
| Base | Last, and any expression of the record's own type: `Pair<Int>` is no base for a `Pair<String>`. The update does not change it |
| Order | The written fields are evaluated first, then the base |
| Cost | The other fields share storage with the base. A list among them is copied when one side changes it |

Only a record type has the form. On a function, a variant or a newtype it is
`call-arguments-mismatch`, and so it is on a `resource type`, whose value has
one owner. A `pub opaque` type has it inside its own module only: elsewhere
its constructor is `name-constructor-private`.

### Sum types

A sum type is a closed set of variants. Each variant has a name and may carry
fields. A value is built by naming the variant alone, `Missing` or
`Found(user)`, never through the type: `Lookup.Missing` is
`name-member-unknown`. Because of that, a variant name is unique within its
module (`name-variant-duplicate`).

A sum type is read only by `match`, and a `match` covers every variant.
Adding a variant makes each `match` that lacks an arm for it an error, at
compile time. [Match and patterns](match.md) covers patterns and exhaustiveness.

A sum type has no integer value per variant, no way to list its variants, and
no ordering or text form until it has the method and the `impl` line for one. A sum type with one
variant is written with a leading `|` before that variant.

### Newtypes

`type UserId = new Int` is a distinct type that holds one `Int`. `UserId(7)`
builds one and `.value` reads the `Int` back. A `UserId` is not an `Int` and
not an `OrderId`: passing one for the other is `type-value-mismatch`.

This is what AGL offers in place of a type alias. An alias costs nothing to
introduce and checks nothing. A newtype checks every use, and the cost is a
`.value` wherever the number inside is needed.

A newtype is plain data, so it cannot wrap a capability: `type Key = new Net`
is `capability-storage-forbidden`, as a field of that type is. See
[Capabilities](capabilities.md#a-capability-cannot-be-stored).

## No `null`: `Option`

Every type holds only its own values. A `String` is always a string. A value
that may be absent has the type `Option<T>`, which is `Some(value)` or `None`,
and the program cannot reach the value without saying what happens for `None`.

```rust title="AGL"
module app

type User = { name: String, email: Option<String> }

fn contact(user: User) -> String {
  match user.email {
    Some(address) => address,
    None => f"{user.name} has no email",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let guest = User(name: "guest", email: None)
  let ada = User(name: "ada", email: Some("ada@example.com"))
  io.console.print(contact(guest))?
  io.console.print(contact(ada))?
  io.console.print(guest.email.or("unknown"))?
  return Ok(())
}
```

```text title="agl run"
guest has no email
ada@example.com
unknown
```

`match` handles both cases, and `.or(fallback)` supplies a value for `None`.
`guard let` and `?` are the other two ways out of an `Option`, and
[Errors and traps](errors.md) covers them. There is no `unwrap`.

## Equality

`==` and `!=` are built in, structural, and cannot be overridden. Two records
are equal when their fields are equal, two values of a sum type when they are
the same variant with equal fields, and two lists when they hold equal
elements in the same order.

Equality exists for every type that is plain data. A type that holds a
function, a `Seq`, a resource or a handle has no `==`, and comparing two of
its values is `type-data-not-satisfied`. The cost of the rule is that a type
cannot define a looser equality, such as one that ignores case: that is a
named function.

## `Bool`

`Bool` has two values, written with the reserved words `true` and `false`.
The comparison operators give one, and `&&`, `||` and `!` combine them. `if`,
`while` and `assert` take a `Bool` and nothing else.

```rust title="AGL"
module app

fn may_ship(order: String; paid: Bool, in_stock: Bool) -> Bool {
  order != "" && paid && in_stock
}

fn parity(n: Int) -> String {
  match n % 2 == 0 {
    true => "even",
    false => "odd",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let ready = may_ship("A-1", paid: true, in_stock: false)
  io.console.print(f"{ready} {!ready} {parity(7)}")?
  return Ok(())
}
```

```text title="agl run"
false true odd
```

No other value counts as true or false. In C, Python and JavaScript a
non-zero number or a non-empty list is a condition. In AGL
`if items.len() { }` is `type-value-mismatch`, and the comparison is written
out: `items.len() > 0`. A `Bool` parameter is always labelled, so that a call
reads `paid: true` and never a bare `true`:
[Functions](functions.md#positional-and-labelled-parameters) covers the rule.

## Other types

- A tuple, `(Int, String)`, has two or more elements and is taken apart by
  pattern: `let (count, label) = pair`.
- `()` is the unit type, the result of a function that returns nothing. It is
  the `()` in `Result<(), Cancelled>`.
- `Int`, `Float`, `Bool`, `Char`, `String`, `List<T>`, `Map<K, V>`, `Set<T>`,
  `Option<T>` and `Result<T, E>` need no import. [Numbers](numbers.md) covers
  `Int` and `Float`, and [Strings](strings.md) covers `Char` and `String`.

## What the compiler rejects

### A type alias

```rust title="AGL, rejected"
module app

type UserId = Int

fn first() -> UserId {
  1
}
```

```text title="agl check"
src/main.agl:3:15-3:18: error[syntax-type-alias-forbidden] a type declaration defines a new type; there are no type aliases (a one-variant sum is written `| Variant`)
  fix (review): make it a one-variant sum
    3:15-3:15 -> "| "
  docs: agl explain syntax-type-alias-forbidden
```

Write `type UserId = new Int` for a distinct type, or use `Int` itself. The
`review` fix offers a third reading, a sum type with one variant.

### `null`

```rust title="AGL, rejected"
module app

type User = { name: String, email: String }

fn guest() -> User {
  User(name: "guest", email: null)
}
```

```text title="agl check"
src/main.agl:6:30-6:34: error[foreign-null-value] there is no null: a value that may be absent is an `Option`, `None` or `Some(x)`
  docs: agl explain foreign-null-value
```

Give the field the type `Option<String>` and write `None`. `nil` and
`undefined` get the same diagnostic.

### One newtype where another is expected

```rust title="AGL, rejected"
module app

type UserId = new Int

type OrderId = new Int

fn is_owner(user: UserId; of: OrderId) -> Bool {
  user.value == of.value
}

fn check(user: UserId, order: OrderId) -> Bool {
  is_owner(order, of: user)
}
```

```text title="agl check"
src/main.agl:12:12-12:17: error[type-value-mismatch] expected `UserId`, found `OrderId`
  docs: agl explain type-value-mismatch
src/main.agl:12:23-12:27: error[type-value-mismatch] expected `OrderId`, found `UserId`
  docs: agl explain type-value-mismatch
```

Pass each argument at its own type. This is the swapped-argument mistake that
an alias lets through.

### A variant reached through its type

```rust title="AGL, rejected"
module app

type Shape =
  | Circle(radius: Int)
  | Square(side: Int)

fn unit() -> Shape {
  Shape.Circle(1)
}
```

```text title="agl check"
src/main.agl:8:9-8:15: error[name-member-unknown] a variant is not a member of its type: write `Circle`, not `Shape.Circle`
  docs: agl explain name-member-unknown
```

Name the variant alone: `Circle(1)`.

### Every field written in an update

```rust title="AGL, rejected"
module app

type Point = { x: Int, y: Int }

fn moved(p: Point) -> Point {
  Point(x: p.x + 1, y: p.y, ..p)
}
```

```text title="agl check"
src/main.agl:6:29-6:32: error[call-update-rest-unused] every field of `Point` is written, so the base gives nothing
  fix (safe): remove the base
    6:27-6:32 -> ""
  docs: agl explain call-update-rest-unused
```

Leave out the field that stays the same, `Point(x: p.x + 1, ..p)`, or remove
the base. The fix is `review` when the base is computed, because it may have an
effect, or the record is generic, because the base may decide a type argument.

## Coming from another language

| | AGL | Go | Rust | TypeScript |
| --- | --- | --- | --- | --- |
| Record | `type Point = { x: Int, y: Int }` | `type Point struct { X, Y int }` | `struct Point { x: i64, y: i64 }` | `type Point = { x: number, y: number }` |
| Build one | `Point(x: 1, y: 2)` | `Point{X: 1, Y: 2}` | `Point { x: 1, y: 2 }` | `{ x: 1, y: 2 }` |
| Copy with a change | `Point(x: 10, ..p)` | `q := p`, then `q.X = 10` | `Point { x: 10, ..p }`, which moves what it takes from `p` | `{ ...p, x: 10 }` |
| Sum type | `type Shape = \| Circle(radius: Int) \| Dot` | An interface and a type switch | `enum Shape { Circle { radius: i64 }, Dot }` | A union with a tag field |
| A variant | `Circle(1)` | `Circle{1}` | `Shape::Circle { radius: 1 }` | `{ kind: "circle", radius: 1 }` |
| Distinct wrapper | `type UserId = new Int` | `type UserId int` | `struct UserId(i64);` | A branded type |
| Alias | None | `type UserId = int` | `type UserId = i64;` | `type UserId = number` |
| Absent value | `Option<T>`: `Some(x)`, `None` | `nil`, or a second `ok` result | `Option<T>` | `T \| null`, `T \| undefined` |
| Equality | Structural, built in, fixed | `==` on comparable structs | `#[derive(PartialEq)]`, or an `impl` | `===`: identity for objects |
| Assignment | Copies the value | Copies a struct, shares a map or a slice | Moves, or copies a `Copy` type | Shares the object |

Go's `type UserId int` is also a distinct type, but an untyped constant and a
conversion `UserId(n)` both cross into it freely. `class`, `this` and
`extends` are `foreign-class-inheritance`, and `new User(…)` is
`foreign-new-operator`: a record and the methods that name it take the place
of a class, and there is no inheritance.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`syntax-type-alias-forbidden`](../toolchain/diagnostics/syntax.md#syntax-type-alias-forbidden), [`foreign-null-value`](../toolchain/diagnostics/foreign.md#foreign-null-value), [`type-value-mismatch`](../toolchain/diagnostics/type.md#type-value-mismatch),
  [`name-member-unknown`](../toolchain/diagnostics/name.md#name-member-unknown), [`name-variant-duplicate`](../toolchain/diagnostics/name.md#name-variant-duplicate), [`name-type-unknown`](../toolchain/diagnostics/name.md#name-type-unknown),
  [`name-item-duplicate`](../toolchain/diagnostics/name.md#name-item-duplicate), [`name-constructor-value-forbidden`](../toolchain/diagnostics/name.md#name-constructor-value-forbidden),
  [`name-type-value-forbidden`](../toolchain/diagnostics/name.md#name-type-value-forbidden), [`call-arguments-mismatch`](../toolchain/diagnostics/call.md#call-arguments-mismatch),
  [`call-update-rest-unused`](../toolchain/diagnostics/call.md#call-update-rest-unused),
  [`type-data-not-satisfied`](../toolchain/diagnostics/type.md#type-data-not-satisfied),
  [`type-annotation-missing`](../toolchain/diagnostics/type.md#type-annotation-missing) and [`name-prelude-redefinition-forbidden`](../toolchain/diagnostics/name.md#name-prelude-redefinition-forbidden).
- `agl query members <Type>` lists the fields, methods and interfaces of a
  type.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 4, defines every type, the four user forms, subtyping and
  equality.
- [Match and patterns](match.md) reads a sum type. [Interfaces and generics](interfaces.md) covers
  `impl`, methods and generic types. [Contracts and refinements](contracts.md) covers
  refinements. [Errors and traps](errors.md) covers `Option` and `Result`.
- Tour lessons: [Records](../tour/04-records.md) and [Sum types](../tour/05-sum-types.md).
