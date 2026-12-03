# 011: Slice 008e, `mut self` receivers

**Implements:** DOC-SPEC 5 (receiver modes; a `mut` argument "must be a `var`, a `mut`
parameter, or a field path of one", E0400), 7 (assignment, E0400).
**Picks up:** TY-1 #4, PAT-1, design 010's split. **Status:** built

## Scope

Design review r1 split design 010's 008e in two:
- **008e, this note:** E0400 on a `mut self` call whose receiver cannot change, the same reach
  for assignments and `mut` arguments, and PAT-1.
- **008f:** E0170 on method-call syntax. It needs the method clause's E0171 first:
  - the replacement must be visible where an `impl I for T` method is, which follows the
    interface (MB-3);
  - a free-function replacement for an associated function needs N-29's path rewrite;
  - a prelude type's replacement must exist.
  Until then a "safe" rename could produce an E0197 or an E0199.

Also out of scope:
- `take self` receivers (resources, flow checks);
- E0410 with a receiver, `v.merge(v)` (flow checks);
- std methods such as `List.push` (STD-1);
- a `mut self` call through a type parameter's bound (`fn g<T: Bump>(x: T) { x.bump() }`),
  because member lookup on a type parameter is slice 009's.

## Design

**One reason, two consumers.** The scope walk knows why a place cannot change, and only the type
pass knows a callee's receiver mode. So `check_place`'s reasoning becomes `frozen(root) ->
Option<Frozen { name, why, related }>`, used two ways:

- **Assignments and `mut` arguments.** As before, `check_place` reports E0400 directly.
- **Method calls.** At each method call `r.m(…)`, the walk records `Resolved::frozen[root]` for
  the receiver's root. When the type pass types a call whose signature has a `Mut` receiver, it
  looks the root up and reports E0400: "`p` cannot be changed by `bump`, which takes `mut self`:
  …". The related span is the binding, as for a `mut` argument (T-12).

`place_root` goes through `FieldExpr`s and parentheses, which are transparent (MC-4). A root
that is not a name is a temporary (MC-1):
- `make().bump()` gives E0400 at the receiver, "this receiver is a temporary value … bind it
  with `var` first";
- `grow(mut make())` gives E0400 from `check_place`.

An assignment whose place is not a name path, such as `make().x = 1`, `(v).count = 3` or
`Counter(2).count = 4`, is the parser's E0057 before the checker runs. So for assignments,
MC-4 and MC-1 are moot.

`frozen` follows the spec's allow-list. A place may start only at:
- a `var`;
- a `mut` parameter;
- `self` in a `mut self` method.

Every other name is frozen, with its reason:
- a `let`, pattern or `for` binding, captured or not; `self` without `mut self` inside a
  closure too (MC-5);
- a variant such as `Red`, which builds a temporary value;
- a read parameter;
- `self` in a `self` or `take self` method, each with its own wording;
- a module constant;
- a path through a type (`Counter.zero`) or through an imported module (`other.base`, and the
  assignment `other.limit = 4`) (MC-6).

A captured `var` or `mut` parameter is E0420's (flow checks), so nothing is reported for it here.
An unresolved name already has its E0199, so nothing follows it.

**PAT-1.** A bare sub-pattern `t` that is not a field already has E0200 "no field `t`". The
scope walk's E0161 on `t` would offer the safe fix `t: _`, which leaves that E0200 in place. The
type pass collects the span of the name its E0200 is about (one per pattern, as only the first
problem is reported), and `types::check_file` removes the E0161 there (MC-7). Other stray names
keep their E0161 until that E0200 is fixed. This
happens after the `wholes` fixes are settled, because `wholes` holds indices into the file's
diagnostics.

## Errors and recovery

| Code | When | After it |
| --- | --- | --- |
| E0400 | A `mut self` call on a frozen root or a temporary; an assignment or `mut` argument rooted in a temporary, an imported module or a type path | The call is typed as usual |
| E0200 (PAT-1) | Unchanged | The colliding E0161 is dropped |

A receiver that already has an error has no signature, so no E0400 follows. E0400 is reported
once per call site, as `check_place` does for assignments.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| MC-1 | A temporary as a `mut self` receiver, a `mut` argument or an assignment root (`make().bump()`, `grow(mut make())`) | E0400. DOC-SPEC 5's Mut row lists what a `mut` place may be, and a temporary is none of them, so its change would be lost |
| MC-2 | Where E0400 points for a `mut self` call | At the root name, with the binding as related, as for a `mut` argument (T-12) |
| MC-4 | `(v).bump()`, `grow(mut (k))` | Parentheses are transparent, so `(v)` is `v`. This keeps `agl fmt`'s removal of them meaning-preserving |
| MC-5 | A captured `let` in a closure (`fn() { k.bump() }`) | E0400, as uncaptured. T-12 hands only a captured `var` (and `mut` parameter) to E0420 |
| MC-6 | A path through a type or an imported module as a place (`Counter.zero.bump()`, `other.limit = 4`) | E0400: such a path names a constant |
| MC-8 | **Spec gap; ruled by the user (2026-12-03).** `take self` on a type that is not a resource or task: DOC-SPEC 5 says Take is "only for resource types and tasks" but gives no code | **Ruled:** `take self` on a type that is neither a resource nor a task is new code E0502, with a safe fix to `self`. Before the ruling: Not reported; `check/1068` uses one only to pin the `take self` wording of E0400 |
| MC-7 | PAT-1: E0161 on a bare sub-pattern name that is not a field | Dropped, not just left without its fix. The E0200 is the root cause, and renaming the binding to the field fixes both |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `agl-check` unit test `parenthesised_places_are_transparent` | Both | MC-4: `(v).bump()` and `grow(mut (v))` accepted, `(k)` forms rejected. `agl fmt` strips the parentheses, so no canonical case can hold them (E0010 alongside) |
| `check/0023-method-calls` | Accepts | `mut self` on a `var`, a `mut` parameter, a field path of a `var`, and `self` inside a `mut self` method; `self` methods on a `let`; std `xs.push(1)` on a read parameter (unmodelled, STD-1) |
| `check/1068-mut-self-receiver` | Rejects | E0400 on: a `let`, a read parameter, a constant, a field path of a read parameter; `self` in a `self` method and in a `take self` method; a temporary `make().bump()`; a `for` binding and a `match` binding; `Counter.zero.bump()`; `other.base.bump()`, `other.limit = 4`; `grow(mut make())`; a captured `let`; `self` in a closure of a `self` method; a variant receiver `Red.toggle()`. None for a captured `var`, and none after an E0199 receiver |
| `check/1062-ctor-sub-patterns` | Rejects | PAT-1: `Priced(t, expires) => expires` gives E0200 only |

## Review

- spec-reviewer (design, r1): fix-then-ship. BLOCKER-level risks were all in E0170's fix: a
  private replacement, a free function for an associated function, and a missing prelude
  replacement. E0170 on method calls therefore moved to 008f with the method-clause E0171 work.
  The E0400 MAJORs were all taken:
  - roots through a type or a module (MC-6);
  - parentheses made transparent (MC-4);
  - temporaries in `mut` arguments (MC-1);
  - a captured `let` (MC-5);
  - std `mut self` methods recorded under STD-1;
  - E0410 with a receiver scheduled for flow checks.

  MINORs taken: the `take self` wording, a PAT-1 decision row (MC-7), and pins for `for` and
  `match` bindings.
- rust-reviewer (review, 9d5371e): fix-then-ship. MAJOR: MC-4 unpinned → unit test. MINORs:
  PAT-1 dropped every stray E0161 → only the reported one's. Left: `Frozen` allocates strings for
  every non-`var` method receiver (could be a `Copy` reason); the root walk and the E0400 builder
  are written in both passes.
- spec-reviewer (review, 9d5371e): fix-then-ship. MAJORs: captured `self` not frozen → fixed
  (MC-5); MC-4 unpinned → unit test; bound calls on a type parameter → named out of scope,
  slice 009. MINORs: variant root wording; PAT-1 narrowed; E0057 recorded for assignment
  places; `take self` on a non-resource → MC-8 for the user.
