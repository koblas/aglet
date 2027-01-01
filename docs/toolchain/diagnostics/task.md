<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `task` diagnostics

The `task` area covers channels and `Locked` contents. It has 4 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `task-locked-contents-invalid` { #task-locked-contents-invalid }

`Locked` contents hold a handle or a function

Values cannot form cycles, which is what lets reference counting free everything. A `Locked` cell can be shared between tasks, so if it could hold a handle (`Sender`, `Receiver`, `Locked`, `Reply`) or a function value, a cell could end up holding a handle to itself. Its contents must be plain data. A type parameter counts unless it is bounded by `Data`.

**Example.** `task.locked(io, tx)` where `tx` is a `Sender<Int>`, or `task.locked(io, fn(n: Int) -> Int { n })`.

**Fix.** keep the handle outside the cell and lock only the data, or bound the type parameter with `Data`.

**Look it up.** `agl explain task-locked-contents-invalid`

## `task-locked-value-stale` { #task-locked-value-stale }

change to a `Locked` that rests on an earlier look at it

Each call of `with` or `read` on a `Locked` has the cell to itself, and between two calls another task may change it. A `with` that changes the cell is an error when it rests on an earlier look at the same cell in the same body: it writes a value made from what was read, it is in a branch that what was read chose, or it follows an `if`, `match` or `guard` on what was read that can leave. A `with` whose literal changes nothing is a look, as a `read` is. Only the fields that were used count: a test of `now.enabled` and a change to `s.runs` do not meet.

No error is given when the `with` looks again and decides by that, when it returns what it found, or when the cell was made in the same body. A `with` that writes a value made from the old look must test against that look: `if sum != now { return false }`. Another test, such as `if sum >= max`, does not make the old value right.

**Example.** `let now = total.read(io)?` then `total.with(io, fn(mut sum) { sum = now + n })?`. Two tasks that both read 1 both write 1 + n, and one change is lost.

**Fix.** look and change in one `with`: `total.with(io, fn(mut sum) { sum = sum + n })?`. When work that needs `io` comes between, test inside the second `with` that the value is still the one the work began from.

**Look it up.** `agl explain task-locked-value-stale`

## `task-locked-read-split` { #task-locked-read-split }

`read` of a `Locked` right after a `with` that changed it

Between a `with` and the `read` after it another task may change the cell, so the `read` may give that task's value and not the one this task wrote. It is an error in the same body when nothing between the two can wait for another task. A log line and `io.clock.now()` do not wait. A `read` after a call that may wait is a new look, and so is one in a loop that the `with` is not in; a `read` of a cell made in the same body is accepted.

**Example.** `cell.with(io, fn(mut n) { n = n + 1 })?` then `return cell.read(io)`. Two tasks that call this can both get 2.

**Fix.** return the value from the `with`: end its literal with `return n`, and use what `cell.with(...)?` gives.

**Look it up.** `agl explain task-locked-read-split`

## `task-message-type-invalid` { #task-message-type-invalid }

channel message holds a `Receiver` or a function

Values cannot form cycles. A message that carried a `Receiver` or a function value could take a channel's own receiving end into its buffer, and the channel would keep itself alive. So a channel's message type holds no `Receiver` and no function value. A `Sender` may be sent. A type parameter counts unless it is bounded by `Data`.

**Example.** `task.channel<Receiver<Int>>(io, capacity: 1)`, or `task.channel<fn(Int) -> Int>(io, capacity: 1)`.

**Fix.** send plain data or a `Sender`, and give the receiving task its `Receiver` when it is spawned.

**Look it up.** `agl explain task-message-type-invalid`
