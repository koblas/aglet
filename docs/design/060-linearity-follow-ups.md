# 060: Linearity follow-ups

**Implements:** DOC-SPEC 10 (Resources, rules 1, 4, 6, 7, 8; Defer), DOC-SPEC 5 (Take row,
Closures). Section 10 is unchanged from rev 472 to rev 475 (checked with a `sinceRev` read).
**Pitfalls:** IMP-12. **Status:** built

Clears three deferred linearity issues in `crates/agl-check/src/types/infer/linear.rs`: #203 (ST-14),
#197 (RS-2c) and #75 (FL-13). The design review moved #194 (RS-2b) and #271 item 1 (MC-14) out to
rulings #292 and #293 (see *Moved out*).

## Scope

1. **#203: a deferred call that leaves.** A deferred call that itself leaves through `return`,
   `break` or `continue` ends only its own block's walk. The flow then runs the deferred calls of
   the blocks outside, out to where it goes: the function for `return`, the loop body for `break`
   and `continue`. Today the walk runs no deferred call at all, so a writer finished by an outer
   `defer` gets E0500.
2. **#197: messages and coverage.**
   - E0400 under rule 8 names the real reason. Either the literal only uses the capture, so it is
     lent there, or the binding is a part of a lent value. Neither message suggests `var`, which
     would be E0422.
   - E0500 on an `Option`, `Result` or tuple holder tells you to finish what it holds in a
     `match`, or each element.
   - E0330 on a deferred call's `Result` suggests `?` only.
   - New coverage for RS-11 holders: a holder in a sum payload, and a std resource head's
     argument.
3. **#75: nested record fields.** A resource field that is itself a package record, owned by its
   fields, is split as well: `self.inner.a` and `self.inner.b` become slots. "Owned by its
   fields" means not foreign and declaring no `requires`, so RS-12 applies at every level.
   - Each nested field is now tracked on its own: a second `self.inner.a.close()` is E0501, and
     so is a use after `self.inner` was given away whole.
   - E0500 cannot arise for such a field. A record without `requires` holds no field that must be
     finished (RS-11, E0506), and the rest release themselves (rule 3). The #75 example of
     `inner.b` left unfinished therefore turns into E0501 cases.

## Moved out

- **#194 (generic resource bodies)** waits on ruling #292: may a bare parameter take a `requires`
  type? The review also found that E0422 and E0421 must see a bare `T` as a resource in the type
  pass, not only in the linearity pass. Otherwise relaxing `wraps` lets a `File` be copied (noted
  on #194).
- **#271 item 1** waits on ruling #293: is a literal parameter with no type source E0210? Judging
  only the `take` argument leaves `let k = fn(take x) { (x, x) }` duplicating a resource.
- **#294 (deferred).** A `requires` value finished field by field (`i.w.finish()`) is silent,
  both at the top level and nested. This was already so before this slice.

## Design

**#203.** The bool `exiting` becomes `exiting: Vec<(usize, usize)>`, a stack of frames. Each frame
`(k, top)` is pushed while `run_defers` walks a deferred call of scope `k`, where `top` is
`scopes.len()` at the exit.

- `run_defers(from)` skips every scope index `i` with `k <= i < top` in any frame. Those scopes
  are being left, and their remaining calls do not run.
- Scopes the deferred call's own argument opens (index `>= top`) run their own deferred calls
  normally.
- A `return` in a deferred call from scope `k` therefore runs the calls of scopes `0..k`. A
  `break` whose loop body starts at depth `d <= k` runs those of `d..k`.
- A `break` that targets a loop inside the argument is ordinary.
- The leaving flow sets the state to `None`, so the rest of the outer exit's calls do nothing on
  that path.
- The E0501 message "before this deferred call runs" keys on a non-empty stack.

**#197 item 1.** `Facts` gains `held_why: HashMap<u32, (String, Option<Fix>)>`, written by the
reporting `Flow` when it meets a `held_mut` receiver whose root it does not own.

- A capture of a scoped literal (the walk's `func`) that the literal does not take.
- A pattern part of a lent value: `Lent` gains `of`, the lent value's name, and the fix is that
  value's `take` fix, marked review.

`linearity()` swaps in the message, and adds the fix, before it pushes the E0400. A receiver that
no walk visited keeps today's message.

**#197 item 2.** In `leave()`, a single held slot of an `Option` or `Result` gets "finish what it
holds in a `match`". A tuple gets "take it apart with `let` and finish each element".

**#197 item 3.** `handle_advice(t, deferred)` (`infer.rs`) gives a deferred call's `Result` "add
`?` so that an `Err` from the deferred call becomes the function's result". The caller's frame
says whether the call is deferred. It is a one-argument change, to stay clear of DF-13's work in
`infer.rs`.

**#75.**
- **Keys.** `parts` is keyed by `(binding, path)`, where `path` is like `"inner.a"`. A new
  `groups` map holds `(binding, prefix) -> slots` for each split intermediate.
- **Splitting.** `own_as` splits depth-first, through `resource_fields` and `splits_nested`.
  - The caps are `MAX_NEST = 8` and `MAX_SLOTS = 64`.
  - Each group is the contiguous range of slots placed while its fields were on the stack.
  - A slot below a nested record is never `must`: that record's own E0506 covers it (RS-11).
- **Lookups.**
  - `path_of` walks a whole `FieldExpr` chain to its root.
  - `place` gives a leaf's slot, or every slot of a group.
  - `group` gives the slots of a split binding or intermediate.
  - `root_of_path` gives the first leaf prefix, shortest first, and `None` when the path goes
    through groups to no slot.
- **Other changes.** The "plain field read after all gone" check works on any group. Giving a
  group away marks its slots `whole`, as a name does. E0501 names the place used, written from its binding (`self.inner`), and
  otherwise the longest field path the touched slots share.

## Errors and recovery

No new code.
- E0500 is no longer reported for #203's shape.
- E0501 is newly reported for nested fields.
- The messages of E0400, E0500 and E0330 change.
- A use after a whole group was given away is still one E0501 per binding.

## Spec gaps

- **ST-14 / RS-17.** The checker's walk now matches run time (`test/0025-defer`).
- **FL-13.** Nested records are split. RS-12 applies at every level, and the depth cap is 8.
- **R-1 (#292)**, **MC-14b (#293)** and **R-2 (#298)** were ruled in DOC-SPEC rev 478 and are
  built in the rulings pass below.
- **R-3 (#303), ruled (a) in DOC-SPEC rev 480.** `Writer.finish` finishes its sink, so
  a std head accepts an argument whose `requires` names its own finishing method runs.
- **Bounds.** A binding's nested split stops at 8 levels or 64 slots. A record past either limit
  is one slot, and a finish through a path off it loses track of it, like a field of any value
  owned whole (`0170` `deep`, `L5`, `R`).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0097-defer-finishes` (`outer_return`, `outer_break`, `outer_continue`, `break_then_return`, `nested_block`, `nested_leave`, `inner_loop`) | accepts | #203 |
| `check/1232-defer-misuse` (`leaves`, `leaves_inner`) | rejects | #203: the calls deferred before it in the same block do not run (E0500) |
| `check/1234-lent-mut-self` (`part`, `lent`) | rejects | #197.1 messages and fix |
| `check/0099-let-mut-self` | accepts | #197.1 (unchanged) |
| `check/1230-required-not-finished` (`held_opt`, `held_pair`) | rejects | #197.2 messages |
| `check/0100-requires-declared` (`pair`) | accepts | #197.2 (unchanged) |
| `check/1232-defer-misuse` (`unused`) | rejects | #197.3 message |
| `check/0097-defer-finishes` (`save`) | accepts | #197.3 (unchanged) |
| `check/1235-requires-not-declared` (`Pending`, `Piped`) | rejects | #197.4: E0506 for a sum-payload holder; #298: E0422 for a std head argument |
| `check/0100-requires-declared` (`Pending`, `Carry`) | accepts | #197.4; #292 |
| `check/0170-nested-resource-fields` | accepts | #75: nested fields finished one by one, given away whole, left to release, and a nested `requires` field finished whole |
| `check/1420-nested-resource-fields` | rejects | #75: E0501 for a nested field closed twice, used after its record was given away, or read after that |

| `check/0171-literal-param-types` | accepts | #293: literal parameters typed by an expected type or written |
| `check/1421-literal-param-no-type` | rejects | #293: E0210 at the name, with a fix when every call agrees |
| `check/0172-type-arg-resource-field` | accepts | #292, #194: `Cell<T>` holds a resource, its `impl` gives one back, `Carry<T> requires done`, `Writer` over a `requires finish` sink (#303) |
| `check/1422-type-arg-resource-field` | rejects | #292: E0506 at the argument, written or at a constructor; #298: E0422 for a std head, written or at `Reader.over`; #194: E0501, E0503, E0422 and E0500 in a wrapper's `impl` |

Also in the fix pass:
- A `mut self` call on a capture that has E0421 gets no E0400 beside it.
- The E0330 advice for a deferred call names a function that returns `Result`.
- E0506 drops a stray article ("holds `T` in a variant").

## Rulings pass

The rulings came back in DOC-SPEC rev 478 and are built into this PR.

- **#292 (a), #194.** A resource type's type argument is a field.
  - `capture::wraps_uncached` now lets a parameter sit bare, in a tuple, `Option` or `Result`,
    inside a std head, or in the type itself.
  - `env::wrapped_param` makes such a type's `impl` parameter a resource, and one to finish when
    the type declares `requires`. With that, E0501, E0503, E0422, E0421 and E0500 apply in its
    generic bodies.
  - `env::head_arg_code` gives E0506 at an argument that must be finished, when the package head
    declares no `requires`. It is checked on a written type (`written_resource`) and on a
    constructor or std builder call (`head_arg`).
  - `env::misplaced_required` keeps the holder's E0506 and the value's E0500 quiet.
- **#298 (b).** A std head's `requires` argument is E0422. `Writer` is excepted for the names
  its `finish` runs (#303).
- **#293 (a), #271.**
  - `setup_lambda` records a literal parameter with neither a written type nor an expected
    function type.
  - `report_untyped_lits` gives E0210 at its name.
  - Its fix writes the type when every call through the `let`-bound literal passes one settled
    type.
  - `convert.rs` no longer gives its own E0210.
  - `test/1003`'s untyped-conversion test is gone: it no longer compiles.
- Case renumbering: `1410` became `1420`, and `1421`/`1422` are new, since `1406`–`1419` are
  design 061's.

## Review

- spec-reviewer (design, f655645): fix-then-ship.
  - #194 and #271 item 1 cut to rulings #292 and #293.
  - #75's rejecting case changed to E0501.
  - The #203 cases added.
- spec-reviewer (review, 1994d08): fix-then-ship.
  - 1 BLOCKER fixed: the breadth blow-up, now capped by `MAX_SLOTS`.
  - 3 MAJOR fixed:
    - nested `must` beside E0506;
    - `hand` replaced by `Loose.give`;
    - std head recorded in RS-11, with ruling #298.
  - MINORs fixed:
    - labels;
    - capture advice;
    - deferred `?` advice;
    - coverage: `cont_skips`, nested E0503, nested `mut self`, `Result` holder.
- rust-reviewer (review, 1994d08): fix-then-ship.
  - 2 MAJOR fixed: the depth-9 pin, and the closure-parameter message case.
  - MINORs fixed: contiguous groups, the dead `label` branch, the non-scoped closure case.
  - The `requires.rs` wording change is noted in the PR.
  - #294 deferred: a `requires` value finished field by field.
- spec-reviewer (round 2, 8394d67): ship. No BLOCKER or MAJOR.
- spec-reviewer (rulings pass, a7603d6): fix-then-ship.
  - 2 MAJOR fixed: a `Data`-bounded wrapper parameter is no resource (`0172` `Tagged`); no E0210
    beside an E0200 for the call that lost the literal's expected type (`1421` `arity`).
  - MINORs fixed: a std head runs any one of the argument's `requires` names (`0172` `Either`),
    a number literal argument gives the fix its default type (`1421` `literal`), SL-29 wording.
