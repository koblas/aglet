<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `select` diagnostics

The `select` area covers `select` arms and guards. It has 5 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `select-arm-invalid` { #select-arm-invalid }

select arm is not a direct recv or send

A `select` makes exactly one of the channel operations written in its arms, so each arm's expression must end in a direct call to `recv` on a `Receiver` or `send` on a `Sender`. A helper that calls `recv` inside it, a `?` after the call, or a method of the same name on another type is not one.

**Example.** `x = inbox.recv(io)? => …`, `x = next(inbox, io) => …`, `x = items.first() => …`.

**Fix.** write the channel call itself as the arm's expression, `x = inbox.recv(io) => …`, and handle the value in the arm's body.

**Look it up.** `agl explain select-arm-invalid`

## `select-else-missing` { #select-else-missing }

`select` with every arm guarded has no `else` arm

An `else` arm runs when every other arm of a `select` is off, which only a false guard does. So `else` is required when every arm has a guard, for the case that every guard is false.

**Example.** `select { x = a.recv(io) if open => ... }`.

**Fix.** add `else => ...` to handle the case where every guard is false.

**Look it up.** `agl explain select-else-missing`

## `select-else-unreachable` { #select-else-unreachable }

`select` `else` arm can never run

An `else` arm runs when every other arm of a `select` is off, which only a false guard does. When some arm has no guard it is always on, so the `else` arm could never run.

**Example.** `select { x = a.recv(io) => ..., else => ... }`.

**Fix.** remove the `else` arm, or guard every other arm.

**Look it up.** `agl explain select-else-unreachable`

## `select-channel-arm-missing` { #select-channel-arm-missing }

`select` has no channel arm

A `select` waits on channel operations and makes one of them, so it needs at least one arm that is a `recv` or a `send`. With none it would never make a call: `select {}` waits for nothing, and `select { else => x, }` is only `Ok(x)`.

**Example.** `select {}`, `select { else => 0, }`.

**Fix.** add the channel arms the `select` waits on, or write the value without a `select`.

**Look it up.** `agl explain select-channel-arm-missing`

## `select-guard-not-pure` { #select-guard-not-pure }

select guard is not pure

A guard decides whether an arm is on before any channel operation is made, so it must be pure: it names no capability, no task and no resource. A guard that did I/O, or read a resource, would act even when its arm is not chosen.

**Example.** `x = a.recv(io) if io.clock.now() > start => …`, or `x = a.recv(io) if ready(io) => …`.

**Fix.** compute the condition before the `select`, into a `Bool` local, and name that local in the guard.

**Look it up.** `agl explain select-guard-not-pure`
