# 1096: Calling C needs a capability

**Implements:** DOC-SPEC 8 ("Foreign functions", rule 4), 5 (`@trusted_pure`), 2 (`ForeignDecl`'s attributes), 3. **Status:** built

## Scope
The `Foreign` capability and `io.native`, the rule that a `foreign fn` names its authority, and `@trusted_pure`. Checker, formatter, interface file, interpreter (stand-ins), docs, `agl guide`.
Not here: no build calls C yet (#435), so "not passed to C" and "on a blocking thread" have nothing to apply to. `agl query foreign` is unbuilt, as most of the `query` family is. The `oracle-diff` row comes with the others (#1092).

## Design
- **`Foreign`** joins the shared table of capabilities (`std_lib.rs`) and `ACCESSORS`. It has no methods and no narrower type. It may be a part of a capability type, and `main`'s runtime value has it. It lowers to an `Io` token as the others do.
- **The rule.** A `foreign fn` is fine when a parameter has type `Foreign`, or a parameter is a foreign resource type (lent or `take`), or it is `@trusted_pure`. Any other is `foreign-capability-missing`, at its name. It is judged in every package's own check, a dependency's included, whatever the grants say. The fix inserts `native: Foreign` as the first parameter, for review, since the callers change too; when a parameter is already called `native` there is no fix.
- **Signature.** `Foreign` is the one capability a foreign signature may hold. `Io`, `Clock`, `Fs`, `Group`, `TaskScope`, a capability type and the rest are `foreign-signature-type-invalid`; the message says to take `Foreign`. That report counts as the cause: such a function gets no `foreign-capability-missing`.
- **`@trusted_pure`** sits on a `foreign fn` alone and takes no arguments (judged in the syntax stage). On a `foreign fn` whose signature has a `Foreign` or a foreign resource type, the result included, it is `syntax-attribute-forbidden` too (judged in `foreign.rs`, which needs names). `agl fmt` and `agl api` print it.
- **Purity.** A call of a `@trusted_pure` function is pure, as a call of a capability-free one is today. One with a resource parameter is not, and nothing pure can make the resource it needs, because only a `Foreign` makes one. A constant still cannot reach any foreign function (SI-6).
- **Stand-ins.** The replacement has the function's type, `Foreign` parameter included, and may take a leading `Io` (SH-9).

## Errors and recovery
`foreign-capability-missing` (new, area `foreign`): one per function. None when the same signature holds another capability (`foreign-signature-type-invalid` is the cause) or a parameter whose type is unknown in any part (SI-15) or wraps a resource or `Foreign` (CF-8). A signature error of any other kind is its own cause, so both are reported.

## Spec gaps
| Id | Question | Choice |
| --- | --- | --- |
| CF-1 | Does a missing grant hide the rule? | No. A human gives the grant and the author fixes the signature, so each is reported. A dependency's own check never judges its grant (SI-10), so the rule cannot wait for it |
| CF-2 | A destructor binding, `foreign fn free_a(s: take A)` | Excused: `take` of the resource is a resource parameter |
| CF-3 | A `foreign fn` that only returns a resource, `new_a() -> Option<A>` | It needs `Foreign`. `@trusted_pure` there is refused: making a resource is not computing. DOC-SPEC 5 now says "no foreign resource type in its signature" |
| CF-4 | `Foreign` and a resource parameter in one function | Allowed: the call may block |
| CF-5 | Is a call with a resource parameter pure? | No, so a contract cannot make one |
| CF-7 | The accessor's name | `io.native`. DOC-SPEC 8 first wrote `io.foreign`, which does not parse, since `foreign` is a keyword; the spec is corrected |
| CF-6 | What a mismatch says where `Foreign` is expected and an `Io` is given | The plain `type-value-mismatch`, with no fix: `.native` is no narrowing call |

Amends SI-3, SI-4, SI-8, SI-12: a foreign signature holds no capability but `Foreign`, so the world a foreign call consults is its `Foreign`'s. Amends SH-9: no foreign function takes an `Io`, so its "already takes one" half is about std functions only.

## Migration
Every case that declares a `foreign fn` in none of the three forms changes: to `Foreign` where it stands for an act, to `@trusted_pure` where it computes, and not at all where a resource parameter is there. One that takes `Io`, `Fs` or another capability (`test/0037`, `0052`, `0055`, `1011`, `1037`, `check/0044`, `1130`) takes `Foreign`. A case that a rule here empties is rewritten to keep what it pins.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0201-foreign-authority` | accepts | the three forms, `io.native`, a part of a capability type, CF-2 to CF-4, purity of a trusted function |
| `check/1711-foreign-capability-missing` | rejects | the rule, CF-3, one report beside a signature error |
| `check/1712-foreign-other-capability` | rejects | every other capability in a signature |
| `check/1713-trusted-pure-misplaced` | rejects | where the attribute cannot sit, its arguments |
| `check/1716-trusted-pure-signature` | rejects | the mark beside a `Foreign` or a resource, CF-3 |
| `check/1717-foreign-missing-in-dependency` | rejects | CF-1 for a granted dependency |
| `check/1714-foreign-call-needs-capability` | rejects | a caller without one, CF-5, CF-6, a constant |
| `check/1715-foreign-missing-no-grant` | rejects | CF-1 |
| `fix/0034-foreign-capability` | accepts | the review fix |
| `fmt/0043-trusted-pure`, `parse/0062-trusted-pure` | accepts | the attribute's place and layout |
| `api/0052-foreign-trusted` | accepts | `reaches Foreign`, `@trusted_pure` and the `foreign` line |
| `test/0115-foreign-capability-stand-in` | accepts | stand-ins for each form; `Foreign` in a task's capability type |
| `run/0147-foreign-part` | accepts | `io.native` passed about in both builds, with no C call |

## Review
- spec-reviewer (design): fix-then-ship; 5 MAJOR applied before the build
- spec-reviewer (review, 8175326a): fix-then-ship; 2 MAJOR, 2 MINOR fixed in the fix pass
- rust-reviewer (review, 8175326a): fix-then-ship; 1 MAJOR, 1 MINOR fixed in the fix pass

## Seen, not filed
- `conformance/spec-examples/012.agl` is the old section 8 example.
