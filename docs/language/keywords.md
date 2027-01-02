# Keywords

AGL reserves 39 words. A reserved word cannot name a binding, a parameter, a
function, a field or a module. Five more words have a meaning in one position
and are ordinary names elsewhere, and three names follow `@` as attributes.

This page is a reference: each word has what it does, where it may appear, an
example, the habit from another language that it does not serve, and the page
that covers it in full.

| Group | Words |
| --- | --- |
| [Declarations](#declarations) | [`module`](#kw-module) [`import`](#kw-import) [`as`](#kw-as) [`pub`](#kw-pub) [`opaque`](#kw-opaque) [`type`](#kw-type) [`new`](#kw-new) [`interface`](#kw-interface) [`impl`](#kw-impl) [`fn`](#kw-fn) [`foreign`](#kw-foreign) |
| [Bindings](#bindings) | [`let`](#kw-let) [`var`](#kw-var) [`mut`](#kw-mut) |
| [Control flow](#control-flow) | [`if`](#kw-if) [`else`](#kw-else) [`match`](#kw-match) [`is`](#kw-is) [`for`](#kw-for) [`in`](#kw-in) [`while`](#kw-while) [`break`](#kw-break) [`continue`](#kw-continue) [`return`](#kw-return) [`guard`](#kw-guard) |
| [Concurrency and resources](#concurrency-and-resources) | [`select`](#kw-select) [`resource`](#kw-resource) [`take`](#kw-take) [`defer`](#kw-defer) |
| [Contracts and tests](#contracts-and-tests) | [`requires`](#kw-requires) [`ensures`](#kw-ensures) [`assert`](#kw-assert) [`todo`](#kw-todo) [`law`](#kw-law) [`bench`](#kw-bench) |
| [Values](#values) | [`true`](#kw-true) [`false`](#kw-false) [`self`](#kw-self) [`Self`](#kw-Self) |
| [Contextual words](#contextual-words) | [`result`](#kw-result) [`old`](#kw-old) [`len`](#kw-len) [`matching`](#kw-matching) [`capability`](#kw-capability) |
| [Attributes](#attributes) | [`@deprecated`](#kw-deprecated) [`@noalloc`](#kw-noalloc) [`@budget`](#kw-budget) [`@notrap`](#kw-notrap) [`@trusted_pure`](#kw-trusted_pure) |

## A reserved word is not a name

```rust title="AGL, rejected"
module app

pub fn widen(n: Int) -> Int {
  let type = n
  return n
}
```

```text title="agl check"
src/main.agl:4:7-4:11: error[syntax-token-unexpected] expected a pattern, found `type`
  docs: agl explain syntax-token-unexpected
```

The parser reads `type` as the start of a declaration, in every position.
Choose another name, such as `kind`. The standard library does the same:
the `Seq` adapter that keeps the first items is `limit`, because `take` is
reserved.

## Declarations

### `module` { #kw-module }

`module` is the first line of every file and names the module the file
belongs to. The path follows the directory: `src/main.agl` of the package
`app` is `module app`, and a file in `src/geometry/` is `module app.geometry`.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print("one module, one line")?
  return Ok(())
}
```

```text title="agl run"
one module, one line
```

It is not Rust's `mod`, which declares a child module inside a file: an AGL
file never declares another module. A file without the line is
[`syntax-module-line-missing`](../toolchain/diagnostics/syntax.md#syntax-module-line-missing), and a line that disagrees with the
directory is [`name-module-line-mismatch`](../toolchain/diagnostics/name.md#name-module-line-mismatch).

In full: [Modules and packages](modules.md).

### `import` { #kw-import }

`import` brings a module into a file, after the `module` line and before
every item. The module's last segment becomes the qualifier: after
`import std.time`, its items are `time.ms` and `time.Duration`.

```rust title="AGL"
module app

import std.time

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.clock.sleep(time.ms(5))?
  io.console.print("rested")?
  return Ok(())
}
```

```text title="agl run"
rested
```

An import names a module, never an item inside one. Python's
`from time import ms` is [`foreign-from-import`](../toolchain/diagnostics/foreign.md#foreign-from-import), and `import std.time.ms`
is [`import-item-forbidden`](../toolchain/diagnostics/import.md#import-item-forbidden). An import that nothing uses is [`import-name-unused`](../toolchain/diagnostics/import.md#import-name-unused).

In full: [Modules and packages](modules.md#where-an-import-comes-from).

### `as` { #kw-as }

`as` gives an imported module another qualifier. It appears only in an
`import` line, and only where two imports of one file would bind the same
last segment.

<!-- agl: new -->
<!-- agl: file src/billing/client/name.agl
module app.billing.client

pub fn name() -> String { "billing" }
-->
<!-- agl: file src/orders/client/name.agl
module app.orders.client

pub fn name() -> String { "orders" }
-->
```rust title="AGL"
module app

import app.billing.client as billing_client
import app.orders.client

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{client.name()} owes {billing_client.name()}")?
  return Ok(())
}
```

```text title="agl run"
orders owes billing
```

`as` is not a cast. Rust's `n as i64` and TypeScript's `value as Kind` have no
AGL form: a conversion is a call, such as `n.to_int()`, and
[Numbers](numbers.md) lists them. An alias with no clash to settle is
[`import-alias-redundant`](../toolchain/diagnostics/import.md#import-alias-redundant), and its `safe` fix removes it.

In full: [Modules and packages](modules.md#aliases).

### `pub` { #kw-pub }

`pub` exports an item from its module. It stands before `type`, `fn`,
`interface` and a constant, a type's methods and constants included.
Everything else is private to the module.

```rust title="AGL"
module app

pub type Size = { width: Int, height: Int }

pub fn area(size: Size) -> Int {
  size.width * size.height
}

fn helper(size: Size) -> Int {
  size.width
}

pub fn widest(size: Size) -> Int {
  helper(size).max(size.height)
}
```

<!-- agl: run check -->

There is one level. Rust's `pub(crate)` and Java's `protected` have no AGL
form, and a record's fields are not marked one by one: the type is `pub`,
[`pub opaque`](#kw-opaque) or private. A `pub` function whose signature shows
a private type is [`name-private-type-exposed`](../toolchain/diagnostics/name.md#name-private-type-exposed). A use of a private item
from another module is [`name-member-private`](../toolchain/diagnostics/name.md#name-member-private).

In full: [Modules and packages](modules.md#pub-and-pub-opaque).

### `opaque` { #kw-opaque }

`opaque` follows `pub` on a type declaration. Other modules may name the type
and pass its values. Only the declaring module builds one, reads its fields
or changes them.

```rust title="AGL"
module app

pub opaque type Size = { width: Int, height: Int }

pub fn Size.square(side: Int) -> Size {
  Size(width: side, height: side)
}

pub fn Size.area(self) -> Int {
  self.width * self.height
}
```

<!-- agl: run check -->

It is not a per-field `private`, as in Java or Swift: every field is hidden
together, and the module offers functions such as `Size.square`. From another
module, `Size(width: 2, height: 3)` is [`name-constructor-private`](../toolchain/diagnostics/name.md#name-constructor-private) and
`size.width` is [`name-opaque-fields-private`](../toolchain/diagnostics/name.md#name-opaque-fields-private).

In full: [Modules and packages](modules.md#pub-and-pub-opaque).

### `type` { #kw-type }

`type` declares a new type at the top level of a file. What follows `=`
decides the form: a record, a sum type, a newtype or a refinement.

```rust title="AGL"
module app

type Point = { x: Int, y: Int }

type Shape =
  | Circle(radius: Int)
  | Square(side: Int)

type Percent = Int in 0..=100

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let origin = Point(x: 0, y: 0)
  let shape = Square(3)
  let half: Percent = 50
  let sides = match shape {
    Circle(_) => 0,
    Square(_) => 4,
  }
  io.console.print(f"{origin.x} {sides} {half}")?
  return Ok(())
}
```

```text title="agl run"
0 4 50
```

`type` never declares an alias. `type UserId = Int`, which is an alias in
Rust, TypeScript and Go (`type UserId = int`), is
[`syntax-type-alias-forbidden`](../toolchain/diagnostics/syntax.md#syntax-type-alias-forbidden): write [`new`](#kw-new) for a distinct type.
There is no `struct`, `enum` or `class` keyword: [`foreign-class-inheritance`](../toolchain/diagnostics/foreign.md#foreign-class-inheritance)
names `type` and `fn Type.name(self)`.

In full: [Types](types.md).

### `new` { #kw-new }

`new` appears in one place: after `=` in a type declaration, where it makes a
newtype. `type UserId = new Int` is a distinct type that holds one `Int`,
built with `UserId(7)` and read with `.value`.

```rust title="AGL"
module app

type UserId = new Int

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let id = UserId(7)
  io.console.print(f"{id.value}")?
  return Ok(())
}
```

```text title="agl run"
7
```

`new` does not build a value. `new Cart()` from Java, C# and JavaScript is
[`foreign-new-operator`](../toolchain/diagnostics/foreign.md#foreign-new-operator): a value is built by calling its constructor,
`Cart(…)`.

In full: [Types](types.md#newtypes).

### `interface` { #kw-interface }

`interface` declares a set of method signatures, and optionally
[laws](#kw-law), at the top level of a file. A type conforms only through a
line `impl Interface for Type`.

```rust title="AGL"
module app

interface Named {
  fn name(self) -> String
}

type Planet = { index: Int }

fn Planet.name(self) -> String {
  f"planet {self.index}"
}

impl Named for Planet

fn greet<T: Named>(item: T) -> String {
  f"hello, {item.name()}"
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(greet(Planet(3)))?
  return Ok(())
}
```

```text title="agl run"
hello, planet 3
```

An interface bounds a type parameter. One whose methods only read `self` is also
a type, and `Named(Planet(3))` makes a value of it, as `Box<dyn Named>` does in
Rust. Any other in the place of a type is [`type-interface-value-forbidden`](../toolchain/diagnostics/type.md#type-interface-value-forbidden).
Conformance is never inferred from method names, as it is in Go.

In full: [Interfaces and generics](interfaces.md).

### `impl` { #kw-impl }

`impl Interface for Type` states that a type has an interface. It is one line
at the top level of a file, with no body: the type's own methods, such as
`fn Celsius.show(self)`, are what the interface asks for, and the compiler
checks each one.

```rust title="AGL"
module app

type Celsius = new Int

pub fn Celsius.warmer(self; by: Int) -> Celsius {
  Celsius(self.value + by)
}

fn Celsius.show(self) -> String {
  f"{self.value} C"
}

impl Show for Celsius

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{Celsius(20).warmer(by: 2)}")?
  return Ok(())
}
```

```text title="agl run"
22 C
```

An `impl` sits in the module that defines the type or the interface, so a
program cannot write `impl Show for Int`: that is [`type-impl-misplaced`](../toolchain/diagnostics/type.md#type-impl-misplaced).
A method the interface declares and the type lacks is
[`type-impl-member-missing`](../toolchain/diagnostics/type.md#type-impl-member-missing).

It opens no block. Rust's `impl Celsius { … }` and
`impl Show for Celsius { … }` are
[`syntax-impl-block-forbidden`](../toolchain/diagnostics/syntax.md#syntax-impl-block-forbidden): each method is a top-level function that names
its type. Methods are never declared inside the type either, as they are in a
Java or Python class.

In full: [Functions](functions.md#methods-and-associated-items) and
[Interfaces and generics](interfaces.md#interfaces-and-impl).

### `fn` { #kw-fn }

`fn` declares a function at the top level, a method when a type's name stands
before the function's, as in `fn Planet.name(self)`, or a signature in an
`interface`. In an expression, `fn(n) { … }` is a function
value, and in a type, `fn(Int) -> Int` is a function type.

```rust title="AGL"
module app

fn double(n: Int) -> Int {
  n * 2
}

fn apply_twice(change: fn(Int) -> Int, n: Int) -> Int {
  change(change(n))
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let tripled = [1, 2].map(fn(n) { n * 3 })
  io.console.print(f"{apply_twice(double, 5)} {tripled.len()}")?
  return Ok(())
}
```

```text title="agl run"
20 2
```

There is one spelling. `func`, `def` and `function` are
[`foreign-function-keyword`](../toolchain/diagnostics/foreign.md#foreign-function-keyword), and an arrow lambda, `n => n * 3`, is
[`foreign-arrow-lambda`](../toolchain/diagnostics/foreign.md#foreign-arrow-lambda). A function cannot be declared inside another
function: a local function is a `let` bound to a function value.

In full: [Functions](functions.md) and
[Closures and iteration](closures.md).

### `foreign` { #kw-foreign }

`foreign` declares a binding to C: `foreign fn` binds a C function and
`foreign resource type` a C handle, each followed by `=` and the C symbol. It
is legal only in a package that the root `agl.toml` lists under
`[grants] foreign`.

<!-- agl: new -->
```toml title="agl.toml"
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[grants]
foreign = ["app"]
```

```rust title="AGL"
module app

@trusted_pure
foreign fn compress_bound(size: Int) -> Int = "ZSTD_compressBound"

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{compress_bound(10)}")?
  return Ok(())
}
```

<!-- agl: run check -->

`agl check` accepts the program. Calling a foreign function is not built
yet:

<!-- agl: exit 2 -->
```text title="agl run"
src/main.agl:7:23: not built yet in the bootstrap interpreter: foreign fn `app.compress_bound` under the real `Io` (decision AR-15)
```

`foreign` is not Rust's `unsafe` or `extern` block: there is no region of a
file where the rules are off, only declarations that a person has granted.
Without the grant, the declaration is [`foreign-grant-missing`](../toolchain/diagnostics/foreign.md#foreign-grant-missing). A symbol
that is not a C identifier is [`foreign-symbol-invalid`](../toolchain/diagnostics/foreign.md#foreign-symbol-invalid).
A `foreign fn` with no `Foreign` parameter, no foreign resource parameter and
no [`@trusted_pure`](#kw-trusted_pure) is
[`foreign-capability-missing`](../toolchain/diagnostics/foreign.md#foreign-capability-missing).

In full: [Capabilities](capabilities.md#foreign-functions).

## Bindings

### `let` { #kw-let }

`let` binds a name that never changes. It appears as a statement in a block,
and at the top level as a constant, which states its type. A constant of a
type names it, as in `let Money.zero: Money`.
The left side may be a pattern that always matches.

```rust title="AGL"
module app

let limit: Int = 3

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let (low, high) = (1, limit)
  io.console.print(f"{low} {high}")?
  return Ok(())
}
```

```text title="agl run"
1 3
```

A `let` is not reassigned. Rust's `let mut` is
[`foreign-let-mut`](../toolchain/diagnostics/foreign.md#foreign-let-mut), whose `review` fix writes [`var`](#kw-var). Assigning
to a `let` is [`name-binding-immutable`](../toolchain/diagnostics/name.md#name-binding-immutable), and binding the same name twice
in one block is [`name-shadowing-forbidden`](../toolchain/diagnostics/name.md#name-shadowing-forbidden). `let` also follows
[`guard`](#kw-guard) and [`while`](#kw-while).

In full: [Bindings](bindings.md).

### `var` { #kw-var }

`var` binds a name that may be assigned again. It appears only as a statement
in a block: there is no `var` at the top level, so a program has no mutable
global.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var total = 0
  for price in [250, 120] {
    total = total + price
  }
  io.console.print(f"{total}")?
  return Ok(())
}
```

```text title="agl run"
370
```

A `var` is not a reference: assigning one `var` to another copies the value,
as [Values and resources](resources.md#values-copy) shows. `total += price`
is [`foreign-compound-assignment`](../toolchain/diagnostics/foreign.md#foreign-compound-assignment): the assignment is written out.

In full: [Bindings](bindings.md).

### `mut` { #kw-mut }

`mut` is a parameter mode. Written before a parameter's type, it lets the
callee change the caller's variable in place, and the same word marks the
argument at every call. A receiver is `mut self`.

```rust title="AGL"
module app

fn bump(count: mut Int) {
  count = count + 1
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var count = 0
  bump(mut count)
  bump(mut count)
  io.console.print(f"{count}")?
  return Ok(())
}
```

```text title="agl run"
2
```

`mut` does not make a binding mutable: that is [`var`](#kw-var), and
`let mut` is [`foreign-let-mut`](../toolchain/diagnostics/foreign.md#foreign-let-mut). It is not a reference type either:
Rust's `&mut Int` is [`foreign-reference-pointer`](../toolchain/diagnostics/foreign.md#foreign-reference-pointer). A `mut` argument with
no marker at the call is [`call-mode-marker-mismatch`](../toolchain/diagnostics/call.md#call-mode-marker-mismatch).

In full: [Functions](functions.md#parameter-modes).

## Control flow

### `if` { #kw-if }

`if` runs a block when a `Bool` condition is true. With an `else` it is also
an expression that gives a value. The condition takes no parentheses and the
block always takes braces.

```rust title="AGL"
module app

fn size(n: Int) -> String {
  if n > 99 {
    return "large"
  } else if n > 9 {
    return "medium"
  } else {
    return "small"
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let label = if args.is_empty() { "none" } else { "some" }
  io.console.print(f"{size(42)} {label}")?
  return Ok(())
}
```

```text title="agl run"
medium none
```

The condition is a `Bool`, never a number or a list that counts as true:
`if items.len() { }` is [`type-value-mismatch`](../toolchain/diagnostics/type.md#type-value-mismatch). There is no `c ? a : b`
([`foreign-ternary-operator`](../toolchain/diagnostics/foreign.md#foreign-ternary-operator)) and no `if let`
([`foreign-if-let`](../toolchain/diagnostics/foreign.md#foreign-if-let)): [`guard let`](#kw-guard) and [`match`](#kw-match)
take a value apart.

In full: [Control flow](control-flow.md#if).

### `else` { #kw-else }

`else` introduces the other branch in three places: after an `if` block,
after the expression of a `guard let`, and as the last arm of a `select`
whose arms all have guards.

```rust title="AGL"
module app

fn sign(n: Int) -> String {
  if n < 0 { "negative" } else { "not negative" }
}

fn first_word(line: String) -> String {
  guard let Some(word) = line.split(" ").first() else {
    return ""
  }
  return word
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let word = first_word("red green")
  io.console.print(f"{sign(-4)}, {word}")?
  return Ok(())
}
```

```text title="agl run"
negative, red
```

A `for` or a `while` has no `else`, as Python's loops have. An `if` used as a
value needs its `else`, because every path gives the value. The `else` of a
`guard let` must leave the enclosing block: one that falls through is
[`match-guard-not-diverging`](../toolchain/diagnostics/match.md#match-guard-not-diverging).

In full: [Control flow](control-flow.md#if) and
[Errors and traps](errors.md#leaving-early-with-guard-let).

### `match` { #kw-match }

`match` takes a value apart by pattern and runs the first arm that matches.
It is an expression, and its arms cover every value of the type.

```rust title="AGL"
module app

type Shape =
  | Circle(radius: Int)
  | Square(side: Int)

fn area(shape: Shape) -> Int {
  match shape {
    Circle(radius) => 3 * radius * radius,
    Square(side) => side * side,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{area(Square(4))} {area(Circle(1))}")?
  return Ok(())
}
```

```text title="agl run"
16 3
```

It is not C's `switch`: nothing falls through, and `switch` and `case` are
[`foreign-switch-case`](../toolchain/diagnostics/foreign.md#foreign-switch-case). An arm has no `if` guard and no `A | B`
alternative, as Rust's arms have. Arms that leave a value out are
[`match-arms-not-exhaustive`](../toolchain/diagnostics/match.md#match-arms-not-exhaustive), whose `safe` fix adds an arm that is
[`todo`](#kw-todo).

In full: [Match and patterns](match.md).

### `is` { #kw-is }

`is` appears in a pattern. `e is Missing` matches a value of a union when it
is the member `Missing`, and binds it as `e` at that member's type.

```rust title="AGL"
module app

type Missing = { name: String }

type Locked = { owner: String }

fn open(name: String) -> Result<String, Missing | Locked> {
  if name == "draft" {
    return Err(Locked("ana"))
  }
  return Err(Missing(name))
}

fn explain(name: String) -> String {
  match open(name) {
    Ok(text) => text,
    Err(e is Missing) => f"no file named '{e.name}'",
    Err(e is Locked) => f"locked by {e.owner}",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(explain("draft"))?
  io.console.print(explain("notes"))?
  return Ok(())
}
```

```text title="agl run"
locked by ana
no file named 'notes'
```

`is` is not an operator. Python's `a is b`, Kotlin's `if (e is Missing)` and
TypeScript's type guards have no AGL form: `if e is Missing { }` is
[`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected). Identity has no meaning for values, which
compare with `==`. A union member with no `is` arm is
[`match-arms-not-exhaustive`](../toolchain/diagnostics/match.md#match-arms-not-exhaustive).

In full: [Match and patterns](match.md#patterns).

### `for` { #kw-for }

`for` is the loop that visits items: `for item in items { }` over a
collection or a `Seq`, and `for i in 0..<n { }` over a range. `for { }`, with
no header, loops until a `break` or a `return`. With no `break` that acts on
it, its type is `Never`, so it may end a function. `for` also joins an interface
to a type in `impl Named for Planet`.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var total = 0
  for price in [5, 7] {
    total = total + price
  }
  for i in 0..<3 {
    total = total + i
  }
  for {
    total = total * 2
    if total > 100 {
      break
    }
  }
  io.console.print(f"{total}")?
  return Ok(())
}
```

```text title="agl run"
120
```

There is no three-part form. C's `for (i = 0; i < n; i++)` and a call to
`range(n)` are [`foreign-c-for-loop`](../toolchain/diagnostics/foreign.md#foreign-c-for-loop). A loop over a range says whether it
includes its end: a bare `0..n` is [`syntax-range-end-ambiguous`](../toolchain/diagnostics/syntax.md#syntax-range-end-ambiguous). Rust's
`loop { }` is [`foreign-endless-loop`](../toolchain/diagnostics/foreign.md#foreign-endless-loop).

In full: [Control flow](control-flow.md#loops) and [Ranges](ranges.md).

### `in` { #kw-in }

`in` appears in two places. In a `for` header it separates the pattern from
what the loop visits. In a refinement it follows the base type and gives the
range of values the type holds.

```rust title="AGL"
module app

type Percent = Int in 0..=100

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var total = 0
  for step in [10, 20, 90] {
    total = total + step
  }
  let capped: Percent = total.clamp(low: 0, high: 100)
  io.console.print(f"{capped} {[10, 20, 90].contains(20)}")?
  return Ok(())
}
```

```text title="agl run"
100 true
```

`in` is not a membership test. Python's `n in items` is
[`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected): a collection answers with a method, such as
`items.contains(n)`. A value not proved to lie in the range of its type is
[`contract-refinement-not-proved`](../toolchain/diagnostics/contract.md#contract-refinement-not-proved).

In full: [Control flow](control-flow.md#loops) and
[Contracts and refinements](contracts.md#the-refinement-forms).

### `while` { #kw-while }

`while` repeats a block as long as a `Bool` condition holds. `while let`
repeats as long as a pattern matches, and binds what the pattern names.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var stack = [1, 2, 3]
  var total = 0
  while let Some(top) = stack.pop() {
    total = total + top
  }
  var doubled = 1
  while doubled < total {
    doubled = doubled * 2
  }
  io.console.print(f"{total} {doubled}")?
  return Ok(())
}
```

```text title="agl run"
6 8
```

There is no `do { } while`, and `while true { }` is not the endless loop: it
is [`format-loop-condition-redundant`](../toolchain/diagnostics/format.md#format-loop-condition-redundant), and its `safe` fix writes
[`for { }`](#kw-for). The condition is a `Bool`, as it is for
[`if`](#kw-if).

In full: [Control flow](control-flow.md#loops).

### `break` { #kw-break }

`break` leaves the innermost loop. With a label, `break rows`, it leaves the
loop that carries the label `rows:`.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var found = 0
  rows: for row in 1..=3 {
    for col in 1..=3 {
      if row * col == 6 {
        found = row
        break rows
      }
    }
  }
  io.console.print(f"{found}")?
  return Ok(())
}
```

```text title="agl run"
2
```

`break` carries no value, as Rust's `break value` does, and a `match` arm
needs none: nothing falls through. A `break` directly inside a `match` in a
loop names the loop, so that a reader of C does not take it for leaving the
`match`: [`syntax-loop-label-missing`](../toolchain/diagnostics/syntax.md#syntax-loop-label-missing). Outside a loop it is
[`syntax-enclosing-loop-missing`](../toolchain/diagnostics/syntax.md#syntax-enclosing-loop-missing).

In full: [Control flow](control-flow.md#break-continue-and-labels).

### `continue` { #kw-continue }

`continue` ends the current pass of the innermost loop and starts the next.
With a label it does so for the labelled loop.

```rust title="AGL"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var odd_total = 0
  for n in 1..=6 {
    if n % 2 == 0 {
      continue
    }
    odd_total = odd_total + n
  }
  io.console.print(f"{odd_total}")?
  return Ok(())
}
```

```text title="agl run"
9
```

A closure body is not a loop body: `continue` inside `items.each(fn(n) { … })`
does not skip an item, as `return` does in a JavaScript `forEach` callback. It
is [`syntax-enclosing-loop-missing`](../toolchain/diagnostics/syntax.md#syntax-enclosing-loop-missing). A label that names no enclosing loop
is [`syntax-jump-label-unknown`](../toolchain/diagnostics/syntax.md#syntax-jump-label-unknown).

In full: [Control flow](control-flow.md#break-continue-and-labels).

### `return` { #kw-return }

`return` leaves the function with a value, or with nothing in a function that
returns `()`. A body that is one expression needs none: the expression is the
result.

```rust title="AGL"
module app

fn double(n: Int) -> Int {
  n * 2
}

fn clamp_low(n: Int) -> Int {
  if n < 0 {
    return 0
  }
  return n
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{double(4)} {clamp_low(-3)}")?
  return Ok(())
}
```

```text title="agl run"
8 0
```

A body with statements does not end in a bare final expression, as a Rust
body does: that is [`call-return-missing`](../toolchain/diagnostics/call.md#call-return-missing), and its `safe` fix writes
`return`. The opposite, a body that is only `return e`, is
[`format-return-redundant`](../toolchain/diagnostics/format.md#format-return-redundant). In a closure, `return` leaves the closure.

In full: [Functions](functions.md#returning-a-value).

### `guard` { #kw-guard }

`guard` is always followed by `let`. `guard let Some(word) = value else { … }`
binds `word` for the rest of the block when the value is a `Some` or an `Ok`,
and runs the `else` block, which must leave, when it is not.

```rust title="AGL"
module app

fn first_word(line: String) -> String {
  guard let Some(word) = line.split(" ").first() else {
    return "nothing"
  }
  return word
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(first_word("red green"))?
  return Ok(())
}
```

```text title="agl run"
red
```

It is not Swift's `guard condition else { }`: a plain condition is tested
with `if`, and `guard n > 0 else { }` is [`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected). It is
not a `match` guard either, which AGL does not have. An `else` block that can
fall through is [`match-guard-not-diverging`](../toolchain/diagnostics/match.md#match-guard-not-diverging), and a pattern that is
not `Some(…)` or `Ok(…)` is [`match-guard-pattern-invalid`](../toolchain/diagnostics/match.md#match-guard-pattern-invalid).

In full: [Errors and traps](errors.md#leaving-early-with-guard-let).

## Concurrency and resources

### `select` { #kw-select }

`select` waits on several channel operations and makes exactly one of them:
the first that can complete. It is an expression, and each arm ends in a call
to `recv` or `send`.

```rust title="AGL"
module app

import std.task
import std.time

fn next_or_idle(io: Io, inbox: Receiver<String>) -> Result<String, Cancelled> {
  select {
    word = inbox.recv(io) => word.or("closed"),
    _ = io.clock.after(time.ms(20)).recv(io) => "idle",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let (tx, rx) = task.channel<String>(io, capacity: 1)
  io.console.print(next_or_idle(io, rx)?)?
  tx.send(io, "ready")?
  io.console.print(next_or_idle(io, rx)?)?
  return Ok(())
}
```

```text title="agl run"
idle
ready
```

There is no `default` arm, as Go's `select` has: it would turn the wait into
a poll, and a timeout is an arm on a timer channel. An arm that is not a channel operation is
[`select-arm-invalid`](../toolchain/diagnostics/select.md#select-arm-invalid), and a `select` whose arms are all guarded and that
has no `else` is [`select-else-missing`](../toolchain/diagnostics/select.md#select-else-missing).

In full: [Concurrency](concurrency.md#select).

### `resource` { #kw-resource }

`resource` stands before `type` and makes the type linear: each value has one
owner and is finished, given away or lent, never copied. A `requires` clause
on the declaration names the methods that finish a value.

```rust title="AGL"
module app

import std.fs
import std.stream

resource type Journal requires close = { out: stream.Writer<fs.File> }

fn Journal.close(take self) -> Result<(), stream.Error | Cancelled> {
  self.out.finish()?
  return Ok(())
}

pub fn write_end(files: Fs, path: String) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let journal = Journal(files.create(path)?)
  journal.out.write_string("end\n")?
  return journal.close()
}
```

<!-- agl: run check -->

A resource has no destructor that the program writes, as C++ and Rust's
`Drop` have: a path that forgets to finish one does not compile
([`resource-value-not-finished`](../toolchain/diagnostics/resource.md#resource-value-not-finished)). A resource in a list, a `var` or an
ordinary record is [`resource-storage-forbidden`](../toolchain/diagnostics/resource.md#resource-storage-forbidden).

In full: [Values and resources](resources.md#declaring-a-resource-type).

### `take` { #kw-take }

`take` is a parameter mode for resources and tasks. Written before a
parameter's type, it gives the callee ownership, and the same word marks the
argument at the call. After the call the caller's name is dead. A method that
finishes its receiver takes `take self`.

```rust title="AGL"
module app

import std.fs
import std.stream

fn seal(out: take stream.Writer<fs.File>) -> Result<(), stream.Error | Cancelled> {
  out.write_string("end\n")?
  out.finish()?
  return Ok(())
}

pub fn write_end(files: Fs, path: String) -> Result<(), fs.Error | stream.Error | Cancelled> {
  let out = files.create(path)?
  return seal(take out)
}
```

<!-- agl: run check -->

`take` is not Rust's move of an ordinary value: plain data is copied, so
`take` on a `List<Int>` is [`resource-take-target-invalid`](../toolchain/diagnostics/resource.md#resource-take-target-invalid), and its
`review` fix removes the word. It is not a method that keeps the first items
of a sequence either: that adapter is `limit`. A use after the value was
given away is [`resource-value-consumed`](../toolchain/diagnostics/resource.md#resource-value-consumed).

In full: [Values and resources](resources.md#finished-given-away-or-lent).

### `defer` { #kw-defer }

`defer` takes one call and runs it when the enclosing block exits normally:
at its end, or by `return`, `break` or `continue`. Deferred calls run in
reverse order. It states a resource's finishing call on the line after the
resource is acquired.

```rust title="AGL"
module app

fn note(out: Console, text: String) -> Result<(), Cancelled> {
  out.print(text)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  defer note(io.console, "last")?
  defer note(io.console, "second")?
  io.console.print("first")?
  return Ok(())
}
```

```text title="agl run"
first
second
last
```

It differs from Go's `defer` in three ways. It belongs to the block, not the
function. It does not run when the block is left through `?`, a trap or
cancellation: the resource's abandon action runs then. With a trailing `?`,
an error from the deferred call becomes the function's result, where Go
drops the result of a deferred `Close`. Anything but one call is
[`resource-defer-target-invalid`](../toolchain/diagnostics/resource.md#resource-defer-target-invalid).

In full: [Values and resources](resources.md#defer).

## Contracts and tests

### `requires` { #kw-requires }

`requires` states what a function needs from its caller: a pure `Bool`
expression over the parameters, written between the signature and the body.
On a `resource type` the same word names the finishing methods, as
[`resource`](#kw-resource) shows.

```rust title="AGL, rejected"
module app

fn withdraw(balance: Int; amount: Int) -> Int
  requires amount <= balance
{
  balance - amount
}

pub fn overdraw() -> Int {
  withdraw(10, amount: 40)
}
```

```text title="agl check"
src/main.agl:10:3-10:27: error[contract-requires-violated] this call makes `requires amount <= balance` of `withdraw` false: `balance` is 10 and `amount` is 40 here; guard the call, or pass a value the clause allows
  known:    `10` is 10
            `40` is 40
  needed:   `amount <= balance`, for the `requires` of `withdraw`
  because:  `10` is a literal
            `40` is a literal
  docs: agl explain contract-requires-violated
```

A `requires` clause is not an `assert` at the top of the body: it is part of
the signature, the checker proves it at each call where interval arithmetic
can, and `agl api` prints it. A clause not proved is checked as the program
runs, and a false one is a `Contract` trap.

In full: [Contracts and refinements](contracts.md#requires-and-ensures).

### `ensures` { #kw-ensures }

`ensures` states what a function promises on return: a pure `Bool`
expression over the parameters, [`result`](#kw-result) and
[`old(expr)`](#kw-old), written after any `requires` clauses.

```rust title="AGL"
module app

fn withdraw(balance: Int; amount: Int) -> Int
  requires amount <= balance
  ensures result == old(balance) - amount
{
  balance - amount
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{withdraw(100, amount: 30)}")?
  return Ok(())
}
```

```text title="agl run"
70
```

It is not a test: it holds for every call, not for the inputs a test chose.
An `ensures` clause that is false when the function returns is a `Contract`
trap. After the fields of a record type, `ensures` states what every value of
the type satisfies ([A record's `ensures`](contracts.md#a-records-ensures)).
A method that an `impl` line relies on has no `requires`: a caller through
the interface could not see it. One that has it is
[`contract-impl-requires-forbidden`](../toolchain/diagnostics/contract.md#contract-impl-requires-forbidden).

In full: [Contracts and refinements](contracts.md#requires-and-ensures).

### `assert` { #kw-assert }

`assert` is a statement that takes a `Bool` condition and a message. A false
condition is an `Assertion` trap: the task ends and the report gives the
message and the call stack.

```rust title="AGL"
module app

fn half(n: Int) -> Int {
  assert n % 2 == 0, "n is even"
  return n / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{half(8)}")?
  io.console.print(f"{half(7)}")?
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
4
src/main.agl:4:3: trap Assertion: n is even
  src/main.agl:4:3
  src/main.agl:10:23
  src/main.agl:8:1
```

After it, the checker takes the condition as true for the rest of the block:
`assert n >= 0, "…"` lets `n` be passed as a `Natural`
([the interval rules](contracts.md#the-interval-rules)).

The message is required, and `assert` is never compiled out, as C's `assert`
is under `NDEBUG` and Python's under `-O`. It is not how a test compares
values: a test calls `t.equal`, which reports both values and goes on. An
`assert` states what the code believes cannot happen. Input that may be wrong
is a `Result`.

In full: [Errors and traps](errors.md#traps) and [Tests](tests.md).

### `todo` { #kw-todo }

`todo` is an expression that stands for code not written yet. It has type
`Never`, so it type-checks anywhere a value is expected, and reaching it is a
`Todo` trap.

```rust title="AGL"
module app

type Shape =
  | Circle(radius: Int)
  | Square(side: Int)

fn area(shape: Shape) -> Int {
  match shape {
    Square(side) => side * side,
    Circle(_) => todo,
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{area(Square(3))}")?
  io.console.print(f"{area(Circle(1))}")?
  return Ok(())
}
```

<!-- agl: exit 101 -->
```text title="agl run"
9
src/main.agl:10:18: trap Todo: reached `todo`
  src/main.agl:10:18
  src/main.agl:16:23
  src/main.agl:14:1
```

It is a word, not a call or a macro: Rust's `todo!()` is
[`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected), `unimplemented!()` is
[`foreign-print-call`](../toolchain/diagnostics/foreign.md#foreign-print-call), and Python's `pass` and
`...` have no AGL form. It is not a `// TODO` comment either: the compiler
knows where each one is. `agl fix` writes `todo` in the arms it adds for
[`match-arms-not-exhaustive`](../toolchain/diagnostics/match.md#match-arms-not-exhaustive).

`agl build --release` rejects every `todo` left in the package, reached or not,
one in a test or a doc-comment example included:

<!-- agl: exit 1 -->
```text title="agl build --release"
src/main.agl:10:18-10:22: error[call-release-todo-forbidden] `agl build --release` rejects a `todo`; write the code it stands for
  docs: agl explain call-release-todo-forbidden
```

In full: [Errors and traps](errors.md#todo).

### `law` { #kw-law }

`law` declares a property inside an `interface`: a named block that yields
`Bool`. Its parameters are generated, never passed, and `agl test` checks the
law against every type that an `impl` line gives the interface.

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
```

```text title="agl test"
ok    app.Money.Scaled.scaling_by_one_changes_nothing.law

1 test: 1 passed, 0 failed
```

A law is not a default method, as a Rust trait or a Java interface may carry:
nothing calls it, and a type cannot restate or override it. It is not a
comment that states an expectation, as the laws of Haskell's type classes are:
it runs.

In full: [Interfaces and generics](interfaces.md#laws).

### `bench` { #kw-bench }

`bench` declares a named block to be measured against limits. It appears at
the top level of a file under `spec/`, with a `@budget` attribute on the line
above.

```rust title="AGL"
module app

pub fn sum_below(n: Int) -> Int {
  var total = 0
  for i in 0..<n {
    total = total + i
  }
  return total
}
```

<!-- agl: file spec/perf.spec.agl -->
```rust title="AGL"
module app.spec

import app
import std.time

@budget(time: time.ms(5), allocs: 0)
bench "sum below" {
  let _ = app.sum_below(1000)
}
```

```text title="agl test"
0 tests: 0 passed, 0 failed
```

A bench is not a test: `agl test` does not run it. Measuring one is not built
yet. `agl bench` is not in the binary, so a bench and its `@budget` are
checked and never run. A bench outside `spec/` is [`test-bench-misplaced`](../toolchain/diagnostics/test.md#test-bench-misplaced),
and one with no `@budget` is [`call-attribute-arguments-mismatch`](../toolchain/diagnostics/call.md#call-attribute-arguments-mismatch). It is
not a function named `BenchmarkSum`, as in Go, or one marked `#[bench]`, as
in Rust.

In full: [Tests](tests.md#benches).

## Values

### `true` { #kw-true }

`true` is one of the two values of `Bool`. It is a literal in an expression
and in a pattern.

```rust title="AGL"
module app

fn may_ship(order: String; paid: Bool, in_stock: Bool) -> Bool {
  order != "" && paid && in_stock
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let ready = may_ship("A-1", paid: true, in_stock: true)
  io.console.print(f"{ready} {!ready}")?
  return Ok(())
}
```

```text title="agl run"
true false
```

No other value counts as true. A non-zero number, a non-empty string and a
non-empty list are not conditions, as they are in C, Python and JavaScript:
`if items.len() { }` is [`type-value-mismatch`](../toolchain/diagnostics/type.md#type-value-mismatch). A `Bool` argument is
always labelled, so a call never reads `render(page, true)`:
[`call-bool-label-missing`](../toolchain/diagnostics/call.md#call-bool-label-missing).

In full: [Types](types.md#bool).

### `false` { #kw-false }

`false` is the other value of `Bool`. A `match` on a `Bool` is exhaustive
when `true` and `false` each have an arm.

```rust title="AGL"
module app

fn parity(n: Int) -> String {
  match n % 2 == 0 {
    true => "even",
    false => "odd",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{parity(7)} {1 > 2}")?
  return Ok(())
}
```

```text title="agl run"
odd false
```

Nothing else counts as false: there is no `null`, `nil`, `0` or empty string
that a condition treats as false. An absent value is `None`, of type
`Option<T>`, and is tested by pattern. `null` and `nil` are
[`foreign-null-value`](../toolchain/diagnostics/foreign.md#foreign-null-value).

In full: [Types](types.md#bool) and [Match and patterns](match.md#exhaustiveness).

### `self` { #kw-self }

`self` is the receiver of a method: the first parameter of a function that
names its type or stands in an `interface`, written `self`, `mut self` or
`take self`. In the body it is the value the method was called on.

```rust title="AGL"
module app

type Counter = { count: Int }

fn Counter.doubled(self) -> Int {
  self.count * 2
}

fn Counter.bump(mut self) {
  self.count = self.count + 1
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var visits = Counter(1)
  visits.bump()
  io.console.print(f"{visits.doubled()}")?
  return Ok(())
}
```

```text title="agl run"
4
```

`self` takes no type and no `&`: Rust's `&self` and `&mut self` are `self`
and `mut self`. It is always written, never implied, and `this` is
[`foreign-class-inheritance`](../toolchain/diagnostics/foreign.md#foreign-class-inheritance). In a free function, or after another
parameter, `self` is [`name-self-misplaced`](../toolchain/diagnostics/name.md#name-self-misplaced). A function that names its
type and has no `self` is an associated function, called through the type.

In full: [Functions](functions.md#methods-and-associated-items).

### `Self` { #kw-Self }

`Self` is a type: inside an `interface` it stands for the implementing type,
and in a method, an associated function or a constant of a type, for that
type. It appears wherever a type does, in those places only. In a free
function, a type declaration, a module constant or an `impl` line, it names
no type, and is
[`name-type-unknown`](../toolchain/diagnostics/name.md#name-type-unknown).

```rust title="AGL"
module app

type Money = { cents: Int }

fn Money.zero() -> Self {
  Money(0)
}

fn Money.plus(self, other: Self) -> Self {
  Money(self.cents + other.cents)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{Money.zero().plus(Money(250)).cents}")?
  return Ok(())
}
```

```text title="agl run"
250
```

`Self` names a type, never a value. Rust's `Self(0)` and `Self { cents: 0 }`
have no AGL form: the constructor is called by the type's own name,
`Money(0)`, and `Self(0)` is [`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected). The receiver is
the lower-case [`self`](#kw-self).

In full: [Interfaces and generics](interfaces.md#self).

## Contextual words

These four words have a meaning in one position each. Everywhere else they
are ordinary names: a program may bind `result`, and `items.len()` is always
a legal call.

### `result` { #kw-result }

Inside an `ensures` clause, `result` is the value the function returns.

```rust title="AGL"
module app

fn half(n: Int) -> Int
  ensures result * 2 <= n
{
  n / 2
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let result = half(9)
  io.console.print(f"{result}")?
  return Ok(())
}
```

```text title="agl run"
4
```

It is not a variable that the body assigns, as the function's own name is in
Pascal or a named result is in Go: the body returns its value in the usual
way, and `result` is read only by the clause. In `main` above, `result` is an
ordinary `let`.

In full: [Contracts and refinements](contracts.md#requires-and-ensures).

### `old` { #kw-old }

Inside an `ensures` clause, `old(expr)` is the value `expr` had when the
function was entered. It is how a clause speaks about a `mut` parameter
before and after.

```rust title="AGL"
module app

fn deposit(balance: mut Int; amount: Int)
  requires amount > 0
  ensures balance == old(balance) + amount
{
  balance = balance + amount
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var balance = 100
  deposit(mut balance, amount: 30)
  io.console.print(f"{balance}")?
  return Ok(())
}
```

```text title="agl run"
130
```

`old` takes exactly one expression: any other count is
[`call-arguments-mismatch`](../toolchain/diagnostics/call.md#call-arguments-mismatch). It is not a snapshot the program can keep:
outside an `ensures` clause `old` is an ordinary name, and a body that needs
the earlier value binds it with `let`.

In full: [Contracts and refinements](contracts.md#requires-and-ensures).

### `len` { #kw-len }

After the base type of a refinement, `len` and a range bound the length of a
`String`, a `Bytes` or a `List`.

```rust title="AGL"
module app

type Name = String len 1..=64

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let name: Name = "ana"
  let long = Name.of("").is_some()
  io.console.print(f"{name} {name.len()} {long}")?
  return Ok(())
}
```

```text title="agl run"
ana 3 false
```

`len` is not a free function, as `len(xs)` is in Go and Python: the length of
a value is the method `xs.len()`, which the refinement form does not reserve.
A value not proved to fit is [`contract-refinement-not-proved`](../toolchain/diagnostics/contract.md#contract-refinement-not-proved), and
`Name.of(x)` checks one as the program runs.

In full: [Contracts and refinements](contracts.md#the-refinement-forms).

### `matching` { #kw-matching }

After the base type `String` in a refinement, `matching` and a pattern hold
the type to the strings that the whole pattern matches.

```rust title="AGL"
module app

type Sku = String matching "[A-Z]-[0-9]{3}"

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let sku: Sku = "A-123"
  let loose = Sku.of("a-1").is_some()
  io.console.print(f"{sku} {loose}")?
  return Ok(())
}
```

```text title="agl run"
A-123 false
```

The pattern is not a full regular expression, as Perl, Python and JavaScript
have: it is a subset with literal characters, classes and counted repeats,
and no shorthand such as `\d`. A pattern outside the subset is
[`contract-matching-pattern-invalid`](../toolchain/diagnostics/contract.md#contract-matching-pattern-invalid). `matching` is not an operator that
tests a string in an expression.

In full: [Contracts and refinements](contracts.md#the-refinement-forms).

### `capability` { #kw-capability }

Before `type`, after an optional `pub`, `capability` declares a capability
type: a record of the few capabilities that a function, a task or `main`
receives in place of the whole `Io`. Each field is called a part.

```rust title="AGL"
module app

capability type Report = { out: ConsolePrint }

fn greet(io: Report) -> Result<(), Cancelled> {
  io.out.print("hello")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  greet(Report(out: io.console.print_only()))
}
```

```text title="agl run"
hello
```

It is not a marker on an ordinary record: a value of the type follows the
rules of a capability, so no field, list or `var` holds one. A part whose type
is not a capability is
[`capability-part-invalid`](../toolchain/diagnostics/capability.md#capability-part-invalid).
Anywhere else `capability` is an ordinary name.

In full: [Capabilities](capabilities.md#capability-types).

## Attributes

An attribute is a line that starts with `@`, above a declaration. It tells
the tools something about the declaration and never changes what the program
computes. The list is closed, and the names after `@` are not reserved:
`budget` is an ordinary name everywhere else. Any other name is
[`name-attribute-unknown`](../toolchain/diagnostics/name.md#name-attribute-unknown).

### `@deprecated` { #kw-deprecated }

`@deprecated` retires a function, a method or a type. Every use is
[`name-function-deprecated`](../toolchain/diagnostics/name.md#name-function-deprecated) or [`name-type-deprecated`](../toolchain/diagnostics/name.md#name-type-deprecated), and for a
function the fix replaces each call with the function's own body.

```rust title="AGL, rejected"
module app

@deprecated
pub fn area(width: Int; height: Int) -> Int {
  size(width, tall: height)
}

pub fn size(width: Int; tall: Int) -> Int {
  width * tall
}

pub fn floor_area() -> Int {
  area(3, height: 4)
}
```

```text title="agl check"
src/main.agl:13:3-13:7: error[name-function-deprecated] `area` is deprecated
  fix (review): replace the call with the body of `area`
    13:3-13:21 -> "size(3, tall: 4)"
  docs: agl explain name-function-deprecated
```

It is an error with a fix, not a warning that a build may ignore, as Java's
`@Deprecated` and Rust's `#[deprecated]` are. The fix follows Go's
`//go:fix inline`: the old body says what to write. `@deprecated("…")`
gives a message where there is no body to put in place.

In full: [Functions](functions.md#retiring-a-function).

### `@noalloc` { #kw-noalloc }

`@noalloc` sits above a function or a method and states that it does not
allocate.

```rust title="AGL"
module app

@noalloc
pub fn area(width: Int; height: Int) -> Int {
  width * height
}
```

<!-- agl: run check -->

A body that builds a `List`, an f-string, a closure that captures or a value
of a recursive sum type, that calls a function not marked `@noalloc`, or that
runs a record's `ensures` that does any of these, is
[`contract-allocation-forbidden`](../toolchain/diagnostics/contract.md#contract-allocation-forbidden). On a type it is [`syntax-attribute-forbidden`](../toolchain/diagnostics/syntax.md#syntax-attribute-forbidden). The earlier
spelling, a `noalloc` clause after the result type, is
[`syntax-attribute-spelling-stale`](../toolchain/diagnostics/syntax.md#syntax-attribute-spelling-stale). It is not a hint to an optimiser, as
C's `inline` is: the specification makes it a promise that is checked.

In full: [Functions](functions.md#the-other-attributes).

### `@budget` { #kw-budget }

`@budget` sits above a [`bench`](#kw-bench) and states its limits: one or
more of `time:` (a `time.Duration`), `allocs:`, `bytes:` and `copied:` (each
an `Int`), each at most once.

```rust title="AGL"
module app

pub fn sum_below(n: Int) -> Int {
  var total = 0
  for i in 0..<n {
    total = total + i
  }
  return total
}
```

<!-- agl: file spec/perf.spec.agl -->
```rust title="AGL, rejected"
module app.spec

import app

@budget(time: 5)
bench "sum below" {
  let _ = app.sum_below(1000)
}
```

```text title="agl check"
spec/perf.spec.agl:5:15-5:16: error[call-attribute-arguments-mismatch] the `@budget` value `time:` must be of type `time.Duration`, not `Int`
  docs: agl explain call-attribute-arguments-mismatch
```

A time is a `time.Duration`, built with `time.ms(5)`, not a bare number of
milliseconds. A budget is not a threshold kept in a CI configuration file: it
sits in the source beside the code it limits. Measuring against it is not
built yet, as [`bench`](#kw-bench) says.

In full: [Tests](tests.md#benches).

### `@notrap` { #kw-notrap }

`@notrap` sits above a function or a method and states that it cannot raise an
`Assertion`, `Contract`, `Todo` or `Overflow` trap, in itself or in anything it
calls.

```rust title="AGL, rejected"
module app

@notrap
pub fn sum(a: Int; b: Int) -> Int {
  a + b
}
```

```text title="agl check"
src/main.agl:5:5-5:6: error[contract-trap-forbidden] this `+` can trap with `Overflow`: its result is not proved to fit `Int`, and `sum` is marked `@notrap`
  related 3:1-3:8: `sum` is marked `@notrap` here
  docs: agl explain contract-trap-forbidden
```

Parameters of a refined type, such as `type Percent = Int in 0..=100`, prove
the sum. An `assert`, a
`todo`, a `requires` or `ensures` clause, a record whose own `ensures` is not
proved, and a call of a function not marked `@notrap` are
[`contract-trap-forbidden`](../toolchain/diagnostics/contract.md#contract-trap-forbidden)
too. It does not catch a trap, as Go's `recover` does: it promises that there
is none. `OutOfMemory` and `StackOverflow` are outside the promise.

In full: [Functions](functions.md#functions-that-cannot-trap).

### `@trusted_pure` { #kw-trusted_pure }

`@trusted_pure` sits above a `foreign fn` and states that the C function only
computes a result from its arguments. It takes no arguments. A call of the
function needs no `Foreign` and is pure, so a contract may make one.

<!-- agl: new -->
```toml title="agl.toml"
[package]
name = "app"
version = "0.1.0"
edition = "2027"

[grants]
foreign = ["app"]
```

```rust title="AGL, rejected"
module app

foreign resource type Stream = "ZSTD_freeCStream"

@trusted_pure
foreign fn compress_bound(size: Int) -> Int = "ZSTD_compressBound"

@trusted_pure
foreign fn stream_new() -> Option<Stream> = "ZSTD_createCStream"

pub fn room(size: Int) -> Int
  ensures result == compress_bound(size)
{
  compress_bound(size)
}
```

```text title="agl check"
src/main.agl:8:1-8:14: error[syntax-attribute-forbidden] `@trusted_pure` cannot sit on `stream_new`, whose signature has a foreign resource type: the mark is for a function that only computes a result from its arguments
  docs: agl explain syntax-attribute-forbidden
```

Making a resource is not computing, so `stream_new` takes a `Foreign`
instead. Nothing checks the mark: it is the author's word, as the contents of
a Rust `unsafe` block are. On any other declaration it is
[`syntax-attribute-forbidden`](../toolchain/diagnostics/syntax.md#syntax-attribute-forbidden) too.

In full: [Capabilities](capabilities.md#a-foreign-function-names-its-authority).

## Look it up

- [Grammar](grammar.md) gives the production each word appears in.
- [Deliberate omissions](omissions.md) lists the words of other languages
  that AGL does not have, each with its replacement.
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 1, lists the reserved words and the contextual words. Section 5
  defines the attributes.
- [Diagnostics](../toolchain/diagnostics.md) explains how diagnostic names
  are built.
