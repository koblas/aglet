# 665: `Self` outside an `impl` or an interface

**Implements:** DOC-SPEC 2, 6 (where `Self` names a type). **Status:** built

## Scope
`Self` in a free function's signature, a type declaration or a module constant named no type
and was typed as unknown, so anything matched it: `pick(1, b: "two")` bound to an `Int` (#665).
This reports it. Nothing else about `Self` changes.

## Design
`scope.rs`: the `PathType` arm with neither qualifier nor upper name is `Self`. When no open
ancestor is an `InterfaceDecl` or `ForeignDecl`, and it is not inside an `ImplDecl`'s body or its interface's type
arguments (the target, the impl's last type, and the interface path itself are excluded), it reports once per top-level item
(keyed in `unknown_reported`), at the first `Self` token. `env.rs` still lowers it to
`Ty::Unknown`, which keeps the item's uses quiet.

## Errors and recovery
`name-type-unknown`: "`Self` names a type only in an `impl` or an interface: name the type".
No cascade at calls or constructions (the type stays unknown). `T: Self` stays E0199 alone;
a foreign function keeps `foreign-signature-type-invalid`.

## Spec gaps
The code: decision SF-1.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0154-self-in-impl-and-interface` | accepts | interface method and law, impl method, lambda and constant, generic impl |
| `check/1524-self-free-fn-params` | rejects | the issue's program: one report, no mismatch at the call |
| `check/1525-self-free-fn-return` | rejects | result only |
| `check/1526-self-nested-in-type` | rejects | `List<Self>`, `fn(Self) -> Int`: one report |
| `check/1527-self-record-field` | rejects | a field's type |
| `check/1528-self-module-constant` | rejects | a module constant's type |
| `check/1529-self-two-free-fns` | rejects | one report per item; `T: Self` keeps E0199 alone |
| `check/1530-self-impl-header` | rejects | `impl I for Self`, `impl Self`, `impl Self for T`: one each, body quiet; `impl Conv<List<Self>> for P` accepted |
| `check/1531-self-in-body-and-type-defs` | rejects | a free function's body, a variant field, `new Self`, a refinement |

## Review
- spec-reviewer (review, 6574e2a7): fix-then-ship — 1 MAJOR (impl header exempt) fixed, 2 MINOR (coverage, keywords text) fixed
- spec-reviewer (round 2, eaccedfd): ship
- rust-reviewer (review, 6574e2a7): ship — MINOR (reuse `Ast::self_type`) fixed, 2 MINOR left (unreachable fallback; closure coverage, covered by 1531)
