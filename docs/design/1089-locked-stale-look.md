# 1089: reject acting on a stale look at a shared `Locked`

**Implements:** DOC-SPEC 11 (new rule under "Shared state"), 14 (two new names in the `task` row). **Pitfalls:** IMP-15, IMP-23. **Status:** built. The user approved the spec text on 31 Dec 2026; it is applied once this is built

## Scope

Two errors about two openings of one shared cell in one body. An *opening* is a call of `Locked.with` or `Locked.read`. Each opening is atomic; two are not. The rule needs one body only (INV-4), and reports only shapes with a simple rewrite in one `with`. A claim, then work, then a release is two changes, needs `io` in between, and is accepted.

## Design

**Body.** A function body, or a closure literal's body. Each is judged alone: an opening inside a nested literal belongs to that literal and is nothing to the body around it, so the repair after `io.isolate` (DOC-SPEC 11) is accepted.

**Cell.** The receiver is a name or a field path of one, compared as `path_names` does, after following `let` names bound to a bare name or path (`let same = total`). It is *own*, and never reported, when its root name is bound in this body by an initializer that calls `task.locked` outside a nested literal (`let c = task.locked(io, 0)`, `let s = Shared(cell: task.locked(io, 0), name: "a")`). A name bound by `let` to any other call's result (`let c = Counter.fresh(io)`), or to a record built from an own cell's name, is *unknown* and is not reported either. Inside a literal written directly as the argument of `isolate`, `within` or `shielded`, which run in the calling task, a captured name keeps what it is outside. Every other cell is shared: a parameter, `self`, a pattern's name, and a capture of any other literal.

**Look.** A `read`, or a `with` whose literal never changes its parameter (no assignment to it or a field, no `mut` receiver or argument rooted at it). A `with` that changes is not a look: what it returns was decided together with the change.

**Seen locals.** A local is *seen* from a look when the value it is bound to or assigned holds the look or a seen local, outside nested literals: `let`, `var`, `=`, and the names of a `match`, `guard`, `while let` or `for` pattern over such a value. One pass in source order, with no back edge. An assignment of something else clears it for the rest of that assignment's block. `x.f = now` and `xs.push(now)` do not make `x` seen.

**Parts.** A seen local carries the parts of the cell's value it was made from, as field paths: `let now = c.read(io)?` is the whole value, `now.url` and `let u = c.read(io)?.url` are `url`, and a value made from several uses carries all their parts, through any call (`work(io, u)?` is made from `url`). A method call on a part, an index or a pattern stays at that part. A change has parts too: the field paths of the parameter it assigns, or uses as a `mut` receiver or argument. A use of a look *meets* a change when one of its paths equals, or is a prefix of, one of the change's, or the other way round. Only a use that meets a change of the literal counts below, so testing `now.enabled` and then changing `s.runs` is accepted.

**Calls that can wait.** For ways 2 and 3 below, the result of a call that can wait is not made from its arguments: `if work(io, id)? { … }` tests the work, not the look. For way 1 it is.

**In the literal.** A `let` or `var` of the literal is tracked in the same way, for two facts: made from a seen local, and made from the parameter. `let next = now + n`, `sum = next` is an overwrite; `let next = sum + now`, `sum = next` is not.

**`task-locked-value-stale`.** Reported at a later changing `with` on the same cell, given a literal (directly, or through a `let` name bound to one), when one of these holds:

1. *Overwrite.* The literal assigns its parameter, or a field path of it, a value made from a seen local and not from the parameter: `sum = now + n`. So does a call of `insert` on a `Map` or `SortedMap`, or `replace` on a `List`, whose last argument is such a value: `all.insert(k, now + 1)`. `s.remove(id)` and `sum = sum + now` are not overwrites.
2. *Branch.* The `with` sits in a block or arm of an `if`, `match` or `while` whose condition, scrutinee or arm guard holds a look or a seen local.
3. *Early exit.* An earlier statement of the block the `with` is in, or of one around it, is an `if`, `match` or `guard` whose condition or scrutinee holds a look or a seen local and which has a `return`, `break`, `continue` or a call of type `Never` in a branch, outside nested literals.

A `match` or `guard` straight on a look's `Result` (no `?`) tests for `Cancelled`, not the value: it is not itself a branch or an exit, and its `Ok` names are seen.

*Decided again*, not reported by 2 or 3, and it ends the hold of every earlier look at that cell for later openings by 2 and 3, since they rest on what it decided, as far as the look was at a part it changed and it ran on every path there: the first statement or expression of the literal that touches the parameter is an `if`, `match`, `guard` or `while` that reads it in its condition or scrutinee, (names in the condition's own closures count, and a `for` whose body does so counts), and every change is inside that statement or, when it can leave the literal, after it. For 1 the condition must also name a seen local (`if n != old { return false }`). Also not reported by 2 or 3: the call's value is used and every value the literal returns is made from the parameter, as in `match queue.with(io, fn(mut q) { q.pop() })? { … }`; such a `with` ends the hold of earlier looks in the same way.

**`task-locked-read-split`.** A `read` that follows a changing `with` on the same shared cell in the same block, or in a block nested in it that is no loop's body or header, with nothing between them that can wait. *Can wait*: a call with a second-class or resource argument or receiver, except an opening, a method of `Log` and `Clock.now` (TK-3). Parts apply here too: a read used at once as a field path that the `with` did not change (`c.read(io)?.url`) is not reported. The read may hold another task's change, and the `with` could have returned the value. A `with` in a nested block and a `read` after it is a miss.

**One report.** A `read` that a reported stale change rests on is not reported as split.

**Where.** A new pass `infer/locked.rs` over each body, called from `finish` after the type and linearity errors are known; it skips a body that has an error in it. Methods are told by `StdFact`, never by name text.

## Errors and recovery

| Name | Message | Fix |
| --- | --- | --- |
| `task-locked-value-stale` | this change to `total` rests on an earlier look at it, and another task may change it in between: look and change in one `with` | none: the merge is a rewrite |
| `task-locked-read-split` | another task may change `current` between the `with` before this `read` and the `read`: return the value from the `with` | none |

Both are errors, point at the later opening's method name, and relate the earlier one ("looked at here", "changed here"). No stage depends on them, so nothing cascades.

## Spec gaps

Each becomes a row in `docs/decisions.md` (prefix LK), with the case that pins it.

| Row | Question | Reading |
| --- | --- | --- |
| LK-54 | Is a cell made in this body shared once a `spawn` literal captures it? | No. A group waits for its tasks, so code after it is alone; code beside it in the same body is a miss, not a false report |
| LK-55 | Is a bare cache (`if !m.read(io)?.has(k) { m.with(.. m.insert(k, v) ..) }`) harmless? | Reported: the check cannot tell a cache from a claim, and looking again inside costs one line |
| LK-56 | `read` last, by a caller who wants the latest total | Reported. The `with` returns the caller's own total |
| LK-57 | What can wait | Any call with a second-class or resource argument, but openings, `Log` and `Clock.now` |
| LK-58 | Known misses | A look and a change in two functions, or in two nested bodies; a named function given to `with`; a value stored in a field or collection first; other calls that put a stale value in (`push`, `update`); a claim whose `with` result is stale by the next `with` |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/1696-locked-value-stale` | rejects | each of the three ways; through a second local, an alias, a bound literal, a local of the literal, a look by `with`, a field path; inside a spawned literal; `insert` of a stale value; a check after the overwrite, or of something else; a constant result |
| `check/1697-locked-read-split` | rejects | adjacent, in a nested block, with `Log` and `Clock.now` between, one report when both apply |
| `check/0195-locked-looks` | accepts | one `with`, decided again, own cell and own record, two cells, a wait between, claim and release, a work queue, remove after work, `Cancelled` by hand, repair after `isolate`, unrelated value, cleared local, named function, `while` header, a change to another part, a value built from the parameter |

Changed with it: `check/0072` (`bump` returns the value from its `with`), `crates/agl/tests/gen_suite/tasks.rs` (`under_lock`, which only CI runs), and `docs/language/concurrency.md`, which names the errors where it already describes the mistake.

## Seen, not filed

- DOC-SPEC 11 names only a contended `with` as a switch point; BK-150 says `read` waits too.

## Review

- spec-reviewer (design, 8a096565): rethink. The rule refused claim, work, release; `with` results are no longer looks unless the literal changes nothing
- spec-reviewer (design, b1613379): fix-then-ship. 2 BLOCKER, 3 MAJOR fixed in the next commit (parts, returned values, locals of the literal, the condition for an overwrite, `insert`)
- spec-reviewer (review, 91f301af): fix-then-ship. 5 MAJOR, all false refusals of correct programs; the text above was changed with the fix
- rust-reviewer (review, 91f301af): fix-then-ship. 2 MAJOR on missing tests, 3 MINOR, all fixed
- round two (b0cfcac9): spec-reviewer 1 MAJOR, fixed (settling was too wide: other parts, one path); rust-reviewer ship
