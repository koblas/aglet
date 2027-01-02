<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `foreign` diagnostics

The `foreign` area covers foreign idioms ([catalog](../../language/omissions.md#foreign-idioms)) and foreign code. It has 31 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `foreign-try-catch` { #foreign-try-catch }

exceptions

There are no exceptions: no `try`, `catch` or `throw`.

**Example.** `try { f() } catch (e) { … }`.

**Fix.** return a `Result` and propagate errors with `?`.

**Look it up.** `agl explain foreign-try-catch`

## `foreign-null-value` { #foreign-null-value }

`null`, `nil` or `undefined`

There is no null value. A value that may be absent has type `Option<T>`, and is `Some(x)` or `None`.

**Example.** `return null`.

**Fix.** return `None` from a function whose result is an `Option`.

**Look it up.** `agl explain foreign-null-value`

## `foreign-compound-assignment` { #foreign-compound-assignment }

compound assignment or increment

There is no compound assignment and no `++` or `--`.

**Example.** `x += 1` is written `x = x + 1`.

**Look it up.** `agl explain foreign-compound-assignment`

## `foreign-c-for-loop` { #foreign-c-for-loop }

C-style loop

There is no C-style `for` and no `range(n)`.

**Example.** `for (i = 0; i < n; i = i + 1) { … }`.

**Fix.** `for i in 0..<n { … }`.

**Look it up.** `agl explain foreign-c-for-loop`

## `foreign-let-mut` { #foreign-let-mut }

`let mut`

`let` bindings never change; a variable that changes is declared with `var`.

**Example.** `let mut x = 0`.

**Fix.** `var x = 0`.

**Look it up.** `agl explain foreign-let-mut`

## `foreign-class-inheritance` { #foreign-class-inheritance }

class or inheritance

There are no classes, no `this` and no inheritance.

**Example.** `class Point extends Shape { … }`.

**Fix.** declare data with `type` and each method as a function that names the type, `fn Point.area(self)`, and refer to the receiver as `self`.

**Look it up.** `agl explain foreign-class-inheritance`

## `foreign-ternary-operator` { #foreign-ternary-operator }

ternary operator

There is no `c ? a : b`; `if` is an expression.

**Example.** `let m = a > b ? a : b`.

**Fix.** `let m = if a > b { a } else { b }`.

**Look it up.** `agl explain foreign-ternary-operator`

## `foreign-async-await` { #foreign-async-await }

`async` or `await`

There is no `async` and no `await`. Effects are capabilities passed as values.

**Example.** `let r = await fetch(url)`.

**Fix.** call the function and pass it `Io`: `let r = fetch(io, url)`.

**Look it up.** `agl explain foreign-async-await`

## `foreign-unwrap-call` { #foreign-unwrap-call }

`.unwrap()` or `.expect(…)`

There is no `.unwrap()` and no `.expect(…)`: a value that may be absent or an error is taken apart, never assumed.

**Example.** `let port = parse(text).unwrap()`.

**Fix.** `match` on it, propagate it with `?`, or give an `Option` a default with `.or(…)`.

**Look it up.** `agl explain foreign-unwrap-call`

## `foreign-print-call` { #foreign-print-call }

macro or print call

There are no macros, and printing goes through a capability.

**Example.** `println!("hi")`.

**Fix.** `io.console.print("hi")`, or `io.log.info("hi")`.

**Look it up.** `agl explain foreign-print-call`

## `foreign-from-import` { #foreign-from-import }

import form

An import names a module, and its members are used through the module's qualifier. There is no selective import and no glob.

**Example.** `from std import string`, `use std::string::*`.

**Fix.** `import std.string`, then write `string.name`.

**Look it up.** `agl explain foreign-from-import`

## `foreign-statement-semicolon` { #foreign-statement-semicolon }

semicolon

A statement ends at the end of its line. There are no semicolons.

**Example.** `let x = 1;`.

**Fix.** remove the `;`. Two statements on one line go on two lines.

**Look it up.** `agl explain foreign-statement-semicolon`

## `foreign-bracket-index` { #foreign-bracket-index }

indexing with brackets

There is no `xs[i]`. Lookups that can fail return an `Option`.

**Example.** `xs[i] = 5`.

**Fix.** `xs.get(i)` to read, and the collection's update method to change.

**Look it up.** `agl explain foreign-bracket-index`

## `foreign-switch-case` { #foreign-switch-case }

`switch` or `case`

There is no `switch` and no `case`.

**Example.** `switch x { case 1: … }`.

**Fix.** `match x { 1 => …, _ => …, }`.

**Look it up.** `agl explain foreign-switch-case`

## `foreign-new-operator` { #foreign-new-operator }

`new` in an expression

Values are built by calling the constructor; there is no `new`.

**Example.** `new Point(x: 1, y: 2)`.

**Fix.** `Point(x: 1, y: 2)`.

**Look it up.** `agl explain foreign-new-operator`

## `foreign-arrow-lambda` { #foreign-arrow-lambda }

foreign lambda syntax

A function value is written `fn(x) { … }`. There is no `x => …`, `|x| …` or `lambda x:`.

**Example.** `xs.map(x => x + 1)`.

**Fix.** `xs.map(fn(x) { x + 1 })`.

**Look it up.** `agl explain foreign-arrow-lambda`

## `foreign-function-keyword` { #foreign-function-keyword }

foreign function keyword

Functions are declared with `fn`, not `func`, `def` or `function`.

**Example.** `def area(r):`.

**Fix.** `fn area(r: Float) -> Float { … }`.

**Look it up.** `agl explain foreign-function-keyword`

## `foreign-reference-pointer` { #foreign-reference-pointer }

reference or pointer syntax

Values are not references, and there are no bitwise operators, so `&` alone is not an operator. To let a callee change a value, mark `mut` at the parameter and at the call: `fn bump(n: mut Int)` and `bump(mut count)`. Logical and is `&&`.

**Look it up.** `agl explain foreign-reference-pointer`

## `foreign-string-plus` { #foreign-string-plus }

string concatenation with `+`

`String` has no `+`. Values are embedded with an `f` literal, and a list of strings is joined with `string.concat` or `string.join`.

**Example.** `"total: " + n`.

**Fix.** `f"total: {n}"`.

**Look it up.** `agl explain foreign-string-plus`

## `foreign-if-let` { #foreign-if-let }

`if let`

There is no `if let`. An early exit uses `guard let`; anything else uses `match`.

**Example.** `if let Some(x) = e { … }`.

**Fix.** `guard let Some(x) = e else { return … }`, or `match e { Some(x) => …, None => …, }`.

**Look it up.** `agl explain foreign-if-let`

## `foreign-iterator-method` { #foreign-iterator-method }

`.iter()`, `.collect()` or `.take(n)`

There are no iterators. A lazy sequence is a `Seq`: `xs.seq()` starts one, `.to_list()` ends one, and `.limit(n)` keeps the first `n` values.

**Example.** `xs.iter().take(3).collect()`.

**Fix.** `xs.seq().limit(3).to_list()`.

**Look it up.** `agl explain foreign-iterator-method`

## `foreign-yield-statement` { #foreign-yield-statement }

`yield`

There are no generators and no `yield`.

**Example.** `yield x`.

**Fix.** return a `Seq` built with `Seq.unfold`.

**Look it up.** `agl explain foreign-yield-statement`

## `foreign-interpolation-syntax` { #foreign-interpolation-syntax }

foreign interpolation or format syntax

Values are embedded with an `f` literal and `{expr}` placeholders. There is no `${x}`, `\(x)`, `format!`, `%` formatting, and there are no backtick strings.

**Example.** `` `cost ${price}` ``, `"%d" % n`, `format!("{}", x)`.

**Fix.** `f"cost {price}"`.

**Look it up.** `agl explain foreign-interpolation-syntax`

## `foreign-test-form` { #foreign-test-form }

foreign test form

A test is an ordinary private function whose name starts with `test_` and whose only parameter has type `Test`, conventionally named `t`, in a test file: a `*_test.agl` file beside the module's other files, or a file under `spec/`. There is no `test` block, no `expect`, no `#[test]` attribute, no `assert_eq!` and no `func TestX(t *testing.T)`.

**Example.** `test "adds" { expect add(1, 2) == 3 }`.

**Fix.** in `src/calc/calc_test.agl`, write `fn test_adds(t: Test) { t.equal(add(1, 2), want: 3) }`. `t.check(that: c, reason: "…")` checks what `equal` cannot say.

**Look it up.** `agl explain foreign-test-form`

## `foreign-endless-loop` { #foreign-endless-loop }

foreign endless loop

The loop with no condition is `for { }`. It repeats until a `break` or a `return` leaves it. There is no `loop` keyword, no `while (true)` and no `for (;;)`, and `while true` is not canonical (`format-loop-condition-redundant`).

**Example.** `loop { … }`.

**Fix.** `for { … }`.

**Look it up.** `agl explain foreign-endless-loop`

## `foreign-block-comment` { #foreign-block-comment }

block comment

There are no block comments. Comments are `//` to the end of the line; `///` documents the next item.

**Example.** `/* note */` is written `// note`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain foreign-block-comment`

## `foreign-grant-missing` { #foreign-grant-missing }

foreign item in a package the manifest does not grant

Foreign code sits outside every guarantee of the language, so it is off unless a human turns it on. A package may declare a `foreign fn` or a `foreign resource type` only when the root manifest lists it under `[grants] foreign`. The package is reported once, at its first foreign item. `agl.toml` is a protected path, so no tool adds the grant: a new grant shows in review.

A dependency that declares foreign items is reported in the root's `agl.toml`, at the `[dependencies]` entry through which the package is reached. It is granted by listing the root's handle for it: the dependency's own package name grants nothing, and neither do its own `[grants]`. A package reached only through another dependency is granted by declaring it directly under the root's `[dependencies]`, at the same location, and listing that handle.

**Example.** package `app` declares `foreign fn tick(native: Foreign) -> Int = "tick"`, and its `agl.toml` has no `[grants]` table.

**Fix.** if the foreign code is meant, add `[grants]` then `foreign = ["app"]` to `agl.toml`, or list the dependency's handle there; otherwise remove the foreign items.

**Look it up.** `agl explain foreign-grant-missing`

## `foreign-receiver-forbidden` { #foreign-receiver-forbidden }

foreign function takes `self`

A foreign function is not a method: it has no `self`. Its parameters map to C types, and a receiver has no C counterpart.

**Example.** `foreign fn len(self) -> Int = "len"`.

**Fix.** take the value as a named parameter, as in `foreign fn len(native: Foreign, b: Bytes) -> Int = "len"`.

**Look it up.** `agl explain foreign-receiver-forbidden`

## `foreign-capability-missing` { #foreign-capability-missing }

foreign function names no authority

C can do anything the process can, so a `foreign fn` names the authority its caller must hold. It takes a `Foreign`, got from `io.native` and not passed to C; or it takes a foreign resource type, lent or with `take`, which is already the authority to act on that one thing; or it is marked `@trusted_pure`, its author's word that it only computes a result from its arguments. Making a resource is an act, so a function that only returns one takes a `Foreign`. The rule holds in every package, whether or not the manifest grants foreign code.

**Example.** `foreign fn now_ms() -> Int = "now_ms"`.

**Fix.** take the capability, `foreign fn now_ms(native: Foreign) -> Int = "now_ms"`, and pass `io.native` at each call (`agl fix --review` adds the parameter). Write `@trusted_pure` above the function only when it reads nothing but its arguments and changes nothing but its `mut` ones.

**Look it up.** `agl explain foreign-capability-missing`

## `foreign-signature-type-invalid` { #foreign-signature-type-invalid }

parameter or result type that cannot cross to C

A foreign function's parameters and result map to C types, so only these may appear. A parameter is an integer type (`Int8` to `Int`, `UInt8` to `UInt64`, `c.Size`), `Float32`, `Float` or `Bool` by value; `Bytes`, `String` or `c.Str`, lent for the call; `mut Bytes`, which C fills; a foreign resource type of the package, lent or given away with `take`; or `Foreign`, which is not passed to C. No other capability may appear, `Io`, `TaskScope` and a capability type included, because nothing holds C to less than everything. The result is none, a by-value type, a foreign resource type, or `Option` of one, `None` when C returns `NULL`. Records, sums, collections, tuples, function values, other newtypes and refinements do not cross.

**Example.** `foreign fn sum(xs: List<Int>) -> Int = "sum"`, or `foreign fn name() -> String = "name"`.

**Fix.** pass what C can read, such as `Bytes` and a count, take `Foreign` in place of any other capability, or write a small C shim that takes the plain values and builds the structure.

**Look it up.** `agl explain foreign-signature-type-invalid`

## `foreign-symbol-invalid` { #foreign-symbol-invalid }

foreign symbol is not a C identifier

The text after `=` in a `foreign fn` or a `foreign resource type` is the C symbol the item binds: the function to call, or the function that abandons a resource. It must be a C identifier, a letter or underscore followed by letters, digits or underscores, so a typo or a stray space is caught here and not by the linker.

**Example.** `foreign fn bound(size: c.Size) -> c.Size = "ZSTD compressBound"`, or `foreign resource type Stream = ""`.

**Fix.** write the exact name the C library exports, as `"ZSTD_compressBound"`. For a C function whose name is not an identifier, or a macro, export a wrapper from the package's C shim and bind that.

**Look it up.** `agl explain foreign-symbol-invalid`
