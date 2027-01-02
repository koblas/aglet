<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `call` diagnostics

The `call` area covers calls, arguments, `?`, unused values and union methods. It has 25 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `call-method-receiver-missing` { #call-method-receiver-missing }

method reached through a type or interface instead of a value

A method is called on a value, `x.method(…)`. Written through a type or an interface name, as `Money.add(…)`, it has no receiver. An associated function is called through its type, `Money.zero()`, not through an interface.

**Example.** `Money.add(a, b)` where `add` is a method of `Money`, or `Show.show(m)`.

**Fix.** call it on a value, `a.add(b)`. The safe fix does so.

**Look it up.** `agl explain call-method-receiver-missing`

## `call-function-receiver-forbidden` { #call-function-receiver-forbidden }

associated function or constant reached through a value

An associated function or constant belongs to its type, not to one of its values, and has no receiver. It is written through the type, `T.name`, and not through a value, `x.name`.

**Example.** `price.zero()` where `zero` is an associated function of `Money`.

**Fix.** write it through the type, `Money.zero()`.

**Look it up.** `agl explain call-function-receiver-forbidden`

## `call-type-argument-mismatch` { #call-type-argument-mismatch }

wrong number of type arguments at a call

A call may write its type arguments, as in `f<Int>(…)`, and then it gives as many as the function declares. A function that declares none takes none, and `find_cause` takes exactly one: the type to look for.

**Example.** `first<Int, String>(xs)` where `first` has one type parameter, or `find_cause()` with no type argument.

**Fix.** write the right number of type arguments, or leave them out and let them be inferred.

**Look it up.** `agl explain call-type-argument-mismatch`

## `call-arguments-mismatch` { #call-arguments-mismatch }

arguments do not match the callee's parameters

A call must match its function's parameters in number, label and position: each labeled parameter is named at the call, positional ones are given in order, and no argument is missing or extra. The diagnostic shows the signature the call is checked against.

**Example.** `area(1, 2)` where `area(side: Int)`, or `area()` with the argument left out.

**Fix.** give one argument for each parameter, with its label if the parameter has one. A constructor with two or more fields takes each by label; when its arguments are all positional, one per field, the fix labels them. A record update `Config(port: 8080, ..base)` writes some fields of a record, by label and in declaration order; a function, a variant, a newtype and a resource type take no `..base`.

**Look it up.** `agl explain call-arguments-mismatch`

## `call-update-rest-unused` { #call-update-rest-unused }

record update writes every field

A record update `Config(port: 8080, ..base)` takes from `base` the fields that are not written. When every field is written there is nothing left to take, so the base has no use and the call is a plain constructor call. An update of a record with one field always writes every field.

**Example.** `Config(port: 1, host: "h", ..base)` where `Config` has only the fields `port` and `host`.

**Fix.** remove `, ..base`; or remove the fields that should come from the base. The first is not applied by itself when the base is computed, because the computation may have an effect, or when the record is generic, because the base may decide its type arguments.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain call-update-rest-unused`

## `call-attribute-arguments-mismatch` { #call-attribute-arguments-mismatch }

wrong or missing attribute arguments

Each attribute takes the arguments its table gives, as constants. `@deprecated` takes nothing or one plain string literal, its message. `@noalloc`, `@notrap` and `@trusted_pure` take nothing. `@budget` takes one or more of `time:` (a `Duration`), `allocs:`, `bytes:` and `copied:` (each an `Int`), each once, and a bench must have one. Empty parentheses are never written.

**Example.** `@deprecated()`, `@budget(speed: 5)`, `@budget(time: 5)`, or a bench with no `@budget`.

**Fix.** write the arguments the attribute takes, as in `@budget(time: time.ms(5), allocs: 0)`.

**Look it up.** `agl explain call-attribute-arguments-mismatch`

## `call-mode-marker-mismatch` { #call-mode-marker-mismatch }

`mut` or `take` marker at a call differs from the parameter's mode

A parameter is taken by read, by `mut` or by `take`, and the call repeats a non-read mode in front of the argument. The marker and the parameter's mode must agree: a marker on an argument for a read parameter, or no marker for a `mut` or `take` parameter, is an error. A method's receiver is written before the dot and takes no marker.

**Example.** `bump(n)` where `bump(mut n: Int)`, `show(mut n)` where `show(n: Int)`, or `mut xs.push(1)`.

**Fix.** mark the argument as the parameter is declared (`bump(mut n)`), or drop a marker the parameter does not ask for.

**Look it up.** `agl explain call-mode-marker-mismatch`

## `call-value-not-callable` { #call-value-not-callable }

called value is not a function

Only a function value can be called with `(…)`. Calling anything else, such as a number, a string or a record, has no function to run.

**Example.** `let n = 3` then `n(1)`.

**Fix.** call a function, or drop the parentheses to use the value itself.

**Look it up.** `agl explain call-value-not-callable`

## `call-type-argument-missing` { #call-type-argument-missing }

type argument of a call cannot be inferred

A type argument is inferred from the call's arguments and the type its result is used at. When neither decides it, as for a generic function whose type parameter appears in no argument, or `t.forall`, the call must write it.

**Example.** `let v = make()` where `make<T>() -> List<T>` and nothing says what `T` is.

**Fix.** write the type argument, as in `make<Int>()`, or give the result an annotation.

**Look it up.** `agl explain call-type-argument-missing`

## `call-method-ambiguous` { #call-method-ambiguous }

method declared by two bounds with different signatures

A type parameter has the methods of its bounds. Two bounds that declare a method with one signature declare one method; when their signatures differ, the call does not say which one it means.

**Example.** `x.name()` where `T: Named + Coded`, and `name` returns `String` in one and `Int` in the other.

**Fix.** rename one of the methods, or drop a bound.

**Look it up.** `agl explain call-method-ambiguous`

## `call-positional-type-duplicate` { #call-positional-type-duplicate }

two positional parameters share a type

Positional parameters are told apart by type, so two of them must not have the same declared type; a call could swap them unseen. The receiver does not count.

**Example.** `fn span(start: Int, end: Int)`.

**Fix.** label one or both after `;`: `fn span(start: Int; end: Int)`, called `span(0, end: 9)`.

**Look it up.** `agl explain call-positional-type-duplicate`

## `call-bool-label-missing` { #call-bool-label-missing }

unlabeled `Bool` parameter

A `Bool` argument says nothing at the call site, so a `Bool` parameter is labeled.

**Example.** `fn render(page: Page, compact: Bool)` called `render(p, true)`.

**Fix.** `fn render(page: Page; compact: Bool)`, called `render(p, compact: true)`.

**Look it up.** `agl explain call-bool-label-missing`

## `call-propagate-operand-invalid` { #call-propagate-operand-invalid }

`?` on a value that is not an `Option` or a `Result`

`expr?` unwraps a `Result` and returns its `Err` from the enclosing function, or unwraps an `Option` and returns `None`. Its operand must be one of those two.

**Example.** `let n = count(xs)?` where `count` returns `Int`.

**Fix.** drop the `?`, or make the operand an `Option` or a `Result`.

**Look it up.** `agl explain call-propagate-operand-invalid`

## `call-propagate-context-invalid` { #call-propagate-context-invalid }

`?` outside a function, closure or test

`?` returns early from the code around it, so it needs an enclosing function, closure or test. At the top of a file, or in a constant, there is nothing to return from.

**Example.** `let v = lookup(k)?` as a top-level constant.

**Fix.** move the code into a function, or use `match` on the value.

**Look it up.** `agl explain call-propagate-context-invalid`

## `call-propagate-result-mismatch` { #call-propagate-result-mismatch }

`?` does not fit the function's result

`?` on a `Result` returns its `Err` and on an `Option` returns `None`, so the enclosing function or closure must return a `Result` or an `Option` respectively. The two do not mix, and a function that returns neither cannot use `?`. A closure that uses `?` on both is the same mistake.

**Example.** `let v = lookup(k)?` where `lookup` returns an `Option` and the function returns a `Result`, or `?` in a function that returns `Int`.

**Fix.** `match` on the value, or convert it: `lookup(k).ok_or(NotFound)?`, or change the function's result.

**Look it up.** `agl explain call-propagate-result-mismatch`

## `call-propagate-error-mismatch` { #call-propagate-error-mismatch }

`?` can return an error the function's error set lacks

`expr?` on a `Result` returns its `Err` from the enclosing function, whose error set must include every member of the error type. An error the set does not include has nowhere to go.

**Example.** `parse(s)?` where `parse` can fail with `ParseError` and the function returns `Result<Int, IoError>`.

**Fix.** widen the function's error set to include the missing error, or handle it with `match`.

**Look it up.** `agl explain call-propagate-error-mismatch`

## `call-value-unused` { #call-value-unused }

value is computed and never used

An expression statement must have type `()` or `Never`. A value that is computed and dropped is almost always a mistake, and a `Result` that is dropped is an error that goes unseen.

**Example.** `count(xs)` on a line of its own.

**Fix.** use the value, or discard it on purpose with `let _ = count(xs)`. A `Result` must be handled with `?` or `match`.

**Look it up.** `agl explain call-value-unused`

## `call-return-missing` { #call-return-missing }

final expression of a statement body is never used

The final expression of a function or closure body that contains any statement is an expression statement too: such a body returns with `return`, and only a body that is a single expression returns that expression.

**Example.** `fn total(xs: List<Int>) -> Int { let n = sum(xs)` then `n }`.

**Fix.** write `return n` (the fix does).

**Look it up.** `agl explain call-return-missing`

## `call-discard-forbidden` { #call-discard-forbidden }

`let _ =` discards a `Result`, error, resource or task

`let _ = expr` discards a value on purpose, but not a `Result` (its error would vanish), a resource (it must be finished) or a task. Outside a test file it also may not discard the error that `Err(e)` or `else e` bound, or the answer of `is_ok` or `is_err`.

**Example.** `let _ = save(io, doc)`.

**Fix.** `save(io, doc)?`, or `match` on the result and name the errors that may be dropped.

**Look it up.** `agl explain call-discard-forbidden`

## `call-result-ok-forbidden` { #call-result-ok-forbidden }

`Result.ok` outside a test file

`r.ok()` turns every error into `None`, so a failure that matters looks like a value that is absent. Only a test file may call it.

**Example.** `let port = read_port(io).ok()`.

**Fix.** pass the error on with `?`, or `match` on the result and name the errors that mean there is no value: `Err(fs.NotFound(_)) => None`.

**Look it up.** `agl explain call-result-ok-forbidden`

## `call-release-todo-forbidden` { #call-release-todo-forbidden }

`todo` in a release build

`todo` stands for code not written yet. It type-checks anywhere, and `agl run` traps when it reaches one, but `agl build --release` rejects every `todo` in the package's files, also one that `main` never reaches, one in a test and one in a doc comment's example.

**Example.** `None => todo` in a `match`, built with `agl build --release`.

**Fix.** write the code it stands for. Until then `agl run` runs the rest.

**Look it up.** `agl explain call-release-todo-forbidden`

## `call-cause-type-unreachable` { #call-cause-type-unreachable }

`find_cause` looks for a type that cannot occur

`e.find_cause<T>()` returns the first value of type `T` inside `e`: `e` itself, then the fields of the variant or record it holds, depth first, through `Option` fields but not into collections. When no value of type `T` can occur inside `e`'s declared type, the search could never succeed.

**Example.** `failure.find_cause<inventory.Error>()` where no variant of `failure`'s type holds an `inventory.Error`.

**Fix.** search for a type the error can carry, or carry the cause in a field of the error type.

**Look it up.** `agl explain call-cause-type-unreachable`

## `call-union-method-missing` { #call-union-method-missing }

a union member lacks the interface of the called method

A method of an interface may be called on a union value only when every member of the union implements that interface: the call is a `match` the compiler writes. A member's own method of the same name does not count without an `impl`.

**Example.** `failure.retry_after()` where `failure: StockError | PriceError` and only `StockError` implements `Retryable`.

**Fix.** write `impl Retryable for PriceError`, or `match` on the union and handle each member yourself.

**Look it up.** `agl explain call-union-method-missing`

## `call-union-signature-mismatch` { #call-union-signature-mismatch }

interface method's signature differs by union member

A method called on a union must read the same for every member: it may take `Self` only as its receiver, and its signature must not change with the interface's type arguments each member implements it with.

**Example.** `e.into()` where `e: Coin | Tag`, `Coin` implements `Into<Int>` and `Tag` implements `Into<String>`: it would return `Int` for one member and `String` for the other.

**Fix.** `match` on the union and call the method on each member yourself.

**Look it up.** `agl explain call-union-signature-mismatch`

## `call-arguments-overlapping` { #call-arguments-overlapping }

overlapping `mut` or `take` arguments

A call may change or give away a variable through one argument only, and must not read it through another at the same time: the callee would see two names for one place. Overlap is judged by the root variable, so two fields of one variable overlap. A read argument counts only when it is itself a place: `f(mut xs, xs.len())` reads before the call. The receiver of a `mut self` or `take self` method counts as a `mut` or `take` argument. A sub-expression that changes a variable while it is evaluated, by passing it `mut` or `take` to a nested call, giving it away in any other way (into a constructor, a tuple or a `let`) or assigning it, must be the only one that uses that variable wherever sub-expressions run in sequence: a call's arguments, receiver or computed callee, an operator's operands, a list's or tuple's elements, an f-literal's placeholders, a `for` range's bounds. So no variable's value depends on the order they run in.

**Example.** `swap(mut x, y: mut x)`, `bump(mut p.a, by: p.b)`, `v.merge(v)` where `merge` takes `mut self`, `pair(h, b: take h)`, `plus(c, bump(mut c))`, `g(bump(mut c), bump(mut c))`, `c.n + bump(mut c)` or `lend(h, b: Holder(h).done())`.

**Fix.** copy the value first, `let old = v` then `v.merge(old)`. A resource cannot be copied: pass it once. For a nested change, bind the inner call with `let` first: `let k = bump(mut c)` then `plus(c, k)`.

**Look it up.** `agl explain call-arguments-overlapping`
