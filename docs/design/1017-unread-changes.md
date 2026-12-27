# 1017: reject a change to a local that nothing reads

**Implements:** DOC-SPEC 7 (new rule), 14 (new name). **Pitfalls:** IMP-15, IMP-20, IMP-23. **Status:** built. The spec text is applied at DOC-SPEC rev 934

## Scope

A new error, `name-change-unused`: a change to a `var` that no path reads afterwards. It needs one body only (INV-4), and works because a local has no aliases (INV-5). Not caught: a value overwritten before it is read, a worklist read after its loop, removing by index under `enumerate()`.

## Design

**The rule is about the variable, not the value it holds.** A change is reported when no path from it reaches a read of that variable. The next pass of an enclosing loop is a path.

| Code | Counts as | Why |
| --- | --- | --- |
| `x = e`, `x.f = e` | Change | |
| `x.push(1)`, `f(mut x)`, `let _ = q.pop()` | Change, when the callee is pure by signature, changes nothing else, and its result is `()` or dropped | It can do nothing but change `x` (INV-3) |
| `let x = q.pop()`, `while let Some(x) = q.pop()`, `d.pull(1)?` | Read of `q`, `d` | The result was wanted |
| `r.read_into(mut buf, max: n)?`, `part(mut a, mut b)` | Read | The call does more than change one local |
| `n = n + 1`, `xs.push(xs.len())` | Not a read of itself, unless the operand has `?`, a jump, an `assert`, an impure call, or a change to another variable (`pos = put(mut buf, at: pos)`) | Otherwise the next pass "reads" `seen` in the issue's example |
| `b = a` | Read of `a`, even if `b` is never read | One report per root cause |
| `let _ = x`, `let _ = x.f`, `let _ = (x)`: no call in it | Not a read | It would be an unnamed silencer (INV-11) |
| Closure capturing `x` | Read where it is made | It holds a copy, and cannot change `x` (`closure-capture-immutable`). `io.isolate` is no different |
| `for p in xs` | Read before the loop only | The loop walks the first value. A `while` header is read on each pass |
| `defer f(x)` | Read at each normal exit of its block | The call runs then |
| `return`, `break`, `continue`, `?` | The path goes to the jump's target, or ends | |
| A trap | Not a read | Otherwise every `Int` addition is exempt |
| `xs.push(stop())`, operand of type `Never`; `x = 2` after `return` | Not reported | The change is never made |
| `var r = row` in a loop body | A new `r` on each pass | The next pass cannot read this one's `r`. The walk clears `r` at its declaration, not at an assignment |
| The body of a `bench` | Not judged | The change is what it measures |
| Code after `for { }` with no `break` | Reachable | Fewer reports |
| Initial or overwritten value | Not reported | `var x = 0` before an `if` is normal. Counting these takes the survey from 77 hits to 114 |

`ensures` has no effect: it names only parameters, `result` and `old`.

**Exemption, by the place changed.** A change is judged only when the type of the place it changes implements `Data`. So `kept.push(tx)` on a `List<Sender<Int>>` is exempt, since clearing such a list can close a channel, and so is a place whose type names an unbounded type parameter. In a record that holds a `Sender`, `h.tx = None` is exempt and `h.count = 4` is not. `mut` parameters and `self` are not `var`s. The price: dead changes to function values, `Seq` and `List<T>` are missed.

**Where.** New module `crates/agl-check/src/types/infer/unread.rs`, called from `finish()` after `linearity()`. It uses `res.locals`, `mut_receivers`, the call's signature, `impure_name` and `Env::is_data` (only `Tri::Yes` reports). `scope.rs`, which finds unused bindings, has no types. `relied.rs` concerns interface lines. `agl-llvm`'s `own.rs` runs after lowering.

**Cost.** Walk each body backward, tracking only `var`s changed at a `Data` place. A variable only goes from unread to read, so one silent pass over a loop body finds its state and a second reports, as `Flow::looped` does: size times loop depth. Do not copy `linear.rs`'s `fork`, which compares every slot at every branch. Log the variables that became read, undo the log between arms, then merge; each is logged at most once per enclosing block, and nesting is capped at 256. Add `tests/unread_change_scale.rs`, after `var_narrowing_scale.rs`: 500 against 4,000 variables, each with its own `if` and loop.

## Errors and recovery

One per variable, at its first unread change; later ones are `related`.

- Bound from a name or field path: `` `r` is a copy of `row`, and nothing reads `r` after this change: `row` is not changed ``.
- Otherwise: `` nothing reads `seen` after this change ``, with a related note if it applies: ``this closure holds its own copy of `seen` ``, or ``the loop walks the value `ys` had when it began``.

**Fix class: none.** Deleting the change would hide the mistake and might remove a trap. `agl explain` gives four repairs: change the original, use the changed value, delete the change, or, when its operand calls something that acts, keep the call under `let _ =`.

`name-binding-unused` fires only when a local is never mentioned again, so the two never meet on one local. They can meet in two steps: the safe fix for an unused `let y = x.pop()` writes `let _ = x.pop()`, and then `x` is reported. A case pins it. Stay silent when the type or callee is unknown, or the change already has an error.

## Survey

A script applied the rule to `agl parse` trees of `main` at 3c075574. It guesses purity and `Data` from names, so the build's count may differ a little. I read every hit.

`g1` and `bench` (239 `var`s): **0**. Docs and guide blocks: **0**. AGL in Rust test strings: 0. `conformance` (about 1,500 `var`s): **77**. Of these, 28 hold a `Sender`, `Seq` or function (exempt), 3 are parse-only, 7 sit in cases that already expect other errors, and **39 in 26 cases check clean today and would fail**:

| Kind | Hits | Cases | Verdict |
| --- | --- | --- | --- |
| Shows that a copy, capture, loop header or `match` binding keeps its old value | 18 | `agl-run/0030, 0213, 0215, 0218`; `run/0056`; `test/0001, 0007, 0011, 0061, 0080, 0105, 1006` | On purpose. Also assert the changed local |
| Checker fixture that needs some change | 12 | `check/0008, 0062, 0139, 0143, 0160` | Unread. Return or read the local |
| Counter that only fills a waiting loop | 4 | `agl-run/0057, 0279, 0284`; `test/0027` | Unread but harmless. `{ }` is accepted |
| Change made to trap, or just before a trap | 4 | `agl-run/1139, 1140, 1142, 1144` | On purpose. Read it after |
| Clears a large value early | 1 | `agl-run/0032` | No visible effect (section 10, rule 2) |

No hit is ever read later, so none is a wrong report. But the counters and fixtures are neither mistakes nor tests of this rule, so the issue's last "Done when" line is not fully met. The issue's figure of 9 came from a rougher scan.

## Spec gaps: all four accepted by the owner

1. **The spec text and the name.** *Recommend: accept.*
2. **`n = n + 1` in a loop that never reads `n` is reported.** *Recommend: yes.* Exempting it also exempts the issue's `seen` example.
3. **A change made only to see it trap is reported.** *Recommend: yes.* `io.isolate(fn(inner) { var b = a; b.withdraw(500); return b })` is accepted. Exempting callees with `requires` would hide real mistakes.
4. **Tests get no exemption, so about 26 cases are edited.** *Recommend: yes.*

---

# Spec text, applied at rev 934

**Section 7, Bindings and assignment: a new bullet after "An unused local binding is error name-binding-unused …"**

> - **A change that nothing reads** is error `name-change-unused`. It is reported when no path from a change to a `var` reaches a read of that variable. The next pass of an enclosing loop is such a path, but a `var` declared in the loop's body is a new variable on each pass. The rule is about the variable, not each value it holds: an initial value, or a value overwritten before it is read, is not an error.
>   - A *change* is an assignment to the variable or to a field of it. It is also a call that changes that variable and no other place, when the callee is pure (section 8) and the result is `()` or is dropped with `let _ =`.
>   - Every other mention of the variable is a *read*. A closure reads what it captures where the closure is made, and a deferred call reads where it runs. A change does not read its own variable, so `n = n + 1` alone reads nothing. It does when its operands contain `?`, a jump, an `assert`, a call that is not pure, or a change to another variable. `let _ = e` reads nothing when `e` makes no call.
>   - A path ends at a trap. A change that is never made, after a `return` or with an operand of type `Never`, is not reported. The code after a loop counts as reachable from it.
>   - A change to a place whose type does not implement `Data` (section 6) is exempt, because it can release a handle, which a program can see (section 10). So is the body of a `bench`.
>   - It is reported once for each variable, at the first such change, with no fix. When the variable was bound from another place, the message names that place.
>
> ```
> for row in rows {
>   var r = row
>   r.push(0)      // name-change-unused: r is a copy of row
> }
> ```

**Section 5, Closures: the second bullet gains a last sentence**

> - It must not assign to a captured variable (closure-capture-immutable). It works on its own copy. A later change to the variable does not reach that copy.

**Section 14, Every name: the `name` row gains one entry, after `name-binding-unused`**

> `name-change-unused`

---

## Conformance plan

Each shape checks clean on today's `agl` unless marked *untried*, so each rejection is new. Use the next free numbers. Edit the 26 cases in the same PR.

| Pins | Accepts | Rejects |
| --- | --- | --- |
| Copy | `var r = row`, change, `out.push(r)` *(untried)* | `var r = row; r.push(0)`; message names `row` |
| Capture | closure made after the last change *(untried)* | `seen.insert(x)` under `filter(fn(x) { !seen.has(x) })` |
| Loop | change read by the next pass or a `while` header *(untried)* | `for y in ys { ys.push(y) }` |
| Assignment, field | both `if` arms assign, then a read | `x = 1` and `d.n = 4`, never read |
| Paths | change, `break`, read *(untried)* | change, then `return` of something else |
| `defer` | `defer show(io, n)?`, then `n = 2` | the same with no `defer` |
| Used result | `return q.pop()`; `d.pull(1)?` | `let _ = q.pop()` |
| Purity | `r.read_into(mut buf, max: 10)?` | a pure `fill(mut buf)` |
| Two places | `part(mut a, mut b)`, `a` read, `b` not | `part(mut a, 2)`, `a` unread |
| `mut` parameter, `self` | `u.n = 0`; `self.n = 0` | `var c = u; c.zero()` |
| Handle | `kept.push(tx)`; `h.tx = None` | the same shapes holding an `Int` |
| Type parameter | `List<T>` | `List<T>` with `T: Data` |
| Resource | a `let` resource's `mut self` method *(untried)* | that method on a plain record |
| `Never` operand | `xs.push(stop())` | `xs.push(1)`, then a trap |
| Own variable | `n = next(io, n)?` | `n = n + 1` in a waiting loop |
| Discard | `let _ = ys.len()` after a change | `let _ = ys` after a change |
| Operand that acts | `pos = put(mut buf, at: pos)`; `left = if left > 0 { left - 1 } else { assert false }` | `n = twice(n)`, pure |
| New on each pass | `var total` above the loop | `var r = row; sum = sum + r.len(); r.push(0)` in it |
| Handle beside data | `h.tx = None` | `h.count = 4` on the same record |
| `bench`, dead code | a `bench` that only pushes; `return x` then `x = 2` | |
| After a fix | | `let _ = x.pop()`, left by the fix for an unused `let` |
| One report | | three unread pushes to one local: one error. `var x = 0` alone: only `name-binding-unused` |

## Landing

Also touched: `docs/decisions.md`, `codes.rs`, `guide.md`, `docs/diagnostic-names.md`, `docs/toolchain/diagnostics/name.md`, `docs/language/bindings.md`, `docs/llms.txt`. A breaking change, because programs that check today will fail:

```
feat(check)!: reject a change to a local that nothing reads

BREAKING CHANGE: a change to a `var` that no path reads afterwards is now
error name-change-unused. Change the original value, use the changed one,
or delete the change.
```


## Review

- spec-reviewer (design): fix-then-ship. 5 MAJOR and 3 MINOR settled above. The survey ran before these changes: count again in the build
- spec-reviewer (078fa43f): fix-then-ship. 1 MAJOR fixed
- rust-reviewer (078fa43f): fix-then-ship. 4 MAJOR fixed, 1 rejected: a `?` exit runs no deferred call (DOC-SPEC 10)
