# Interfaces and generics

An interface is a named set of method signatures. A type implements one with an
explicit `impl Interface for Type`, and a type parameter is bounded by one, as
in `T: Ord`. An interface is not a type: no value has an interface's type, and
every call is resolved at compile time.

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
and cannot be overridden. The cost is that there is no value that stands for
"anything with a `name` method": a list of mixed types is a sum type, written
out.

## The form

```rust title="AGL"
module app

type Version = { major: Int, minor: Int }

type Pair<T> = { left: T, right: T }

interface Named {
  fn name(self) -> String
}

impl Named for Version {
  fn name(self) -> String { f"v{self.major}.{self.minor}" }
}

impl Ord for Version {
  fn cmp(self, other: Version) -> Ordering {
    if self.major != other.major {
      self.major.cmp(other.major)
    } else {
      self.minor.cmp(other.minor)
    }
  }
}

impl Add for Version {
  fn add(self, other: Version) -> Version {
    Version(major: self.major + other.major, minor: self.minor + other.minor)
  }
}

impl<T: Show> Show for Pair<T> {
  fn show(self) -> String { f"({self.left}, {self.right})" }
}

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
implementing type.

| Rule | Detail |
| --- | --- |
| Conformance is explicit | `impl Named for Version` gives every method `Named` declares, with the interface's signature |
| One implementation | A type implements an interface at most once. A second `impl` is `type-impl-duplicate` |
| Where an `impl` lives | In the module that defines the interface or the one that defines the type. Elsewhere is `type-impl-misplaced` |
| No `pub` on members | The interface decides visibility. `pub` there is `type-impl-pub-forbidden`, and the `safe` fix removes it |
| Not a type | `List<Named>` and `fn show(item: Named)` are `type-interface-value-forbidden` |

The third rule is why a program cannot write `impl Show for Int`: it defines
neither `Show` nor `Int`. A newtype, `type Celsius = new Int`, is a type the
module defines, and takes its own `impl`.

The prelude declares `Show`, `Ord`, `Add`, `Sub` and `Mul`. `Show` is
`fn show(self) -> String`, and it is what an `f"…"` placeholder calls. `Int`,
`Float`, `Bool` and `String` implement it. A type a program declares does
not until it has an `impl Show`, and `List`, `Map`, `Set` and tuples do not
at all: `f"{xs}"` on a list is `type-bound-not-satisfied`, and its message
names `string.debug(xs)`.

### `Self`

`Self` is a type. In an interface it stands for whichever type implements
the interface, and in an `impl` for the type the block belongs to. It appears
wherever a type does: a parameter, a result or a type argument.

```rust title="AGL"
module app

interface Joined {
  fn join(self, other: Self) -> Self
}

type Span = { low: Int, high: Int }

impl Joined for Span {
  fn join(self, other: Span) -> Span {
    Span(low: self.low.min(other.low), high: self.high.max(other.high))
  }
}

impl Span {
  fn point(at: Int) -> Self {
    Span(low: at, high: at)
  }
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

Outside an interface and an `impl`, `Self` names no type. A free function,
a type declaration, a module constant, or an `impl`'s target that writes it
is
[`name-type-unknown`](../toolchain/diagnostics/name.md#name-type-unknown),
once per item, at the first `Self`:

```rust title="AGL, rejected"
module app

fn pick(a: Self; b: Self) -> Self { b }
```

```text title="agl check"
src/main.agl:3:12-3:16: error[name-type-unknown] `Self` names a type only in an `impl` or an interface: name the type
  docs: agl explain name-type-unknown
```

Name the type, or give the function a type parameter:
`fn pick<T>(a: T; b: T) -> T`.

`Self` never names a value. Rust's `Self(…)` and `Self { … }` have no AGL
form: a value is built by the type's own name, `Span(…)`, and `Self(…)` is
`syntax-token-unexpected`. The receiver is the lower-case `self`:
[Functions](functions.md#methods-and-associated-items) covers it.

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

impl Scaled for Money {
  fn scale(self; by: Int) -> Money {
    Money(self.cents * by)
  }
}

pub fn tripled<T: Scaled>(item: T) -> T {
  item.scale(by: 3)
}
```

```text title="agl test"
ok    app.Money.Scaled.scaling_by_one_changes_nothing.law

1 test: 1 passed, 0 failed
```

An `impl` whose `scale` adds `by` where it should multiply fails this law,
and the report gives the generated value that broke it. An `impl` does not
restate or override a law: that is `type-impl-law-forbidden`.
[Tests](tests.md) covers generated values and seeds.

## Generics and bounds

Types, functions, methods, interfaces and `impl` blocks take type parameters.
Closures do not.

| Form | Meaning |
| --- | --- |
| `type Pair<T> = { left: T, right: T }` | A generic type |
| `fn largest<T: Ord>(items: List<T>)` | `T` is any type that implements `Ord` |
| `fn top<T: Ord + Show>(a: T; b: T)` | `T` implements both |
| `impl<T: Show> Show for Pair<T>` | A conditional implementation: `Pair<T>` has `Show` only where `T` does |
| `impl<T: Ord> Pair<T> { … }` | Methods that exist only where the bound holds |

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
| `<` `<=` `>` `>=` | Integers, floats, `String`, `Bytes` | `Ord`: `fn cmp(self, other: Self) -> Ordering` |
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

Write `impl Ord for Version`. The error is at the call, not inside `largest`.

### An interface used as a type

```rust title="AGL, rejected"
module app

pub interface Named {
  fn name(self) -> String
}

pub fn longest(items: List<Named>) -> Int {
  items.len()
}
```

```text title="agl check"
src/main.agl:7:28-7:33: error[type-interface-value-forbidden] `Named` is an interface, not a type: no value has an interface's type; take a type parameter bounded by it, as `T: Named`
  docs: agl explain type-interface-value-forbidden
```

Write `pub fn longest<T: Named>(items: List<T>) -> Int`. This is the habit of
a Go interface value, a Rust `dyn Trait` and a Java interface type. A list
that holds several types is a list of a sum type.

### An `impl` that leaves a method out

```rust title="AGL, rejected"
module app

pub interface Named {
  fn name(self) -> String

  fn initial(self) -> String
}

pub type Version = { major: Int, minor: Int }

impl Named for Version {
  fn name(self) -> String { f"v{self.major}.{self.minor}" }
}
```

```text title="agl check"
src/main.agl:11:6-11:11: error[type-impl-member-missing] `impl Named for Version` lacks `initial` that `Named` declares
  docs: agl explain type-impl-member-missing
```

Add `initial` to the `impl`. An interface method has no default body.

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

Write `impl Add for Money` with `fn add(self, other: Money) -> Money`.

## Coming from another language

| | AGL | Go | Rust | Java |
| --- | --- | --- | --- | --- |
| Declare | `interface Named { … }` | `type Named interface { … }` | `trait Named { … }` | `interface Named { … }` |
| Conform | `impl Named for Version` | Implicit, by method set | `impl Named for Version` | `class Version implements Named` |
| Bound | `<T: Ord + Show>` | `[T cmp.Ordered]` | `<T: Ord + Display>` | `<T extends Comparable<T>>` |
| Interface as a value | None | `var n Named` | `Box<dyn Named>` | `Named n` |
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
  [`type-impl-member-unknown`](../toolchain/diagnostics/type.md#type-impl-member-unknown), [`type-impl-duplicate`](../toolchain/diagnostics/type.md#type-impl-duplicate), [`type-impl-misplaced`](../toolchain/diagnostics/type.md#type-impl-misplaced),
  [`type-impl-pub-forbidden`](../toolchain/diagnostics/type.md#type-impl-pub-forbidden), [`type-impl-law-forbidden`](../toolchain/diagnostics/type.md#type-impl-law-forbidden),
  [`type-impl-parameter-unused`](../toolchain/diagnostics/type.md#type-impl-parameter-unused), [`type-interface-mismatch`](../toolchain/diagnostics/type.md#type-interface-mismatch),
  [`type-bound-duplicate`](../toolchain/diagnostics/type.md#type-bound-duplicate), [`type-argument-count-mismatch`](../toolchain/diagnostics/type.md#type-argument-count-mismatch),
  [`type-instantiation-unbounded`](../toolchain/diagnostics/type.md#type-instantiation-unbounded), [`type-associated-function-ambiguous`](../toolchain/diagnostics/type.md#type-associated-function-ambiguous),
  [`type-annotation-missing`](../toolchain/diagnostics/type.md#type-annotation-missing), [`call-type-argument-missing`](../toolchain/diagnostics/call.md#call-type-argument-missing),
  [`call-type-argument-mismatch`](../toolchain/diagnostics/call.md#call-type-argument-mismatch), [`call-method-ambiguous`](../toolchain/diagnostics/call.md#call-method-ambiguous) and
  [`name-interface-private`](../toolchain/diagnostics/name.md#name-interface-private).
- `agl query impls` lists the types that implement an interface, or the
  interfaces a type implements.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 6, defines interfaces, laws, generics, `Data` and the operator
  table.
- [Functions](functions.md) covers methods and inherent `impl` blocks.
  [Types](types.md) covers records, sum types and newtypes, and
  [Errors and traps](errors.md) covers interface methods on an error union.
