# Interfaces and generics

An interface is a named set of method signatures. A type implements one with
its own methods and an explicit line, `impl Interface for Type`, and a type
parameter is bounded by one, as in `T: Ord`. A call through a bound is resolved
at compile time. An interface whose methods only read their receiver is also the
type of a value, written `Named(x)`: a list of them holds values of different
types.

## The problem

In Go a type satisfies an interface by having the right methods, with no
declaration: a method added for another purpose can make a type satisfy an
interface nobody meant it to, and a value of interface type is dispatched at
run time and may be `nil`. In C++ a template is checked when it is used, so a
mistake in a generic function is reported inside its body, at a call that looks
correct. In Java, C++ and Python a type can redefine `==`, and two values that
print the same can compare unequal.

AGL makes each of these explicit. Conformance is declared. A generic function
is checked once, where it is defined, against its bounds. `==` is structural
and cannot be overridden. A value that stands for "anything with a `name`
method" is made in one visible way, `Named(x)`, and is never empty. The cost is
the wrap at each place one is made.

## The form

```rust title="AGL"
module app

type Version = { major: Int, minor: Int }

type Pair<T> = { left: T, right: T }

interface Named {
  fn name(self) -> String
}

fn Version.name(self) -> String { f"v{self.major}.{self.minor}" }

impl Named for Version

fn Version.cmp(self, other: Version) -> Ordering {
  if self.major != other.major {
    self.major.cmp(other.major)
  } else {
    self.minor.cmp(other.minor)
  }
}

impl Ord for Version

fn Version.add(self, other: Version) -> Version {
  Version(major: self.major + other.major, minor: self.minor + other.minor)
}

impl Add for Version

fn Pair<T: Show>.show(self) -> String { f"({self.left}, {self.right})" }

impl<T: Show> Show for Pair<T>

fn largest<T: Ord>(items: List<T>) -> Option<T> {
  items.fold(None, fn(best, item) {
    match best {
      None => Some(item),
      Some(b) => if item > b { Some(item) } else { Some(b) },
    }
  })
}

fn names<T: Named>(items: List<T>) -> List<String> {
  items.map(fn(item) { item.name() })
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let old = Version(major: 1, minor: 4)
  let next = Version(major: 2, minor: 0)
  let sum = old + next
  io.console.print(f"{old < next} {old == next} {sum.name()}")?
  match largest([old, next]) {
    Some(top) => io.console.print(top.name())?,
    None => io.console.print("none")?,
  }
  io.console.print(f"{Pair(left: 3, right: 4)} {names([old]).len()}")?
  io.console.print(f"{largest([3, 9, 4]).or(0)}")?
  return Ok(())
}
```

```text title="agl run"
true false v3.4
v2.0
(3, 4) 1
9
```

`largest` is written once and used at `Version` and at `Int`. Its type
argument is inferred from the list each call passes.

## Interfaces and `impl`

An interface lists method signatures. `Self` in a signature stands for the
implementing type. The type's methods are top-level functions that name it, as
in `fn Version.name(self)`, and `impl Named for Version` adds no code: it
states that they meet the interface, and the compiler checks each one.

| Rule | Detail |
| --- | --- |
| Conformance is explicit | A type whose methods happen to match does not have the interface until the `impl` line is written |
| Every method, with its signature | A method `Named` declares and `Version` lacks is `type-impl-member-missing`. One with another signature is `type-impl-signature-mismatch` |
| One method per name | A type has one method of each name, and it serves every interface that declares it. For a second behaviour under one name, declare a newtype and give it the other method |
| One implementation | A type implements an interface at most once. A second `impl` is `type-impl-duplicate` |
| Where an `impl` lives | In the module that defines the interface or the one that defines the type. Elsewhere is `type-impl-misplaced` |
| `pub` methods | Where the interface and the type are both `pub`, the methods are `pub` too. A private one is `type-impl-member-private`, and the `safe` fix adds `pub`. Where either is private, a private method is enough |
| No added contract | A method the `impl` relies on has no `requires` (`contract-impl-requires-forbidden`) and no `@deprecated` (`name-impl-deprecation-forbidden`): a caller through the interface would not see them |
| Usable as a type | When a package declares it and every method only reads `self`. [Interface values](#interface-values) has the rule. `List<Show>` is `type-interface-value-forbidden` |

A program cannot write `impl Show for Int`: it defines neither `Show` nor
`Int`. A newtype, `type Celsius = new Int`, is a type the module defines, and
takes its own methods and `impl` lines. The cost is the wrap: the newtype
starts with none of the methods of `Int`, and `.value` reaches them.

The prelude declares `Show`, `Ord`, `Add`, `Sub` and `Mul`. `Show` is `fn
show(self) -> String`, and it is what an `f"…"` placeholder calls. `Int`,
`Float`, `Bool`, `Char` and `String` implement it. A type a program declares
does not until it has a `show` method and an `impl Show` line, and `List`, `Map`, `Set`
and tuples do not at all: `f"{xs}"` on a list is `type-bound-not-satisfied`,
and its message names `string.debug(xs)`.

### `Self`

`Self` is a type. In an interface it stands for whichever type implements the
interface, and in a method, an associated function or a constant of a type,
for that type. It appears wherever a type does: a parameter, a result or a
type argument.

```rust title="AGL"
module app

interface Joined {
  fn join(self, other: Self) -> Self
}

type Span = { low: Int, high: Int }

fn Span.join(self, other: Span) -> Span {
  Span(low: self.low.min(other.low), high: self.high.max(other.high))
}

impl Joined for Span

fn Span.point(at: Int) -> Self {
  Span(low: at, high: at)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let both = Span.point(2).join(Span.point(9))
  io.console.print(f"{both.low} {both.high}")?
  return Ok(())
}
```

```text title="agl run"
2 9
```

Anywhere else `Self` names no type. A free function, a type declaration, a
module constant or an `impl` line that writes it is
[`name-type-unknown`](../toolchain/diagnostics/name.md#name-type-unknown),
once per item, at the first `Self`:

```rust title="AGL, rejected"
module app

fn pick(a: Self; b: Self) -> Self { b }
```

```text title="agl check"
src/main.agl:3:12-3:16: error[name-type-unknown] `Self` names a type only in a method, as in `fn Order.total(self)`, or in an interface: name the type
  docs: agl explain name-type-unknown
```

Name the type, or give the function a type parameter:
`fn pick<T>(a: T; b: T) -> T`.

`Self` never names a value. Rust's `Self(…)` and `Self { … }` have no AGL
form: a value is built by the type's own name, `Span(…)`, and `Self(…)` is
`syntax-token-unexpected`. The receiver is the lower-case `self`:
[Functions](functions.md#methods-and-associated-items) covers it.

## Interface values

`List<T>` with the bound `T: Handler` holds values of one type. `List<Handler>`
holds values of any types that implement `Handler`, and each is made by naming the
interface: `Handler(x)`.

```rust title="AGL"
module app

interface Handler {
  fn handle(self, path: String) -> Option<String>
}

type Fixed = { path: String, body: String }

fn Fixed.handle(self, path: String) -> Option<String> {
  if path == self.path {
    Some(self.body)
  } else {
    None
  }
}

impl Handler for Fixed

type Folder = new String

fn Folder.handle(self, path: String) -> Option<String> {
  if path.starts_with(self.value) {
    Some(f"a page under {self.value}")
  } else {
    None
  }
}

impl Handler for Folder

fn answer(handlers: List<Handler>; path: String) -> String {
  for h in handlers {
    match h.handle(path) {
      Some(body) => return body,
      None => {},
    }
  }
  return "not found"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let site = [
    Handler(Fixed(path: "/", body: "home")),
    Handler(Folder("/docs")),
  ]
  for path in ["/", "/docs/a", "/x"] {
    io.console.print(answer(site, path: path))?
  }
  return Ok(())
}
```

```text title="agl run"
home
a page under /docs
not found
```

`Handler(x)` acts as a record with one function for each method, each of which
holds a copy of `x`. The other rules follow from that.

| Rule | Detail |
| --- | --- |
| Which interfaces | One a package declares, with at least one method. Every method takes the receiver `self`, not `mut self` or `take self`, names `Self` nowhere else, and returns no second-class value. Any other is `type-interface-value-forbidden`, and the message names the method |
| Making one | `Handler(x)`, where the type of `x` implements `Handler`. There is no conversion: a `Fixed` where a `Handler` is expected is `type-value-mismatch`, and the message says what to write |
| What it holds | What a closure may capture: plain data and handles, such as a `Locked`. A resource is `resource-storage-forbidden`, and a capability is `capability-storage-forbidden` |
| What it offers | The methods of the interface, and nothing else. No operation gives `x` back |
| Not plain data | No `==`, no JSON, no `Show`, and not a channel message. A value that holds a function has the same limits |
| Not an implementation | A `Handler` does not meet the bound `T: Handler`. A function takes one or the other, and its signature says which |
| Generic interfaces | `Codec<Int>` is a type, and `Codec(x)` takes `Int` from the `impl` line of the type of `x` |

A method that does I/O takes its `Io` as a parameter, as any function does. A test
double is a type of the test file that implements the interface. It cannot change
itself, so one that records its calls keeps the record in a `Locked`.

A bound costs nothing at run time, and `Handler(x)` allocates and calls through a
function value. A bound serves when all values have one type. A sum type serves
when the set of types is known and a `match` should cover it. An interface value
serves when other code adds types.

## Laws

An interface may state laws. A law is a block that yields `Bool`, and its
parameters are generated, never passed. `agl test` checks every law against
every implementation.

```rust title="AGL"
module app

pub interface Scaled {
  fn scale(self; by: Int) -> Self

  law scaling_by_one_changes_nothing(a: Self) {
    a.scale(by: 1) == a
  }
}

pub type Money = { cents: Int }

pub fn Money.scale(self; by: Int) -> Money {
  Money(self.cents * by)
}

impl Scaled for Money

pub fn tripled<T: Scaled>(item: T) -> T {
  item.scale(by: 3)
}
```

```text title="agl test"
ok    app.Money.Scaled.scaling_by_one_changes_nothing.law

1 test: 1 passed, 0 failed
```

A `Money.scale` that adds `by` where it should multiply fails this law,
and the report gives the generated value that broke it. A type cannot restate
or override a law.
[Tests](tests.md) covers generated values and seeds.

## Generics and bounds

Types, functions, methods, interfaces and `impl` lines take type parameters.
Closures do not.

| Form | Meaning |
| --- | --- |
| `type Pair<T> = { left: T, right: T }` | A generic type |
| `fn largest<T: Ord>(items: List<T>)` | `T` is any type that implements `Ord` |
| `fn top<T: Ord + Show>(a: T; b: T)` | `T` implements both |
| `impl<T: Show> Show for Pair<T>` | A conditional implementation: `Pair<T>` has `Show` only where `T` does |
| `fn Pair<T: Show>.show(self)` | A method that exists only where the bound holds. The owner lists the type's parameters |

A method that an `impl` line relies on exists wherever the bounds of that line
hold: `impl<T> Show for Pair<T>` beside `fn Pair<T: Show>.show(self)` is
`type-impl-member-missing`.

Inside a generic body, a `T` supports only what its bounds declare. With no
bound it can be copied, stored and passed on, and nothing else: it has no
`==`, no `<` and no `Show`. A body that checks is therefore valid for every
type that meets the bounds, and a use fails only on its type arguments, never
from inside the generic body.

Type arguments are inferred from the arguments and from the type the result is
used at. They are written out, as in `none_of<Int>()`, when neither decides.
Leaving them out there is `call-type-argument-missing`. A binding with nothing
to decide its type, such as `let items = []`, is `type-annotation-missing`:
write `let items: List<Int> = []`.

Generic code is compiled once for each set of type arguments, with static
dispatch and no boxing. AGL has no macros, no reflection, no specialisation, no
default type arguments, no higher-kinded types and no associated types.

## Operators

An operator on a type a program declares is a call to an interface method.

| Operator | Built in for | Declared types through |
| --- | --- | --- |
| `==` `!=` | Every `Data` type | Not overridable |
| `<` `<=` `>` `>=` | Integers, floats, `Char`, `String`, `Bytes` | `Ord`: `fn cmp(self, other: Self) -> Ordering` |
| `+` | Integers, floats | `Add`: `fn add(self, other: Self) -> Self` |
| `-` | Integers, floats | `Sub`: `fn sub(self, other: Self) -> Self` |
| `*` | Integers, floats | `Mul`: `fn mul(self, other: Self) -> Self` |
| `/` `%`, unary `-` | Integers, floats | None |
| `&&` `\|\|` `!` | `Bool` | None |

Both operands have the same type: mixed-type arithmetic does not exist. A
price times a count is a method with a name, such as `price.times(count)`, not `*`. `String` has
no `+`: interpolation joins text. Methods of the operator interfaces are pure.

## Structural equality

`==` compares two values of one type field by field, and no type can redefine
it. In the first program `old == next` compares `major` and `minor`.

The compiler implements the marker interface `Data` for every type whose
values hold no function, handle, resource or capability, and `==` is defined
for exactly those types. Nobody implements `Data` by hand. A generic function
that compares its values asks for the bound `T: Data`. Comparing two values of
a type that holds a function is `type-data-not-satisfied`.

The cost is that an equality which ignores a field, such as a cache or a
timestamp, is a method with its own name, not `==`.

## What the compiler rejects

### A type argument that does not meet a bound

```rust title="AGL, rejected"
module app

pub type Version = { major: Int, minor: Int }

fn largest<T: Ord>(items: List<T>) -> Option<T> {
  items.fold(None, fn(best, item) {
    match best {
      None => Some(item),
      Some(b) => if item > b { Some(item) } else { Some(b) },
    }
  })
}

pub fn newest(versions: List<Version>) -> Option<Version> {
  largest(versions)
}
```

```text title="agl check"
src/main.agl:15:3-15:10: error[type-bound-not-satisfied] `Version` does not implement `Ord`, which `largest`'s parameter `T` needs: pass a type that implements `Ord`
  docs: agl explain type-bound-not-satisfied
```

Write `pub fn Version.cmp(self, other: Version) -> Ordering` and the line
`impl Ord for Version`. The error is at the call, not inside `largest`.

### An interface whose value could not be called

```rust title="AGL, rejected"
module app

pub interface Named {
  fn name(self) -> String

  fn rename(mut self, to: String)
}

pub fn longest(items: List<Named>) -> Int {
  items.len()
}
```

```text title="agl check"
src/main.agl:9:28-9:33: error[type-interface-value-forbidden] no value can have the type `Named`, an interface, because its `rename` takes `mut self`: take a type parameter bounded by it, as `T: Named`
  docs: agl explain type-interface-value-forbidden
```

Move `rename` to an interface of its own, and `Named` is a type. For a list whose
items all have one type, write `pub fn longest<T: Named>(items: List<T>) -> Int`.
A Go interface value, a Rust `Box<dyn Trait>` and a Java interface type change the
value they hold. An AGL one does not.

### A type that lacks a method of the interface

```rust title="AGL, rejected"
module app

pub interface Named {
  fn name(self) -> String

  fn initial(self) -> String
}

pub type Version = { major: Int, minor: Int }

pub fn Version.name(self) -> String { f"v{self.major}.{self.minor}" }

impl Named for Version
```

```text title="agl check"
src/main.agl:13:6-13:11: error[type-impl-member-missing] `Version` lacks `initial`, which `Named` declares: a type implements an interface with its own methods, so add `fn Version.initial`
  docs: agl explain type-impl-member-missing
```

Add `pub fn Version.initial(self) -> String`. An interface method has no
default body.

### A private method behind a `pub` interface

```rust title="AGL, rejected"
module app

pub interface Named {
  fn name(self) -> String
}

pub type Planet = { index: Int }

fn Planet.name(self) -> String { f"planet {self.index}" }

impl Named for Planet
```

```text title="agl check"
src/main.agl:11:6-11:11: error[type-impl-member-private] `Named` and `Planet` are `pub`, so `Planet.name` is part of what callers see: make `name` `pub`
  related 9:11-9:15: `name` is here
  fix (safe): make `Planet.name` `pub`
    9:1-9:1 -> "pub "
  docs: agl explain type-impl-member-private
```

`agl fix` adds the `pub`. In Rust the method of a trait `impl` takes no `pub`;
in AGL the method is the type's own, and is marked as any other item is.

### An `impl` with a block

```rust title="AGL, rejected"
module app

type Planet = { index: Int }

impl Show for Planet {
  fn show(self) -> String { f"planet {self.index}" }
}
```

```text title="agl check"
src/main.agl:5:1-5:21: error[syntax-impl-block-forbidden] an `impl` is one line with no block: its methods are top-level items that name their type, as in `fn Type.name(self)`, and `impl Interface for Type` follows them
  fix (safe): write its methods as top-level items, then the `impl` line
    5:1-6:1 -> ""
    6:6-6:6 -> "Planet."
    6:1-6:3 -> ""
    7:1-7:2 -> "\nimpl Show for Planet"
  docs: agl explain syntax-impl-block-forbidden
```

This is the habit of Rust. `agl fix` writes `fn Planet.show(self)` as a
top-level function, and `impl Show for Planet` on the line after it.

### An operator the type does not have

```rust title="AGL, rejected"
module app

pub type Money = { cents: Int }

pub fn sum(a: Money; b: Money) -> Money {
  a + b
}
```

```text title="agl check"
src/main.agl:6:3-6:8: error[type-operator-not-defined] `+` is not defined for `Money`: it needs `impl Add for Money`
  docs: agl explain type-operator-not-defined
```

Write `pub fn Money.add(self, other: Money) -> Money` and the line
`impl Add for Money`.

## Coming from another language

| | AGL | Go | Rust | Java |
| --- | --- | --- | --- | --- |
| Declare | `interface Named { … }` | `type Named interface { … }` | `trait Named { … }` | `interface Named { … }` |
| Method | `fn Version.name(self)` | `func (v Version) Name()` | `fn name(&self)` in an `impl` block | In the class |
| Conform | The line `impl Named for Version` | Implicit, by method set | `impl Named for Version { … }` | `class Version implements Named` |
| Bound | `<T: Ord + Show>` | `[T cmp.Ordered]` | `<T: Ord + Display>` | `<T extends Comparable<T>>` |
| Interface as a value | `Named(x)`, read-only | `var n Named` | `Box<dyn Named>` | `Named n` |
| Equality | Structural, fixed | `==` on comparable types | `#[derive(PartialEq)]` or a hand-written `impl` | `equals`, overridable |
| Operators | `Ord`, `Add`, `Sub`, `Mul` | Built-in only, no overloading | `std::ops` traits | None |
| Default method bodies | None | None | Yes | Yes |
| Explicit type argument | `none_of<Int>()` | `noneOf[int]()` | `none_of::<i64>()` | `this.<Integer>noneOf()` |

`class`, `this` and `extends` are `foreign-class-inheritance`: AGL has no
inheritance. [Deliberate omissions](omissions.md) lists the other borrowed
forms.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`type-bound-not-satisfied`](../toolchain/diagnostics/type.md#type-bound-not-satisfied), [`type-interface-value-forbidden`](../toolchain/diagnostics/type.md#type-interface-value-forbidden),
  [`type-impl-member-missing`](../toolchain/diagnostics/type.md#type-impl-member-missing), [`type-operator-not-defined`](../toolchain/diagnostics/type.md#type-operator-not-defined),
  [`type-data-not-satisfied`](../toolchain/diagnostics/type.md#type-data-not-satisfied), [`type-impl-signature-mismatch`](../toolchain/diagnostics/type.md#type-impl-signature-mismatch),
  [`type-impl-member-private`](../toolchain/diagnostics/type.md#type-impl-member-private), [`type-impl-duplicate`](../toolchain/diagnostics/type.md#type-impl-duplicate), [`type-impl-misplaced`](../toolchain/diagnostics/type.md#type-impl-misplaced),
  [`syntax-impl-block-forbidden`](../toolchain/diagnostics/syntax.md#syntax-impl-block-forbidden), [`contract-impl-requires-forbidden`](../toolchain/diagnostics/contract.md#contract-impl-requires-forbidden),
  [`type-impl-parameter-unused`](../toolchain/diagnostics/type.md#type-impl-parameter-unused), [`type-interface-mismatch`](../toolchain/diagnostics/type.md#type-interface-mismatch),
  [`type-bound-duplicate`](../toolchain/diagnostics/type.md#type-bound-duplicate), [`type-argument-count-mismatch`](../toolchain/diagnostics/type.md#type-argument-count-mismatch),
  [`type-instantiation-unbounded`](../toolchain/diagnostics/type.md#type-instantiation-unbounded),
  [`type-annotation-missing`](../toolchain/diagnostics/type.md#type-annotation-missing), [`call-type-argument-missing`](../toolchain/diagnostics/call.md#call-type-argument-missing),
  [`call-type-argument-mismatch`](../toolchain/diagnostics/call.md#call-type-argument-mismatch) and [`call-method-ambiguous`](../toolchain/diagnostics/call.md#call-method-ambiguous).
- `agl query impls` lists the types that implement an interface, or the
  interfaces a type implements.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 6, defines interfaces, laws, generics, `Data` and the operator
  table.
- [Functions](functions.md) covers methods, associated functions and constants of a type.
  [Types](types.md) covers records, sum types and newtypes, and
  [Errors and traps](errors.md) covers interface methods on an error union.
