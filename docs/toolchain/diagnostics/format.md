<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `format` diagnostics

The `format` area covers a file that `agl fmt` would change. It has 7 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `format-file-not-canonical` { #format-file-not-canonical }

not in canonical form

Every file has one layout, the one `agl fmt` prints (spec section 14): two-space indent, 100 columns, imports sorted with `std` first, one blank line between items, a list on one line when it fits and otherwise one element per line with a trailing comma, no redundant parentheses. The diagnostic points at the first place the file differs.

**Example.** `fn f(a:Int)->Int{a}`.

**Fix.** run `agl fmt`, or `agl fix`, which applies this diagnostic's safe fix.

**Look it up.** `agl explain format-file-not-canonical`

## `format-conversion-redundant` { #format-conversion-redundant }

conversion to the type the value already has

A conversion `T(x)` whose argument already has type `T` converts nothing, and canonical form leaves it out.

**Example.** `let n: Int = 1\nlet m = Int(n)`.

**Fix.** remove the conversion, `let m = n`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only.

**Look it up.** `agl explain format-conversion-redundant`

## `format-literal-conversion-redundant` { #format-literal-conversion-redundant }

conversion of a literal; the type belongs on the binding

A literal is not converted. Where a conversion only gives a literal its type, the type is written on the binding, or the context gives it.

**Example.** `let x = Float(1)`.

**Fix.** write the type on the binding, `let x: Float = 1`. Where the conversion is the whole value of a binding, the safe fix does so; elsewhere let the context give the literal its type.

**Look it up.** `agl explain format-literal-conversion-redundant`

## `format-loop-condition-redundant` { #format-loop-condition-redundant }

`while true` instead of `for`

The loop with no condition is `for { }`. A `while` whose condition is the literal `true` says the same thing with a condition that is never false, and canonical form leaves it out.

**Example.** `while true { … }`.

**Fix.** `for { … }`. `agl fix` applies this diagnostic's safe fix, which keeps a label; `agl fmt` changes layout only.

**Look it up.** `agl explain format-loop-condition-redundant`

## `format-return-redundant` { #format-return-redundant }

body that is only `return e`

A function's or a closure's body that is only `return e` returns `e` without the keyword: the final expression of a body with no other statement is its result.

**Example.** `fn double(n: Int) -> Int { return n * 2 }`.

**Fix.** `fn double(n: Int) -> Int { n * 2 }`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only. A `return` inside an `if`, a `match` arm or a longer body stays.

**Look it up.** `agl explain format-return-redundant`

## `format-negated-test-redundant` { #format-negated-test-redundant }

negated `Option` or `Result` test

`Option` has `is_some` and `is_none`, and `Result` has `is_ok` and `is_err`, so a test is never negated with `!`: the other test says it directly.

**Example.** `!x.is_some()`.

**Fix.** `x.is_none()`. `agl fix` applies this diagnostic's safe fix; `agl fmt` changes layout only. A type's own `is_some` is not one of these.

**Look it up.** `agl explain format-negated-test-redundant`

## `format-element-copy-redundant` { #format-element-copy-redundant }

item taken out of a collection, changed and put back

`get` gives a copy of an item, so changing a collection in that copy and putting it back copies the collection whole each time. `update` changes the item where it sits. This is reported where the get, the changes and the put stand next to each other and name the same collection and key.

**Example.** `var g = m.get(k)?`, `g.push(x)`, `m.insert(k, g)` on three lines.

**Fix.** `m.update(k, fn(mut g) { g.push(x) })?`. `update` gives `None` for a missing key or index, so a `get` with `.or([])` becomes `if !m.has(k) { m.insert(k, []) }` before it. `agl fix` applies the safe fix. It is a review fix when a trap between the get and the put could leave the collection in another state than before, or when the item can hold a handle or a function value.

**Look it up.** `agl explain format-element-copy-redundant`
