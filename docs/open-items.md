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
| RT-6 | A trailing valueless `return` after statements in a `()` body (`{ g()` / `return }`) is a second spelling of the same body, as are `{ return () }` and a commented `{ // why` / `return }`; suggested: E0010, the formatter drops them, as it drops `{ return }` | [decisions.md](decisions.md), [021-function-results.md](design/021-function-results.md) |
| RT-3 | DOC-SPEC 7 names one fix for a final value, "adds `return`"; when the value does not fit the result the fix leaves E0200. Suggested: keep both diagnostics (as built) and say so in DOC-SPEC 16 | [decisions.md](decisions.md) |

## Deferred work (owner: slice)

| ID | Summary | Next | Record |
| --- | --- | --- | --- |
| D1 | A missing `}` in a match, record type or impl/interface body swallows the rest of the file | Next parser-touching slice | [002-parser.md](design/002-parser.md) |
| D2 | Two parser messages have no test (unreachable from input) | None unless they become reachable | [002-parser.md](design/002-parser.md) |
| EXO-1 | `tests/examples.rs` duplicates helpers with `tests/spec_examples.rs` | When a third corpus arrives | [examples README](../conformance/examples/README.md) |
| TST-1 | Spec examples 022 and 023 are rev 265 test-form code listed as expected skips | The tests slice | [known-defects.json](../conformance/spec-examples/known-defects.json) |
| EXO-2 | Nothing pins the 50-example count or rejects duplicate manifest keys | If the count becomes a contract | [examples README](../conformance/examples/README.md) |
| EXO-3 | Two string literals in `049-rbe-hashmap.agl` exceed 100 columns | Could become `"""` blocks | [examples README](../conformance/examples/README.md) |
| CHK-2 | Guard and deprecation rules. Done: E0161 on an unused error name (slice 006); E0170 on functions and associated paths, E0171, the `deprecated use` path (slice 007). Left: E0170 on method-call syntax (done, slice 008f); E0170 on interface calls and E0171 on type identity (closed, slice 008d: VA-6, VA-7); E0111 for a refutable inner pattern and the `guard let` fix on E0109 are done (slice 008b); E0112, else falls through (flow checks); the `deprecated` line in `api.agli` (`agl api`) | Flow, api | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md), [007-items-and-visibility.md](design/007-items-and-visibility.md) |
| FMT-1 | A comment kept from a dropped `-> ()` can land at column 0 between the header and the body (`fmt/1044`); layout only, idempotent, nothing lost | Next formatter slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| GN-27 | A bound's type arguments are not checked for E0440 (a second-class type) or for a resource type (only `Option` and `Result` take one); no type argument is yet | With the resources slice (010) | [020-bound-arguments.md](design/020-bound-arguments.md) |
| GN-11 | Type arguments written at a call (`f<Int>(…)`) are not checked for count or bounds | Next type-pass slice | [018-bounds.md](design/018-bounds.md) |
| GN-17 | Std types' type-argument counts and `Map`/`Set` keys' `Ord` are not checked (GN-12, STD-1) | With STD-1 | [018-bounds.md](design/018-bounds.md) |
| UN-9 | `main`'s shape (`io: Io`, `args`, the `Result` result) is not checked, only its error's `Show`; `check/1095` pins only the union form | Flow or `agl run` slice | [019-union-methods.md](design/019-union-methods.md) |
| GEN-1 | Slice 009's deferred MINORs (`bounds()` is memoised since design 020): `kinds.rs` and `infer.rs` both walk written types; `union_ifaces` scans every impl per union call (index impls by interface) | When profiling says | [018-bounds.md](design/018-bounds.md) |
| TY-1 | Slice 008a's deferred findings: stored binding types not shared, `-(128)` folding, per-arm cascades after a wrong closure result, E0171 on `Ty` identity (#5, closed in slice 008d, VA-7) (#4, `mut self` calls, done in slice 008e) | When profiling or the formatter rule says (#1–#3) | [008-types.md](design/008-types.md) |
| TY-2 | The type pass does not type interpolation expressions or the parameters of an unannotated closure whose expected type is unknown, so member diagnostics (E0199, E0170, E0400, idioms) are missed there: `f"{b.old()}"`, `xs.map(fn(x) { x.old() })` | With STD-1 (closure parameters of std calls) and a slice that types placeholders | [012-deprecated-methods.md](design/012-deprecated-methods.md) |
| STD-1 | Std and prelude signatures (DOC-SPEC 13) are not modelled: their calls are `Unknown`, so `files.write(…)` as a statement is not E0330 and `json.parse(t)?` is not checked against the operand, and a `mut self` std method such as `xs.push(1)` on a read parameter is not E0400, and a std call returning a string (`name.trim()`, `sql.raw(…)`) passes where a `sql.Statement` is expected, with no E0910 (design 014) | A slice of its own, before G1 | [008-types.md](design/008-types.md) (T-2, T-19) |
| MC-9 | E0502 on `take` outside a receiver: a `x: take T` parameter, a `take x` argument, `fn(take x)` and `fn(take T)` on a non-resource. DOC-SPEC 5's Take row states the rule; the fix touches every call site. Also: type a non-resource `take self` receiver as read so E0501 does not cascade from E0502 | Slice 010 (resources) | [016-ruled-follow-ups.md](design/016-ruled-follow-ups.md) |
| FIX-1 | Design 015's receiver fix has two edits: `agl fix`, when built, must apply fixes whole with `diag::apply_fixes`, not `apply_edits` over all edits | When `agl fix` is built | [015-interface-paths.md](design/015-interface-paths.md) |
| TY-3 | `let u: Int = a + b` with `a, b: String` gives an E0200 at `a` (the left operand's numeric expectation) beside the E0038; one root cause | Next type-pass slice | [014-sql-statements.md](design/014-sql-statements.md) |

## Checker slices still to build (DOC-SPEC 15 step 2 onward)

Slices 006 (modules, imports and local names), 007 (items and visibility), 008a (types of
expressions), 008b (patterns), 008c (members), 008e (`mut self` receivers), 008f (deprecated method calls), 008d (types used as values), 008g (SQL statements), 008h (interface-path calls), 008i (ruled follow-ups) and 009 (generics, interfaces and unions) are built. The rest, in order:

| Slice | Covers | Picks up |
| --- | --- | --- |
| Flow checks (step 4) | E0107, E0108, E0110, E0112, E0410–E0441 (E0410 with a receiver, `v.merge(v)`; E0420 for a captured `var` receiver), E0500, E0501 | CHK-2 (part) |
| `agl api` (step 8) | `api.agli`, including the `deprecated` line | CHK-2 (part) |
