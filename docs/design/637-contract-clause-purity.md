# 637: contract-clause-not-pure

**Implements:** DOC-SPEC 12 "Contracts" ("Both are pure `Bool` expressions (contract-clause-not-pure)"), DOC-SPEC 8 "Purity". **Status:** built

## Scope

A `requires` or `ensures` clause that names a capability, a task or a resource is error
`contract-clause-not-pure`. Registry entry, `docs/diagnostic-names.md` row (old code E0720), the
check, cases. The `Bool` half of the rule is already enforced (the clause is typed with an expected
`Bool`, `type-value-mismatch`, decision CP-7). Out of scope: `@noalloc` (#638). DOC-SPEC 8 also
requires laws, refinements, constants and operator methods to be pure; an operator method on a
resource type is accepted today, an unsound accept outside this slice's rule, filed as #837.

## Design

DOC-SPEC 8: "A function is pure when no parameter, including the receiver, has a second-class type
or a resource type." A clause is an expression, not a function; the matching reading for an
expression is the one decision SEL-3 ruled for a `select` guard: it is pure when it names no
second-class value and no resource. A call that acts on the world needs a capability or a resource from outside the clause as an argument or receiver, and so names one; a resource the clause makes itself from pure values is not judged (CP-6).

- `types/infer/select.rs`: lift the name walk of `guard_purity` into a helper
  `first_impure_name(root) -> Option<(node, Ty, &'static str)>` that both callers use: preorder
  from `root`, skipping `Lambda` subtrees, each `NameExpr` typed by `name_type`, judged by
  `impure_name` (unchanged). A name counts as the function's `result` only when the walk recorded
  it in `facts.clause_results` (infer.rs ~3121, which already leaves out `result` inside `old`,
  OL-1, and a program name `result`, OL-2), and is then typed by `clause_result()`. No other
  fallback: `old(result)` stays E0200 alone, a package `fn result()` is the program's name.
- `types/infer.rs`, at the clause's leave (~2465), *before* the `ensures` counter is decremented,
  so nothing keyed on the counter changes: run the helper on the clause expression and report the
  first hit.
- Sites walked: every `requires`/`ensures` `Clause` of a function or method in package source:
  free functions, inherent impl methods, and an interface impl's `ensures` (accepted by IM-10).
  Interface member signatures and `foreign fn` take no clause (syntax-token-unexpected). Not
  walked: the type-level `resource type T requires m` (a different construct, DOC-SPEC 10 rule 4),
  the stale `deprecated use` clause form (`FnPath`), an interface impl's `requires` (already
  `contract-impl-requires-forbidden`, IM-10), and std `.agli` text.
- Message: ``this `requires` clause names `io`, a capability (`Io`): a contract must be pure, so
  it may read only plain values and handles``. No fix: there is no mechanical rewrite.

## Errors and recovery

One diagnostic per clause, at the first impure name, as for E0624. The clause keeps its type; no
other check is suppressed. A function literal inside a clause is skipped: a capability or resource
it uses is a capture, already `closure-capability-capture-forbidden` or
`closure-resource-capture-forbidden` (decision CT-L1, cases `check/1225-ensures-result-resource-capture`,
`check/1249-ensures-result-second-class`), so no second report.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| CP-1 | What makes a clause "pure" | Purity of the clause, not of the function: DOC-SPEC 5's `transfer(io: Io, ...) requires amount > Money.zero` has a contract on a function with a capability. SEL-3's predicate for a guard: the clause names no second-class value (capability, `Task`) and no resource. Handles (`Sender`, `Locked`, ...) are plain values (DOC-SPEC 8) |
| CP-2 | A function literal in a clause using a capability or resource | Not reported here: it is a capture, E0441/E0421's (CT-L1), so one root cause gets one report |
| CP-3 | Several impure names in one clause | One report per clause, at the first in source order |
| CP-4 | A name of a generic type | Only `holds_linear == Yes` is impure, as for SEL-3. A bare `x: T` cannot hold a resource (DOC-SPEC 10 rule 6), so it is pure; a `take S` parameter of a resource type's own impl is `Yes` and would be reported, but no clause can use one without first tripping `resource-storage-forbidden`, so no case pins it |
| CP-5 | An interface impl's `requires`, which is already `contract-impl-requires-forbidden` | Not walked: one root cause, one report. Its `ensures` is walked |
| CP-6 | A resource the clause makes itself: `open_tx(n).n`, `open_tx(n).size()`, or bound in the clause (`match open_tx(n) { t => t.n > 0 }`) | Pure, all three: only a name bound outside the clause (a parameter, `self`, `result`) is judged. A name the clause binds itself holds only what the clause made from pure values (DOC-SPEC 8: the callee has no resource or capability parameter). The `agl explain` text says so |
| CP-7 | A clause that is not `Bool` | `type-value-mismatch`, as today: the clause is typed against an expected `Bool`, so the type rule reports it; `contract-clause-not-pure` is only for purity |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0325-contract-clause-pure` | accepts | clauses over plain values, handles, a function value parameter, `old(x)`, `result`, a function with a capability parameter whose clauses do not name it, a generic `T` parameter named in a clause, a resource made by a pure call in a clause (CP-6), a type-level `resource type T requires m` |
| `check/0326-contract-clause-result-named` | accepts | a package `fn result()` named in `ensures` of a function with a resource result (OL-2) |
| `check/1625-contract-clause-not-pure` | rejects | `requires` naming a capability (`io.now()`), `ensures` naming a resource parameter, `ensures` naming a resource `result`, `requires` on a resource `self`, `old(io)`, two impure names in one clause (one report), a lambda capture in a clause (only E0441), an interface impl's impure `requires` (only E0230) and impure `ensures` (reported), `old(result)` on a resource result (only E0200), a resource result whose type declares `requires` (one report, no resource cascade), `requires n + 1` (type-value-mismatch, CP-7) |

## Seen, not filed

- `o: Option<Feed>` named in a clause or a `select` guard (`o.is_some()`) gives the purity code and `resource-wrapped-call-forbidden` on overlapping spans; predates this slice (guard does the same).

- DOC-SPEC 8: operator methods (and laws) on a resource or capability type are not checked pure;
  `impl Add for R` on `resource type R` is accepted. Unsound accept, so filed as #837.

## Measured before review

Every `requires`/`ensures` clause under `conformance/`, `examples/` and `docs/` that names `self`
names a plain record (`Gauge`, `Meter`); none names a capability or resource. The `requires` in
`check/0096`, `1205`, `0100` are the type-level form, not walked. Expected: no existing case turns red.

## Review

- spec-reviewer (design, b080ac0c): fix-then-ship — 5 MAJOR (result resolution, CP-7, interface impl `ensures`, CP-6, out-of-slice operator purity) and 2 MINOR (CP-4, walked sites) fixed in the note
- rust-reviewer (review, 7c6a854d): ship — 3 MINOR: vacuous type-level pin comment reworded, `iface_impl` computed only for `requires` (fix pass), composite resource case not added (the `Option` form trips the pre-existing pair above)
- spec-reviewer (review, 7c6a854d): fix-then-ship — 1 MAJOR (CP-6 clause-local bindings) fixed in the fix pass; 1 MINOR (decisions rows) done
- spec-reviewer (review round 2, 9698c200): ship — MAJOR closed, aliasing probes report at the outer name
