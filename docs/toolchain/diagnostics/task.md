<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `task` diagnostics

The `task` area covers channels and `Locked` contents. It has 2 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `task-locked-contents-invalid` { #task-locked-contents-invalid }

`Locked` contents hold a handle or a function

Values cannot form cycles, which is what lets reference counting free everything. A `Locked` cell can be shared between tasks, so if it could hold a handle (`Sender`, `Receiver`, `Locked`, `Reply`) or a function value, a cell could end up holding a handle to itself. Its contents must be plain data. A type parameter counts unless it is bounded by `Data`.

**Example.** `task.locked(io, tx)` where `tx` is a `Sender<Int>`, or `task.locked(io, fn(n: Int) -> Int { n })`.

**Fix.** keep the handle outside the cell and lock only the data, or bound the type parameter with `Data`.

**Look it up.** `agl explain task-locked-contents-invalid`

## `task-message-type-invalid` { #task-message-type-invalid }

channel message holds a `Receiver` or a function

Values cannot form cycles. A message that carried a `Receiver` or a function value could take a channel's own receiving end into its buffer, and the channel would keep itself alive. So a channel's message type holds no `Receiver` and no function value. A `Sender` may be sent. A type parameter counts unless it is bounded by `Data`.

**Example.** `task.channel<Receiver<Int>>(io, capacity: 1)`, or `task.channel<fn(Int) -> Int>(io, capacity: 1)`.

**Fix.** send plain data or a `Sender`, and give the receiving task its `Receiver` when it is spawned.

**Look it up.** `agl explain task-message-type-invalid`
