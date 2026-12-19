# 837: Operator method purity

**Implements:** DOC-SPEC 6 ("Methods of the operator interfaces must be pure"), DOC-SPEC 8
("Purity"), rev 841. **Status:** draft

## Scope

Reject an `impl` of an operator interface whose methods cannot be pure. DOC-SPEC 8 reads purity
from the signature: a function is pure when no parameter, the receiver included, is second-class
or a resource. Laws, refinements and constants (the issue's third item) are covered elsewhere,
see *Spec gaps*; a resource constant is #850.

## Design

- The operator interfaces are the "User types through" column of DOC-SPEC 6's operator table:
  prelude `Ord`, `Add`, `Sub`, `Mul`, the four DOC-SPEC 12 also names for an impl on a
  refinement (decision CP-9).
- Each one fixes its signature (`fn add(self, other: Self) -> Self`, `fn cmp(self, other: Self)
  -> Ordering`), so the only parameter type an impl chooses is `Self`. A capability or task
  parameter is already `type-impl-signature-mismatch` (`check/1082-impl-conformance`, `Gauge`
  with `io: Io`); an impl on a capability or `Task` is `type-impl-misplaced`. What is left: a
  target that is a resource type.
- `crates/agl-check/src/types/impls.rs`, `check_file`: for an impl of one of the four, not
  misplaced, not shadowed and not on a refinement (those have their own report), when the
  target's head is a declared `resource type` (at any arguments, `Cell<Int>` or `Cell<T>`),
  push `type-operator-not-pure` at the target type's span, the same span `law_data`
  uses. One report per impl.
- A target that is not a resource type is pure (decision CP-10): by DOC-SPEC 10 rule 6 it
  holds no resource at any instance. `Pair<T>` is accepted, and `Pair<Tally>` is
  `resource-storage-forbidden` where written. A plain record with a resource field (`type Bag =
  { t: Tally }`) has that field's `resource-storage-forbidden` as its one root cause, so no
  purity report is added.

## Errors and recovery

- New registry name `type-operator-not-pure`, `provisional` (the spec names none).
- `law_data` skips an impl with a diagnostic inside its target span, so `impl Ord for R` on a
  resource gets this report only, not also `type-data-not-satisfied` from `Ord`'s laws: one root
  cause. `Add`, `Sub`, `Mul` laws are not judged by `law_data` today.
- The members are still judged against the interface (a missing `cmp` is its own cause,
  reported beside this one; pinned in `check/1631`).
- The rejected impl stays registered: a use `a + b` or `a < b` on the type gets no
  `type-operator-not-defined` or `type-bound-not-satisfied` cascade (pinned in `check/1631`).

## Spec gaps

- CP-9: which interfaces are "operator interfaces": `Ord`, `Add`, `Sub`, `Mul`. `Show` is not.
- CP-10: the judged target is a resource type, by its head; a target that is not one is pure.
- CP-11: the issue's other pure positions. Laws: their parameters must be `Data`
  (`type-data-not-satisfied`, `check/1293-law-param-not-data` for a capability, and a resource
  parameter in `check/1631`), and a law body sees only those and item-level names.
  Refinements: bounds are expressions folded at compile time (TL-11f,
  `check/0056-refinement-computed-bounds`), at item level, where no capability is in scope; a
  bound that reads a resource constant (`0..=t.n`) is #850. Constants: no parameter, so no
  capability is in scope; a resource constant is #850 (`resource-storage-forbidden`).
- CP-12: the name `type-operator-not-pure`, provisional: the spec's code table names none.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0332-operator-method-pure` | accepts | the four on a plain record; `Add` on a type holding a handle; a generic `impl<T: Add> Add for Pair<T>` (CP-10) |
| `check/0333-pure-positions-make-resources` | accepts | a law body, constant initializer and refinement bound that make a resource from plain values (CP-11) |
| `check/1631-operator-method-not-pure` | rejects | a duplicate impl, a `foreign resource type`, an empty impl (fix pass);  `Add`, `Sub`, `Mul`, `Ord` on a resource (`Ord` alone, no `type-data-not-satisfied`); `Add` on `Cell<Int>` and `Ord` on `Cell<T>`, a generic resource type; `+` and `<` uses with no cascade; a law with a resource parameter (`type-data-not-satisfied`, CP-11) |

## Seen, not filed

- `resource-loan-consumed` on `other` in an operator on a plain record with a resource field, a cascade of that field's `resource-storage-forbidden`: `type Bag = { t: Tally, n: Int }` with `impl Add for Bag`.

## Review

- spec-reviewer (design, ffda866e): fix-then-ship — 4 MAJOR and 3 MINOR fixed in the note and cases
- spec-reviewer (review, 7206f126): fix-then-ship — 2 MAJOR (CP-10, CP-11 over-claimed) and 1 MINOR fixed in the fix pass; the `Bag` cascade stays under Seen, not filed
- rust-reviewer (review, 7206f126): ship — 3 MINOR fixed in the fix pass (one operator table, `law_data` coupling comment, duplicate and foreign cases)
