<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `capability` diagnostics

The `capability` area covers where a capability or task may be stored. It has 2 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `capability-storage-forbidden` { #capability-storage-forbidden }

capability or task stored

Capabilities (`Io`, `Clock`, `Fs`, …, `Test`) and tasks are second-class: they may be a parameter, a `let` binding, an argument, or the direct result of a named function, but not a field, a newtype, a tuple element, a collection element, a type argument, a `var`, a closure's result, or a channel message. This keeps every capability on the stack of the scope that created it; a closure outlives the call that made it.

**Example.** `type Service = { io: Io }`, `type Key = new Net`, `List<Clock>`, `var c = clock`, `Some(io)`, `fn(i: Io) -> Io { i }`.

**Fix.** pass the capability as a parameter where it is needed.

**Look it up.** `agl explain capability-storage-forbidden`

## `capability-part-invalid` { #capability-part-invalid }

part of a capability type that is not a capability

A capability type names the capabilities a function, a task or `main` receives in place of the whole `Io`. Each part has one capability as its type: `Clock`, `Log`, `Rand`, `Env`, `Proc`, `Fs`, `FsRead`, `FsAdd`, `Net`, `NetConnect`, `NetListen`, `Console`, `ConsolePrint` or `Foreign`. `Io`, `TaskScope`, a `Group`, a second capability type, and any type that is no capability are not parts.

**Example.** `capability type Job = { io: Io, count: Int }`.

**Fix.** name the capabilities the code uses, as in `capability type Job = { files: FsRead, log: Log }`, and pass a plain value as a parameter of its own. Every capability type opens task groups and has `scope` without a part for it.

**Look it up.** `agl explain capability-part-invalid`
