# Open items

The one index of everything still open. Each row points to the record that holds
the detail; this page holds only the ID, a one-line summary, who acts on it, and
where it lives. The `handoff` skill updates it at the end of every phase: add what
opened, remove what closed.

**Owner** is `user` when it needs a ruling from the spec's owner (a DOC-SPEC 16
candidate; the spec doc is never edited without asking), or `slice` when the next
slice to touch that area should do it.

## Spec rulings (owner: user)

Every row in `docs/decisions.md` is a candidate for DOC-SPEC 16 and none is agreed
until the user accepts it. The ones below are defects or gaps in the spec itself,
not just choices where it was silent.

| ID | Summary | Record |
| --- | --- | --- |
| T-5b | **Spec conflict.** `let p: Percent = 101`: DOC-SPEC 1 makes an out-of-range literal E0201, DOC-SPEC 12 makes an out-of-interval value at a refined type E0700. Built: E0201 checks only the refinement's base | [decisions.md](decisions.md), [008-types.md](design/008-types.md) |
| T-17 | **Spec gap.** E0910: `std.sql` has no listing, so nothing says which argument of which function is "the SQL statement". Slice 008b implements the ruling | [decisions.md](decisions.md) |
| T-21 | **Spec conflict.** DOC-SPEC 4 says a one-field constructor takes its field positionally; DOC-SPEC 7's guard example writes `OutOfStock(sku: sku)` and DOC-SPEC 13's `string.debug` prints `Type(field: value)`. Built: the rule text, so the labeled call is E0200 | [decisions.md](decisions.md), [008-types.md](design/008-types.md) |

## Deferred work (owner: slice)

| ID | Summary | Next | Record |
| --- | --- | --- | --- |
| D1 | A missing `}` in a match, record type or impl/interface body swallows the rest of the file | Next parser-touching slice | [002-parser.md](design/002-parser.md) |
| D2 | Two parser messages have no test (unreachable from input) | None unless they become reachable | [002-parser.md](design/002-parser.md) |
| L-19 | Name-based idioms are done (slice 006, N-17). Left: the method-based E0028 (`.unwrap()`) and E0040 (`.iter()`), which need method resolution | Slice 008b | [decisions.md](decisions.md) |
| EXO-1 | `tests/examples.rs` duplicates helpers with `tests/spec_examples.rs` | When a third corpus arrives | [examples README](../conformance/examples/README.md) |
| EXO-2 | Nothing pins the 50-example count or rejects duplicate manifest keys | If the count becomes a contract | [examples README](../conformance/examples/README.md) |
| EXO-3 | Two string literals in `049-rbe-hashmap.agl` exceed 100 columns | Could become `"""` blocks | [examples README](../conformance/examples/README.md) |
| CHK-2 | Guard and deprecation rules. Done: E0161 on an unused error name (slice 006); E0170 on functions and associated paths, E0171, the `deprecated use` path (slice 007). Left: E0170 on method-call syntax and interface calls, and E0171's comparison on slice 008a's type identity (N-27, N-29); E0111 for a refutable inner pattern and the `guard let` fix on E0109 (slice 008b); E0112, else falls through (flow checks); the `deprecated` line in `api.agli` (`agl api`) | Slices 008b, flow, api | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md), [007-items-and-visibility.md](design/007-items-and-visibility.md) |
| FMT-1 | A comment kept from a dropped `-> ()` can land at column 0 between the header and the body (`fmt/144`); layout only, idempotent, nothing lost | Next formatter slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| CHK-1 | String and literal rules. E0163 (slice 006) and E0201 (slice 008a) are done. Left: E0910 (SQL must be a plain literal) and no add-`f` fix on E0163 for a SQL argument (N-19), after T-17 is ruled | Slice 008b | [004-string-literals.md](design/004-string-literals.md) |
| P-9 | Constructor sub-pattern arity against the declaration, and the labeled one-field pattern (T-21) | Slice 008b | [decisions.md](decisions.md) |
| VIS-1 | Visibility left after slice 007: `pub` on `impl` members beyond E0171, fields through `pub opaque`, members of `Type.member`, a private type in a `pub` signature, an opaque sum's name used as a value (`m.State`), calls on refinements (`Positive(3)`), a type parameter named like a type | Slices 008b, 009 | [007-items-and-visibility.md](design/007-items-and-visibility.md) |

| TY-1 | Slice 008a's deferred findings: stored binding types not shared, `-(128)` folding, per-arm cascades after a wrong closure result, `mut self` calls on a `let`, E0171 on `Ty` identity | Slice 008b (#4, #5); when profiling or the formatter rule says (#1–#3) | [008-types.md](design/008-types.md) |
| STD-1 | Std and prelude signatures (DOC-SPEC 13) are not modelled: their calls are `Unknown`, so `files.write(…)` as a statement is not E0330 and `json.parse(t)?` is not checked against the operand | A slice of its own, before G1 | [008-types.md](design/008-types.md) (T-2, T-19) |

## Checker slices still to build (DOC-SPEC 15 step 2 onward)

Slices 006 (modules, imports and local names), 007 (items and visibility) and 008a (types of
expressions) are built. The rest, in order:

| Slice | Covers | Picks up |
| --- | --- | --- |
| 008b Patterns and members (DOC-SPEC 4–7) | E0109 with the `guard let` fix, E0111's inner pattern, constructor arity, unknown fields and methods of a known type, method-based E0028 and E0040, E0170 on method calls and interface calls, E0910, E0400 on `mut self` calls | CHK-1, CHK-2 (part), P-9, L-19, T-17, TY-1, VIS-1 (part) |
| 009 Generics and interfaces | E0220, E0230, E0231, E0240, E0250, E0350, E0351 | VIS-1 (type parameters) |
| Flow checks (step 4) | E0107, E0108, E0110, E0112, E0410–E0441, E0500, E0501 | CHK-2 (part) |
| `agl api` (step 8) | `api.agli`, including the `deprecated` line | CHK-2 (part) |
