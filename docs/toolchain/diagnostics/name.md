<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `name` diagnostics

The `name` area covers modules, items, visibility, shadowing, unused bindings, deprecation. It has 28 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `name-module-line-mismatch` { #name-module-line-mismatch }

`module` line does not match the file's directory

A module is a directory under `src/`, and its path is the package name followed by that directory path. A directory under `spec/` is a test module of its own, whose path keeps `spec`: `spec/quotes/` in package `shop` is `shop.spec.quotes`. Every file in the directory starts with that path.

**Example.** `src/quotes/quote.agl` in package `shop` starting with `module shop.quote`.

**Fix.** `module shop.quotes` (safe).

**Look it up.** `agl explain name-module-line-mismatch`

## `name-module-directory-invalid` { #name-module-directory-invalid }

directory under `src/` is not a module name

Each directory between `src/` (or `spec/`) and a file is a segment of the module path, so its name must be a module name: `[a-z_][a-z0-9_]*`, and not a reserved word. The file's `module` line cannot name such a directory.

**Example.** `src/Quotes/quote.agl`, or `src/2024/report.agl`.

**Fix.** rename the directory to a module name, such as `src/quotes/`, and write the matching `module` line.

**Look it up.** `agl explain name-module-directory-invalid`

## `name-spec-directory-forbidden` { #name-spec-directory-forbidden }

`src/spec/` directory holds modules

A directory under `spec/` is a test module of its own, whose path keeps `spec`: `spec/quotes/` in package `shop` is `shop.spec.quotes`. A directory `src/spec/` would give a module the path `shop.spec`, which `spec/` already has, so `src/` cannot hold one.

**Example.** `src/spec/helpers.agl` in package `shop`.

**Fix.** rename the directory under `src/`.

**Look it up.** `agl explain name-spec-directory-forbidden`

## `name-variant-duplicate` { #name-variant-duplicate }

variant name used twice in one module

Variant names are unique within a module, across all of its types and files, so a bare variant always names one constructor.

**Example.** `type Color = | Red | Blue` and `type Light = | Red | Green` in one module.

**Fix.** rename one of them, or move one type to another module.

**Look it up.** `agl explain name-variant-duplicate`

## `name-qualifier-invalid` { #name-qualifier-invalid }

dotted qualifier at a use

An import binds one qualifier, a single name, and every item of another module is written `qualifier.item`. A use never spells out the module path.

**Example.** `ledger.accounts.post(entry)` after `import ledger.accounts`.

**Fix.** `accounts.post(entry)` (safe when the file imports the module; with an alias, the alias).

**Look it up.** `agl explain name-qualifier-invalid`

## `name-shadowing-forbidden` { #name-shadowing-forbidden }

name rebound in one block or bound twice, or a type parameter reusing a type's name

A binding may shadow a name of an enclosing scope, but a name is reused where it must not be in three cases: a name already bound by a `let`, `var` or guard pattern earlier in the same block (a parameter belongs to the enclosing scope, so a function's top block may rebind it); one name bound twice in a single binding form (one pattern, or one parameter list, a signature's included); a type parameter named like a visible type or any prelude name.

**Example.** `let x = 1` then `let x = x + 1` in one block, `let (a, a) = pair`, `fn add(a: Int, a: Int)`, or `fn pick<Some>(x: Some)`.

**Fix.** give each binding its own name, use a `var` and assign to it, or rename the type parameter.

**Look it up.** `agl explain name-shadowing-forbidden`

## `name-binding-unused` { #name-binding-unused }

unused binding

A local binding that is never used is an error. Write `_` where a value is matched but not needed.

**Example.** `let (a, b) = pair` where `b` is never read.

**Fix.** `let (a, _) = pair`. A field written in shorthand becomes `b: _`. An unused error, `Err(e)`, becomes `_` only where match-error-ignored allows it: otherwise name the error, or use it.

**Look it up.** `agl explain name-binding-unused`

## `name-change-unused` { #name-change-unused }

change to a local that nothing reads

A change to a `var` is an error when no path from it reaches a read of that variable. The program does the work and drops the result. A change is an assignment to the variable or to a field of it, or a call that changes it and nothing else, when the callee is pure and its result is `()` or is dropped with `let _ =`. The next pass of a loop is a path, but a `var` declared in the loop's body is a new variable on each pass. A closure reads what it captures where it is made, and a deferred call where it runs. A change does not read its own variable, so `n = n + 1` in a loop that never uses `n` is an error; it is a read when the operand has a `?`, a jump, an `assert`, a call that is not pure or a change to another variable. `let _ =` with no call in it reads nothing.

The rule is about the variable, not each value: an initial value, or one overwritten before it is read, is not an error. Nor is a change to a place whose type is not `Data`, such as a list of `Sender`s, which can close a channel, or a change in a `bench`.

**Example.** `for row in rows { var r = row` then `r.push(0) }`, where `r` is a copy and `rows` keeps its values.

**Fix.** there is no automatic one. Change the original value; or use the changed one; or delete the change; or, when its operand calls something that acts, keep that call under `let _ =`.

**Look it up.** `agl explain name-change-unused`

## `name-plain-placeholder-forbidden` { #name-plain-placeholder-forbidden }

`{name}` in a plain string literal

A plain literal is a constant, so `{name}` in one is two braces and a word. When `name` is a binding in scope, this is almost always a missing `f`.

**Example.** `"hello {name}"`.

**Fix.** `f"hello {name}"` to embed the value, or `"hello \{name}"` to keep the braces.

**Look it up.** `agl explain name-plain-placeholder-forbidden`

## `name-function-deprecated` { #name-function-deprecated }

use of a deprecated function

A function or method marked `@deprecated` may not be used, in its own package or in one that depends on it; test files are exempt. A function's body is its migration: when the body is one expression or one `return`, the fix puts it in place of the call, each argument where its parameter stood.

**Example.** `pricing.lookup(io, source, sku)` where `lookup` is `@deprecated` and its body is `price_of(io, source, sku, currency: Currency.Usd)`.

**Fix.** `pricing.price_of(io, source, sku, currency: Currency.Usd)`, adding any import the file lacks; safe when nothing is evaluated twice, dropped or reordered and nothing inlined takes its type from context (a numeric literal, `[]`, `None`, a lambda), otherwise a review fix, which binds the arguments with `let` first when they would run out of order.

**Look it up.** `agl explain name-function-deprecated`

## `name-type-deprecated` { #name-type-deprecated }

use of a deprecated type

A type marked `@deprecated` may not be used outside its own declaration and its own `impl`, in its own package or in one that depends on it; test files are exempt. There is no automatic fix: the language has no type aliases, so the old type and the new one cannot stand for each other.

**Example.** `fn area(s: Shape) -> Int` where `Shape` is `@deprecated("use Figure")`.

**Fix.** use the type the message names, `fn area(s: Figure) -> Int`.

**Look it up.** `agl explain name-type-deprecated`

## `name-impl-deprecation-forbidden` { #name-impl-deprecation-forbidden }

`@deprecated` on a method an `impl` line relies on

A method or an associated function that an `impl Interface for Type` line relies on cannot carry `@deprecated`. Callers also reach it through the interface (operators, bounds, interpolation), where no migration applies. The error is at the attribute, or at the `impl` line when the method is another package's.

**Example.** `@deprecated` on `fn Money.show(self) -> String` beside `impl Show for Money`.

**Fix.** remove the attribute, or deprecate a function that no `impl` relies on.

**Look it up.** `agl explain name-impl-deprecation-forbidden`

## `name-attribute-unknown` { #name-attribute-unknown }

unknown attribute

The attributes are a closed list: `@deprecated`, `@noalloc`, `@budget`, `@notrap` and `@trusted_pure`. A program or a library cannot add one, so a misspelled attribute is an error rather than ignored.

**Example.** `@deprecate` or `@inline` above a function.

**Fix.** correct the name (the message names the nearest attribute when there is one), or remove the line.

**Look it up.** `agl explain name-attribute-unknown`

## `name-self-misplaced` { #name-self-misplaced }

`self` outside a method's receiver

A receiver, `self`, `mut self` or `take self`, is only the first parameter of a function that names its type, `fn Shape.area(self)`, or of a function in an interface. Anywhere else, in a free function or after another parameter, `self` names no value. The root module's `pub fn main` reports `type-main-signature-invalid` instead.

**Example.** `pub fn area(self) -> Int` at the top of a module; `fn Point.scaled(by: Int, self) -> Point`.

**Fix.** give the value a name and a type, `pub fn area(shape: Shape) -> Int`, or name the type before the function and put `self` first, `fn Point.scaled(self, by: Int) -> Point`.

**Look it up.** `agl explain name-self-misplaced`

## `name-item-duplicate` { #name-item-duplicate }

item declared twice in a module

Within one module, two functions or constants, or two types or interfaces, cannot share a name, across all of its files. A type and a constructor share a name only when the constructor is the type's own: its record, or its variant of the same name, as in `type Ping = | Ping`.

**Example.** `fn total()` in `a.agl` and again in `b.agl` of the same module.

**Fix.** rename one of them.

**Look it up.** `agl explain name-item-duplicate`

## `name-prelude-redefinition-forbidden` { #name-prelude-redefinition-forbidden }

item is named after a prelude name

A prelude name (`Option`, `Some`, `Show`, …) cannot be redefined by an item of a module.

**Example.** `type Option = | Nothing`.

**Fix.** choose another name.

**Look it up.** `agl explain name-prelude-redefinition-forbidden`

## `name-member-private` { #name-member-private }

member of another module that it does not export

An item is private to its module unless marked `pub`. A method is private unless marked `pub`, whatever interface it serves.

**Example.** `quotes.helper()` where `helper` is declared without `pub` in `app.quotes`.

**Fix.** mark the item `pub` in its module, or use a function that module exports.

**Look it up.** `agl explain name-member-private`

## `name-constructor-private` { #name-constructor-private }

constructor that another module does not export

A constructor is exported only with its type. A `pub opaque type` exports its name but not its constructor or variants, a private type exports nothing, and a type of the standard library that lists no constructor cannot be built by hand. Other modules can name the type and call its functions, but cannot build or match its values.

**Example.** `quotes.Quote(amount: 1)` where `Quote` is a `pub opaque type` of `app.quotes`.

**Fix.** use a function that module exports to make the value, or make the type `pub` without `opaque` in its module.

**Look it up.** `agl explain name-constructor-private`

## `name-private-type-exposed` { #name-private-type-exposed }

private type shown by a `pub` signature

A `pub` item shows its signature to modules that cannot name a private type. A private type must not appear in the parameters, the result or the fields of a `pub` item.

**Example.** `pub fn open() -> Handle` where `Handle` is declared without `pub`.

**Fix.** mark the type `pub`, or make the item that shows it private.

**Look it up.** `agl explain name-private-type-exposed`

## `name-opaque-fields-private` { #name-opaque-fields-private }

fields of a `pub opaque` type read outside its module

A `pub opaque type` exports its name but keeps its fields private to its module. Another module cannot read a field of a value of the type.

**Example.** `quote.amount` in a module other than the one that declares `pub opaque type Quote`.

**Fix.** read the field through a function the declaring module exports.

**Look it up.** `agl explain name-opaque-fields-private`

## `name-value-unknown` { #name-value-unknown }

unknown lower-case name

A lower-case name must resolve to a local, a parameter, an item of this module, or an imported module. A name from another module is written through that module, as `quotes.total`, and the module is imported in the same file.

**Example.** `string.join(xs, separator: ",")` in a file with no `import std.string`.

**Fix.** correct the spelling, declare the name, or add the import.

**Look it up.** `agl explain name-value-unknown`

## `name-type-unknown` { #name-type-unknown }

unknown type, variant or interface name

An upper-case name must resolve to a type, variant or interface of this module, a type parameter, or a prelude name. A name from another module is written through that module, as `quotes.Priced`, and the module is imported in the same file. `Self` names a type only in a function or a constant that names its type, or in an interface; anywhere else, in a free function, a type declaration, a module constant or an `impl`, it is reported once per item, at its first `Self`.

**Example.** `fn cost(p: Priced) -> Int` where `Priced` is declared in `app.quotes` and used without `quotes.`; `fn pick(a: Self; b: Self) -> Self` at the top of a module.

**Fix.** correct the spelling, declare the name, add the import, or write `quotes.Priced`. For `Self`, name the type, or make the function one of the type's, `fn Point.pick(…)`.

**Look it up.** `agl explain name-type-unknown`

## `name-member-unknown` { #name-member-unknown }

no such member of a module, type, interface or type parameter

A member written after a dot must exist: `m.x` names an item that module `m` declares, and `v.f` names a field or a method of the type of `v`. A type parameter has only what its bounds declare, and a union has only the methods all its members share. On a type, the message lists the members with the closest names, and the nearest is offered as a review fix.

**Example.** `quotes.totl` where `app.quotes` declares `total`, or `price.cents` where `Price` has no `cents` field.

**Fix.** correct the spelling, or declare the member.

**Look it up.** `agl explain name-member-unknown`

## `name-type-value-forbidden` { #name-type-value-forbidden }

type used as a value

A type name is not a value. It can be written where a type is expected, and its constructors and functions are reached through it, but it cannot stand where a value is.

**Example.** `let x = Money`, where `Money` is a type.

**Fix.** write a value of the type, such as a constructor call, `Money(cents: 0)`.

**Look it up.** `agl explain name-type-value-forbidden`

## `name-constructor-value-forbidden` { #name-constructor-value-forbidden }

constructor with several fields, or an interface, used as a value

A constructor with two or more fields is not a value, since its fields are labeled and a function value's arguments are not. An interface's name is not a value either: nothing would say which type goes in.

**Example.** `let make = Size`, where `Size` has the fields `width` and `height`, or `pages.map(Handler)`, where `Handler` is an interface.

**Fix.** write a lambda in its place, `fn(w, h) { Size(width: w, height: h) }` or `fn(p: Page) { Handler(p) }`.

**Look it up.** `agl explain name-constructor-value-forbidden`

## `name-method-value-forbidden` { #name-method-value-forbidden }

method used as a value without a call

A method is not a value: it is called on its receiver. Naming it without a call, to pass it or to store it, is not allowed.

**Example.** `let f = items.len`, where `len` is a method of the type of `items`.

**Fix.** call it, `items.len()`, or wrap the call in a lambda, `fn() { items.len() }`.

**Look it up.** `agl explain name-method-value-forbidden`

## `name-binding-immutable` { #name-binding-immutable }

assignment to, or `mut self` call on, an immutable binding

A place that is assigned, passed as `mut`, or used as the receiver of a `mut self` method must start at a `var`, a `mut` parameter or `mut self`, and may then name fields. `let` bindings, pattern bindings, read parameters and constants never change. A name that a `for` over a collection binds is a copy taken from the element, so a change to it, or to a `var` made from it, never reaches the collection.

**Example.** `let n = 0` then `n = 1`, or `for row in rows { row.push(0) }`.

**Fix.** declare it `var n = 0`, or take the parameter as `mut`. To change every item of a `List`, call `xs.update_all(fn(mut x) { x = x + 1 })`, and for every value of a `Map` `m.update_all(fn(key, mut v) { v = v + 1 })`. To change some, or to stop early, loop over the indexes or the keys and call `update`: `for i in 0..<xs.len() { let _ = xs.update(i, fn(mut x) { x = x + 1 }) }`. `xs` or `m` must itself be a `var` or a `mut` parameter. To change a `Set`, build a new one.

**Look it up.** `agl explain name-binding-immutable`

## `name-temporary-immutable` { #name-temporary-immutable }

assignment to, or `mut self` call on, a temporary value

A place that is assigned, passed as `mut`, or used as the receiver of a `mut self` method must start at a `var`, a `mut` parameter or `mut self`. A call's result, a literal or a constructor is a temporary with no place to change, so it cannot be assigned or changed.

**Example.** `make().count = 1`, or `[1, 2].push(3)` where `push` takes `mut self`.

**Fix.** bind the value to a `var` first, as in `var xs = [1, 2]`, and change that.

**Look it up.** `agl explain name-temporary-immutable`
