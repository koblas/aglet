<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `capability` diagnostics

The `capability` area covers where a capability or task may be stored. It has 1 diagnostic. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `capability-storage-forbidden` { #capability-storage-forbidden }

capability or task stored

Capabilities (`Io`, `Clock`, `Fs`, …, `Test`) and tasks are second-class: they may be a parameter, a `let` binding, an argument, or the direct result of a named function, but not a field, a newtype, a tuple element, a collection element, a type argument, a `var`, a closure's result, or a channel message. This keeps every capability on the stack of the scope that created it; a closure outlives the call that made it.

**Example.** `type Service = { io: Io }`, `type Key = new Net`, `List<Clock>`, `var c = clock`, `Some(io)`, `fn(i: Io) -> Io { i }`.

**Fix.** pass the capability as a parameter where it is needed.

**Look it up.** `agl explain capability-storage-forbidden`
