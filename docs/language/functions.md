# Functions

A function signature states every parameter type and the result type. Parameters
before `;` are positional, and parameters after it are labelled at every call.
A parameter the callee may change is marked `mut` in the signature and again at
the call.

## The problem

A call such as `resize(800, 600)` does not say which number is the width. In
C, Go, Java and JavaScript, the two arguments can be swapped and the program
still compiles. A call such as `render(page, true)` does not say what `true`
turns on. A call such as `normalise(order)` does not say whether `order` is
changed: in Go, Java and Python that depends on what the callee does with a
pointer or a reference, and the reader has to open the callee to find out.

AGL moves each of these facts to the call. Two positional parameters cannot
share a type, a `Bool` is always labelled, and an argument the callee may
change carries `mut`. The cost is longer calls: `deposit(mut savings, amount: 25)`
where Go writes `deposit(&savings, 25)`.

## The form

```rust title="AGL"
module app

type Account = { owner: String, balance: Int }

fn deposit(account: mut Account; amount: Int) {
  account.balance = account.balance + amount
}

fn summary(account: Account; verbose: Bool) -> String {
  if verbose {
    f"{account.owner} holds {account.balance}"
  } else {
    f"{account.balance}"
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var savings = Account(owner: "Ada", balance: 100)
  deposit(mut savings, amount: 25)
  io.console.print(summary(savings, verbose: true))?
  io.console.print(summary(savings, verbose: false))?
  return Ok(())
}
```

```text title="agl run"
Ada holds 125
125
```

`deposit` has no `->`: its result is `()`. `summary` reads `account` and cannot
change the caller's copy. `deposit` may, and both the signature and the call
say so.

## Signatures

Every parameter has a type, and the result type follows `->`. The result type
is left out only when it is `()`. Types are inferred inside a body, never in a
signature: a reader, and the compiler, can check a call against the signature
alone.

A signature may also carry type parameters, as in `fn first<T>(xs: List<T>)`,
which [Interfaces and generics](interfaces.md) covers, and `requires` and
`ensures` clauses, which [Contracts and refinements](contracts.md) covers.

## Positional and labelled parameters

| Side of `;` | Declared | At the call | Rule |
| --- | --- | --- | --- |
| Before | `fn move_by(start: Int; …)` | `move_by(1, …)` | No two positional parameters share a type. A `Bool` is never positional |
| After | `fn move_by(…; dx: Int, dy: Int)` | `move_by(…, dx: 3, dy: 2)` | The label is written at every call, in declaration order |

A function with only labelled parameters starts its list with the `;`, as in
`fn toggle(; on: Bool)`, and is called `toggle(on: true)`.

Positional arguments are told apart by type, so swapping two of them is
`type-value-mismatch`. Labelled arguments are told apart by name. A call with a label missing,
misspelled or out of order is `call-arguments-mismatch`, and the message prints
the signature the call has to match.

## Parameter modes

A parameter is taken in one of three modes. The mode is part of the parameter's
type in the signature, and every mode but read is repeated at the call.

| Mode | Declared | At the call | Meaning |
| --- | --- | --- | --- |
| Read | `account: Account` | `summary(savings)` | The callee sees the value and cannot change the caller's copy |
| `mut` | `account: mut Account` | `deposit(mut savings)` | The callee may change the caller's variable in place |
| `take` | `file: take File` | `close(take file)` | The callee consumes the value. Only for resource types and tasks |

A `mut` argument is a `var`, a `mut` parameter, or a field of one. Passing a
`let` binding as `mut` is `name-binding-immutable`. There are no references and
no pointers: `mut` lasts for the call and nothing can keep the access
afterwards. [Values and resources](resources.md) covers `take`.

One call cannot pass the same variable as `mut` twice, or as `mut` and by read
at once: that is `call-arguments-overlapping`.

## Returning a value

A body returns in one of two ways, and its shape decides which. A body that is
a single expression returns that expression. A body that contains any statement
returns with `return`.

```rust title="AGL"
module app

fn double(n: Int) -> Int {
  n * 2
}

fn clamp_low(n: Int) -> Int {
  let floor = 0
  return n.max(floor)
}

fn check_counts(xs: List<Int>) {
  for x in xs {
    assert x >= 0, "a count"
  }
}
```

`double` is one expression. `clamp_low` has a `let`, so it ends in `return`.
`check_counts` returns `()` and needs no `return` at all.

The rule exists because of a habit from Rust, where the last expression of any
block is its value and a stray `;` changes the result type. In AGL a reader
finds the result of a longer body by looking for `return`.

## Methods and associated items

A method is a top-level function that names its type before the dot. Its
first parameter is its receiver, written `self`, `mut self` or `take self`. A
function that names a type and has no receiver is an associated function, and
a `let` that names one is an associated constant: both are reached through the
type.

```rust title="AGL"
module app

type Celsius = new Int

pub let Celsius.freezing: Celsius = Celsius(0)

pub fn Celsius.of_fahrenheit(degrees: Int) -> Celsius {
  Celsius((degrees - 32) * 5 / 9)
}

pub fn Celsius.warmer(self; by: Int) -> Celsius {
  Celsius(self.value + by)
}

pub fn Celsius.heat(mut self; by: Int) {
  self = Celsius(self.value + by)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  var room = Celsius.of_fahrenheit(68)
  io.console.print(f"{room.value} {Celsius.freezing.value}")?
  io.console.print(f"{room.warmer(by: 2).value}")?
  room.heat(by: 5)
  io.console.print(f"{room.value}")?
  return Ok(())
}
```

```text title="agl run"
20 0
22
25
```

| Item | Declared | Used |
| --- | --- | --- |
| Associated constant | `pub let Celsius.freezing: Celsius = …` | `Celsius.freezing` |
| Associated function | `pub fn Celsius.of_fahrenheit(degrees: Int)` | `Celsius.of_fahrenheit(68)` |
| Method | `pub fn Celsius.warmer(self; by: Int)` | `room.warmer(by: 2)` |
| Method that changes its receiver | `pub fn Celsius.heat(mut self; by: Int)` | `room.heat(by: 5)` |

The receiver takes no marker at the call: `room.heat(by: 5)`, not
`mut room.heat(by: 5)`. The receiver of a `mut self` method is a `var`, as any
`mut` argument is. A resource is the exception: a `let` binding of a resource
may call a `mut self` method, because a resource has one owner.
[Values and resources](resources.md) covers it.

A method sits in the module that defines its type, in any of the module's
files. A type has one item of each name: a second one is
`type-method-duplicate`, whatever its parameters. A refinement has the methods
of its base as well, and declares none of the same name. A newtype starts with
no methods: those of the type inside are reached through `.value`.

On a generic type the owner lists the type's parameters, and any bound the
method needs: `fn Pair<T: Show>.show(self)` exists only where `T` has `Show`.

A method is called on a value and an associated function through its type:
writing `Celsius.warmer(room, by: 2)` is `call-method-receiver-missing`, and
`room.of_fahrenheit(68)` is `call-function-receiver-forbidden`. A method is
not a value: `let f = room.warmer` is `name-method-value-forbidden`, and the
closure `fn(by: Int) { room.warmer(by: by) }` takes its place.

The line `impl Interface for Type` states that a type's methods are the ones an
interface declares.
[Interfaces and generics](interfaces.md) covers it.

## Retiring a function

A function or method is retired with `@deprecated` on the line above it. Its
body then says what a caller writes instead: every use is
`name-function-deprecated`, and the fix puts the body in place of the call.

```rust title="AGL, rejected"
module app

pub fn price_of(sku: String; currency: String) -> Int {
  sku.len() + currency.len()
}

@deprecated
pub fn lookup(sku: String) -> Int {
  price_of(sku, currency: "usd")
}

pub fn total(sku: String) -> Int {
  lookup(sku) * 2
}
```

```text title="agl check"
src/main.agl:13:3-13:9: error[name-function-deprecated] `lookup` is deprecated
  fix (safe): replace the call with the body of `lookup`
    13:3-13:14 -> "price_of(sku, currency: \"usd\")"
  docs: agl explain name-function-deprecated
```

`agl fix` rewrites line 13 to `price_of(sku, currency: "usd") * 2`, and
`agl check` then exits with status 0. The body is ordinary checked code, so
the migration cannot name a function that does not exist. The old and the new
function need not share parameters: here the body supplies the `currency` that
`lookup` never took. A use is an error and not a warning, so a retired
function has no callers left by the time it is removed. The cost is that
adding `@deprecated` breaks every caller's build until `agl fix` has run.

Test files are exempt: a `test_` function in `src/main_test.agl` still calls
`lookup`, so a retired function stays tested until it is removed.

### Safe and review fixes

A fix is offered when the body is one expression or one `return`. It is
`safe` when nothing is evaluated twice, dropped or reordered: every argument
at the call is pure, or the body uses each parameter once, in the order
declared. Otherwise it is a `review` fix, which binds the arguments with `let`
first.

```rust title="AGL, rejected"
module app

pub fn next_id(counter: mut Int) -> Int {
  counter = counter + 1
  return counter
}

pub fn area(width: Int; height: Int) -> Int {
  width * height
}

@deprecated
pub fn square(side: Int) -> Int {
  area(side, height: side)
}

pub fn fresh_square(counter: mut Int) -> Int {
  square(next_id(mut counter))
}
```

```text title="agl check"
src/main.agl:18:3-18:9: error[name-function-deprecated] `square` is deprecated
  fix (review): replace the call with the body of `square`
    18:1-18:1 -> "  let side = next_id(mut counter)\n"
    18:3-18:31 -> "area(side, height: side)"
  docs: agl explain name-function-deprecated
```

The body uses `side` twice and the argument changes `counter`, so putting the
argument in both places would call `next_id` twice. `agl fix` leaves the call
as it is. `agl fix --review` writes the two lines
`let side = next_id(mut counter)` and `return area(side, height: side)`.

### A message, and no fix

`@deprecated("...")` takes one plain string literal, and the diagnostic
carries it. When the body is more than one expression or one `return`, no fix
is offered and the message is the whole of the advice.

```rust title="AGL, rejected"
module app

@deprecated("use price_of, which takes the currency")
pub fn lookup(sku: String) -> Int {
  let length = sku.len()
  return length + 3
}

pub fn total(sku: String) -> Int {
  lookup(sku) * 2
}
```

```text title="agl check"
src/main.agl:10:3-10:9: error[name-function-deprecated] `lookup` is deprecated: use price_of, which takes the currency
  docs: agl explain name-function-deprecated
```

The caller writes the replacement by hand.

### A deprecated type

A type carries `@deprecated` too. A use of it is `name-type-deprecated`, which
never has a fix: AGL has no type aliases, so an old type and a new one cannot stand for
each other. Fields and variants cannot be deprecated.

```rust title="AGL, rejected"
module app

@deprecated("use Money")
pub type Cents = { amount: Int }

pub type Money = { amount: Int, currency: String }

pub fn double(price: Cents) -> Int {
  price.amount * 2
}
```

```text title="agl check"
src/main.agl:8:22-8:27: error[name-type-deprecated] `Cents` is deprecated: use Money
  docs: agl explain name-type-deprecated
```

### The other attributes

`@deprecated` is one of five attributes; the list is closed, and a program
cannot add one. `@budget` sits above a bench, which [Tests](tests.md#benches)
covers, `@notrap` has [a section of its own](#functions-that-cannot-trap), and
`@trusted_pure` sits above a `foreign fn`, which
[Capabilities](capabilities.md#a-foreign-function-names-its-authority) covers.
`@noalloc` sits above a function or a method and states that it does
not allocate, directly or through anything it calls. Building a `List`, an
f-string, a closure that captures, a value of a recursive sum type and a call
to a function not marked `@noalloc` all allocate. A record whose
[`ensures`](contracts.md#a-records-ensures) allocates does too, where the clause
is not proved. Each is `contract-allocation-forbidden`:

```rust title="AGL, rejected"
module app

@noalloc
pub fn clamp(n: Int; low: Int) -> Int {
  if n < low {
    low
  } else {
    n
  }
}

@noalloc
pub fn pair(n: Int) -> List<Int> {
  [n, clamp(n, low: 0)]
}
```

```text title="agl check"
src/main.agl:14:3-14:24: error[contract-allocation-forbidden] this list literal allocates, and `pair` is marked `@noalloc`
  related 12:1-12:9: `pair` is marked `@noalloc` here
  docs: agl explain contract-allocation-forbidden
```

The call to `clamp` is accepted because `clamp` is marked too. No library
function is marked yet, so a call such as `xs.len()` counts as allocating
inside a `@noalloc` body; the function drops the attribute or avoids the call.

The three attribute mistakes each have a diagnostic. This file has all three:

```rust title="AGL, rejected"
module app

@inline
pub fn double(n: Int) -> Int {
  n * 2
}

@noalloc
pub type Pair = { a: Int, b: Int }

@deprecated()
pub fn triple(n: Int) -> Int {
  n * 3
}
```

```text title="agl check"
src/main.agl:3:2-3:8: error[name-attribute-unknown] `@inline` is not an attribute; the attributes are `@deprecated`, `@noalloc`, `@budget`, `@notrap` and `@trusted_pure`
  docs: agl explain name-attribute-unknown
src/main.agl:8:1-8:9: error[syntax-attribute-forbidden] `@noalloc` cannot sit on a type; it sits above a function or a method
  docs: agl explain syntax-attribute-forbidden
src/main.agl:11:12-11:14: error[call-attribute-arguments-mismatch] `@deprecated()` has empty parentheses; write `@deprecated` with no parentheses, or give its arguments
  docs: agl explain call-attribute-arguments-mismatch
```

None has a fix: the line is corrected or removed by hand. `@deprecated` on a
method that an `impl Interface for Type` line relies on is
`name-impl-deprecation-forbidden`, because callers also reach that method
through the interface, where no migration applies.

The words after `@` are not reserved: `deprecated`, `noalloc`, `budget`,
`notrap` and `trusted_pure` are ordinary names everywhere else.

### Functions that cannot trap

`@notrap` sits above a function or a method and states that it never raises an
`Assertion`, `Contract`, `Todo` or `Overflow` trap, in itself or in anything it
calls. It is for the code that runs after something has gone wrong: an abandon
action, or the handling after `io.isolate`. The compiler
accepts the mark only when the interval rules prove every integer operation and
every function called is marked too:

```rust title="AGL"
module app

pub type Percent = Int in 0..=100

@notrap
pub fn remaining(done: Percent) -> Int {
  100 - done
}

@notrap
pub fn next(attempt: Int) -> Int {
  if attempt < 1000 {
    attempt + 1
  } else {
    1000
  }
}
```

<!-- agl: run check -->

The type of `done` proves the subtraction, and the `if` proves the addition.
Anything that can trap is `contract-trap-forbidden`, reported where it stands:

```rust title="AGL, rejected"
module app

pub type Percent = Int in 0..=100

@notrap
pub fn remaining(done: Percent) -> Int {
  100 - done
}

fn next(attempt: Int) -> Int {
  attempt + 1
}

@notrap
pub fn progress(done: Percent, attempt: Int) -> Int {
  assert attempt > 0, "attempts count from 1"
  return remaining(done) + next(attempt)
}
```

```text title="agl check"
src/main.agl:16:3-16:46: error[contract-trap-forbidden] this `assert` can trap with `Assertion`, and `progress` is marked `@notrap`
  related 14:1-14:8: `progress` is marked `@notrap` here
  docs: agl explain contract-trap-forbidden
src/main.agl:17:26-17:27: error[contract-trap-forbidden] this `+` can trap with `Overflow`: its result is not proved to fit `Int`, and `progress` is marked `@notrap`
  related 14:1-14:8: `progress` is marked `@notrap` here
  docs: agl explain contract-trap-forbidden
src/main.agl:17:28-17:32: error[contract-trap-forbidden] this calls `next`, which is not marked `@notrap`
  related 14:1-14:8: `progress` is marked `@notrap` here
  docs: agl explain contract-trap-forbidden
```

A refined parameter or an `if` takes the place of the `assert`, and `next` is
marked once its own addition is proved.

A marked function has no `requires` clause, which a caller can break, and no
`ensures` clause but one that the interval rules prove: any other is checked as
the function returns. A record made or
changed in it needs its [`ensures`](contracts.md#a-records-ensures) proved
there. A call through a function value, an interface or a bound counts as able
to trap, as does a `for` over a `Seq`. An operator or an f-string placeholder
on a package type runs that type's own method, `add` or `show`, so the method
is marked too. No library function is marked `@notrap` yet: every library call
in a marked body is reported. Arithmetic on values of unknown size rarely
passes, and that is the cost of the promise.

`OutOfMemory` and `StackOverflow` are outside it. A marked function may allocate
and may call itself. The mark follows Rattle's `#[never_panics]`.

### The earlier spellings

Before attributes, a function carried a `deprecated use name` clause or a
`noalloc` clause after its result type. Each is now
`syntax-attribute-spelling-stale`, with a `safe` fix.

```rust title="AGL, rejected"
module app

pub fn price_of(sku: String) -> Int {
  sku.len()
}

pub fn lookup(sku: String) -> Int
  deprecated use price_of
{
  price_of(sku)
}

pub fn sum(a: Int; b: Int) -> Int noalloc {
  a + b
}
```

```text title="agl check"
src/main.agl:8:3-8:26: error[syntax-attribute-spelling-stale] `deprecated use price_of` is the old spelling; write `@deprecated("use price_of")` on the line above
  fix (safe): write `@deprecated("use price_of")` above the declaration
    7:34-8:26 -> ""
    7:1-7:1 -> "@deprecated(\"use price_of\")\n"
  docs: agl explain syntax-attribute-spelling-stale
src/main.agl:13:35-13:42: error[syntax-attribute-spelling-stale] `noalloc` is the old spelling; write `@noalloc` on the line above
  fix (safe): write `@noalloc` above the declaration
    13:34-13:42 -> ""
    13:1-13:1 -> "@noalloc\n"
  docs: agl explain syntax-attribute-spelling-stale
```

`agl fix` writes `@deprecated("use price_of")` above `lookup` and `@noalloc`
above `sum`, and removes both clauses. The body of `lookup` is kept, so its
callers then get the fix that puts `price_of(sku)` in place of each call.

## What the compiler rejects

### A final expression after statements

```rust title="AGL, rejected"
module app

pub fn clamp_low(n: Int) -> Int {
  let floor = 0
  n.max(floor)
}
```

```text title="agl check"
src/main.agl:5:3-5:15: error[call-return-missing] this `Int` is never used: a body with statements returns its result with `return`
  fix (safe): return it
    5:3-5:3 -> "return "
  docs: agl explain call-return-missing
```

`agl fix` writes the `return`.

### A `mut` parameter with no marker at the call

```rust title="AGL, rejected"
module app

fn add_tax(total: mut Int; percent: Int) {
  total = total + total * percent / 100
}

pub fn priced(base: Int) -> Int {
  var price = base
  add_tax(price, percent: 8)
  return price
}
```

```text title="agl check"
src/main.agl:9:11-9:16: error[call-mode-marker-mismatch] the parameter `total` is `mut`: mark the argument `mut` at the call
  docs: agl explain call-mode-marker-mismatch
```

Write `add_tax(mut price, percent: 8)`. The same diagnostic reports a marker
on an argument whose parameter is read.

### Two positional parameters of one type

```rust title="AGL, rejected"
module app

pub fn span(start: Int, end: Int) -> Int {
  end - start
}
```

```text title="agl check"
src/main.agl:3:25-3:28: error[call-positional-type-duplicate] `end` has the same type as `start`, `Int`; two positional parameters must not share a type: label one after `;`
  related 3:13-3:18: `start` is declared here
  fix (review): label `end` after `;`; callers in other packages must write `end:`
    3:23-3:24 -> ";"
  docs: agl explain call-positional-type-duplicate
```

Write `fn span(start: Int; end: Int)`, called `span(0, end: 9)`. A method's
receiver does not count as a positional parameter.

### A positional `Bool`

```rust title="AGL, rejected"
module app

type Point = { x: Int, y: Int }

fn render(p: Point, verbose: Bool) -> String {
  if verbose {
    f"Point(x: {p.x}, y: {p.y})"
  } else {
    f"{p.x},{p.y}"
  }
}

pub fn demo() -> String {
  render(Point(x: 1, y: 2), true)
}
```

```text title="agl check"
src/main.agl:5:21-5:28: error[call-bool-label-missing] `verbose` is a positional `Bool` parameter; a `Bool` is labeled: move it after `;`
  docs: agl explain call-bool-label-missing
```

Write `fn render(p: Point; verbose: Bool)`, called
`render(point, verbose: true)`.

### A method on a type of another module

```rust title="AGL, rejected"
module app

pub fn Int.doubled(self) -> Int {
  self * 2
}
```

```text title="agl check"
src/main.agl:3:8-3:11: error[type-method-misplaced] `Int` is not a type of this module, and only the module that defines a type gives it a method: write a plain function, or wrap the value in a newtype of your own
  docs: agl explain type-method-misplaced
```

Write `pub fn doubled(n: Int) -> Int`, or declare `type Score = new Int` and
give `Score` the method. This is the habit of a Swift or Kotlin extension.

## Coming from another language

| | AGL | Go | Rust | Swift |
| --- | --- | --- | --- | --- |
| Keyword | `fn` | `func` | `fn` | `func` |
| Labelled argument | `move_by(1, dx: 3)`, declared after `;` | None | None | `moveBy(1, dx: 3)`, the default |
| Callee may change the argument | `f(mut x)` | `f(&x)` | `f(&mut x)` | `f(&x)` with `inout` |
| Result of a body with statements | `return x` | `return x` | A final `x` with no `;` | `return x` |
| Method receiver | `fn T.area(self)` | `func (t T) Area()` | `fn area(&self)` in `impl T` | `func area()` in the type |
| Static function | `T.new_thing()` | A package function | `T::new_thing()` | `T.newThing()` |

Borrowed spellings have their own diagnostics: `func`, `def` and `function`
are `foreign-function-keyword`, and `&x`, `*p` and `&mut x` are
`foreign-reference-pointer`. [Deliberate omissions](omissions.md) lists the
others. AGL has no default arguments, no variadic parameters and no
overloading: a second function takes a second name.

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`call-return-missing`](../toolchain/diagnostics/call.md#call-return-missing), [`call-mode-marker-mismatch`](../toolchain/diagnostics/call.md#call-mode-marker-mismatch),
  [`call-positional-type-duplicate`](../toolchain/diagnostics/call.md#call-positional-type-duplicate), [`call-bool-label-missing`](../toolchain/diagnostics/call.md#call-bool-label-missing),
  [`call-arguments-mismatch`](../toolchain/diagnostics/call.md#call-arguments-mismatch), [`call-arguments-overlapping`](../toolchain/diagnostics/call.md#call-arguments-overlapping), [`call-value-unused`](../toolchain/diagnostics/call.md#call-value-unused),
  [`call-value-not-callable`](../toolchain/diagnostics/call.md#call-value-not-callable), [`call-method-receiver-missing`](../toolchain/diagnostics/call.md#call-method-receiver-missing),
  [`call-function-receiver-forbidden`](../toolchain/diagnostics/call.md#call-function-receiver-forbidden), [`type-method-misplaced`](../toolchain/diagnostics/type.md#type-method-misplaced),
  [`type-method-duplicate`](../toolchain/diagnostics/type.md#type-method-duplicate), [`call-method-ambiguous`](../toolchain/diagnostics/call.md#call-method-ambiguous),
  [`name-method-value-forbidden`](../toolchain/diagnostics/name.md#name-method-value-forbidden), [`name-self-misplaced`](../toolchain/diagnostics/name.md#name-self-misplaced),
  [`name-binding-immutable`](../toolchain/diagnostics/name.md#name-binding-immutable), [`name-function-deprecated`](../toolchain/diagnostics/name.md#name-function-deprecated), [`name-type-deprecated`](../toolchain/diagnostics/name.md#name-type-deprecated),
  [`name-impl-deprecation-forbidden`](../toolchain/diagnostics/name.md#name-impl-deprecation-forbidden), [`name-attribute-unknown`](../toolchain/diagnostics/name.md#name-attribute-unknown),
  [`syntax-attribute-forbidden`](../toolchain/diagnostics/syntax.md#syntax-attribute-forbidden), [`syntax-attribute-spelling-stale`](../toolchain/diagnostics/syntax.md#syntax-attribute-spelling-stale) and
  [`call-attribute-arguments-mismatch`](../toolchain/diagnostics/call.md#call-attribute-arguments-mismatch).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 5, defines parameters, modes, methods, constants and attributes.
  Section 7 defines how a body returns.
- [Closures and iteration](closures.md) covers function values.
  [Capabilities](capabilities.md) covers the `io: Io` parameter, and
  [Contracts and refinements](contracts.md) covers `requires` and `ensures`.
- Tour lesson: [Functions](../tour/03-functions.md).
