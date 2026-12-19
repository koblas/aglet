<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `resource` diagnostics

The `resource` area covers linearity: resources finished, given away or lent. It has 12 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `resource-storage-forbidden` { #resource-storage-forbidden }

resource in a `var`, a constant, a collection, a message, a plain record field or a type argument

A resource is linear: it has one owner, which is a parameter, a `let` binding, a function's result (alone or inside `Result` or `Option`), a tuple element, or a field of another resource type. A `var`, a constant, a collection element, a channel message, a field of a type that is not a resource type, and a type argument other than `Option` and `Result` would let it be copied or lost.

**Example.** `var h = open(path)`, `let h: fs.File = …` at module level, `[h]`, a parameter `files: List<fs.File>`, `type Bag = { file: fs.File }`, or `dup(h)` where `fn dup<T>(x: T) -> (T, T)`.

**Fix.** bind it with `let`, declare the holding type `resource type`, and handle each resource on its own.

**Look it up.** `agl explain resource-storage-forbidden`

## `resource-wrapped-call-forbidden` { #resource-wrapped-call-forbidden }

method called on an `Option` or `Result` that holds a resource

An `Option` or `Result` that holds a resource can only be matched or propagated with `?`. Calling a method on it would copy or drop the resource without the owner knowing.

**Example.** `open(path).is_ok()` or `r.map(fn(f) { ... })` where `r: Result<fs.File, E>`.

**Fix.** take the resource out with `match` (or `?`) and call the method on the resource or the plain value.

**Look it up.** `agl explain resource-wrapped-call-forbidden`

## `resource-value-not-finished` { #resource-value-not-finished }

resource not finished

A resource releases itself: at the end of its scope, unfinished, it runs its abandon action (a reader closes, a transaction rolls back). A type that could lose data that way declares `requires` and its finishing methods, as `stream.Writer` does with `requires finish`. A value of such a type, or one that holds such a value, must be finished on every path that falls off the end of its scope or returns: by a finishing method, a `defer` of one, returning it, or giving it away with `take`. A path that leaves through `?`, a trap or `todo` abandons it instead. A `_` pattern that matches one drops it unfinished.

**Example.** `let out = files.create(path)?` on a path that returns without `out.finish()`.

**Fix.** `defer out.finish()?` where it is created, or finish it on that path, return it, or pass it on with `take out`.

**Look it up.** `agl explain resource-value-not-finished`

## `resource-value-consumed` { #resource-value-consumed }

resource used after it was given away

Passing a resource with `take`, calling a `take self` method on it, returning it, binding it or storing it gives it away: the old name is dead, and a resource has one owner.

**Example.** `close(take h)` followed by `h.size()`.

**Fix.** use the value before giving it away, or keep it and pass it by read.

**Look it up.** `agl explain resource-value-consumed`

## `resource-take-target-invalid` { #resource-take-target-invalid }

`take self` on a type that is not a resource or task

A receiver written `take self` consumes the value, which only a resource type or a task needs. Any other value is read with `self` or changed with `mut self`.

**Example.** `impl Counter { fn finish(take self) -> Int { … } }`, where `Counter` is a plain record.

**Fix.** write `self`. A type implementing an interface whose method takes `take self` must itself be a resource or a task.

**Look it up.** `agl explain resource-take-target-invalid`

## `resource-loan-consumed` { #resource-loan-consumed }

lent resource finished or given away

A resource passed by read is lent: the caller still owns it, and finishes it. The callee may use it, but must not finish it (a `take self` method), give it away with `take`, bind it with `let` or return it. This holds for a read or `mut` parameter, a read or `mut` `self`, a part a pattern binds of one, and any resource field reached through one.

**Example.** `fn shut(h: Handle) { h.close() }`, or `self.file.close()` in a method that takes `self`.

**Fix.** take the parameter with `take` (`h: take Handle`, `take self`), and pass it with `take` at each call.

**Look it up.** `agl explain resource-loan-consumed`

## `resource-requires-type-invalid` { #resource-requires-type-invalid }

`requires` on a type that is not a resource

Only a resource type has `take self` methods that finish it, so only a resource type can declare `requires`. A plain type has nothing to finish.

**Example.** `type Tx requires commit` (no `resource`).

**Fix.** declare the type a resource type, as in `resource type Tx requires commit`, or remove `requires`.

**Look it up.** `agl explain resource-requires-type-invalid`

## `resource-requires-method-duplicate` { #resource-requires-method-duplicate }

`requires` names a method twice

`requires` lists the methods that finish a resource type, and each name is listed once.

**Example.** `resource type Tx requires commit | commit`.

**Fix.** remove the second name.

**Look it up.** `agl explain resource-requires-method-duplicate`

## `resource-requires-method-unknown` { #resource-requires-method-unknown }

`requires` names a method the type does not have

Each name after `requires` is a method of the type, declared in its methods or given by an `impl` for it.

**Example.** `resource type Tx requires commit | close` where `Tx` has no `close`.

**Fix.** declare the method on the type, or remove the name from `requires`.

**Look it up.** `agl explain resource-requires-method-unknown`

## `resource-requires-method-invalid` { #resource-requires-method-invalid }

`requires` names a method that does not take `take self`

Each name after `requires` is a method that finishes the type, so it takes `take self`. A method that takes plain `self`, or an associated function with no `self`, does not finish the type.

**Example.** `resource type Tx requires commit` where `commit` takes `self`.

**Fix.** give the method a `take self` receiver, or name a different method.

**Look it up.** `agl explain resource-requires-method-invalid`

## `resource-defer-target-invalid` { #resource-defer-target-invalid }

`defer` of something that is not a call

`defer` states, where a resource is acquired, the one call that finishes it; the call runs when the enclosing block exits normally, in reverse order of the `defer`s. It takes exactly one call, optionally with a trailing `?`, which makes an `Err` from the call the function's result. A name, an operator, an `if`, a constructor such as `Some(x)` or a field read after the call is not a call.

**Example.** `defer out`, `defer if ok { tx.commit() } else { tx.rollback() }`, `defer out.finish()?.size`.

**Fix.** write the finishing call itself, `defer out.finish()?`; for a choice between calls, make it at the end of the block instead of in a `defer`.

**Look it up.** `agl explain resource-defer-target-invalid`

## `resource-requires-missing` { #resource-requires-missing }

resource type holds a field that requires finishing but declares no requires

A value whose type declares `requires` must be finished, and so must anything that holds it. A resource type that has such a field, or a variant carrying one, declares `requires` itself, naming the `take self` methods that finish it, and each of those finishes the field. A tuple, `Option` or `Result` holding such a value carries the obligation with no declaration.

**Example.** `resource type Upload = { out: stream.Writer<fs.File>, name: String }`.

**Fix.** `resource type Upload requires finish = { … }`, with `fn finish(take self)` finishing `out`.

**Look it up.** `agl explain resource-requires-missing`
