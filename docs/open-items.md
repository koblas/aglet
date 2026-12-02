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
| PM-2 | E0109's `guard let` fix: what its `else` block holds, and the error name an `Ok` pattern needs (the checker offers none for `Ok`) | [decisions.md](decisions.md), [009-patterns.md](design/009-patterns.md) |
| PM-3 | Whether a one-variant sum's pattern, a newtype's pattern (`let UserId(n) = id`, a second way to read `.value`) and `let () = …` are irrefutable `let` patterns | [decisions.md](decisions.md) |
| PM-6 | A refutable pattern in a `for` header or a lambda's tuple parameter has no code (candidate E0109) | [decisions.md](decisions.md) |
| PM-9 | `total: total` and `total` are two spellings of one field pattern (INV-8) | [decisions.md](decisions.md) |
| MC-8 | `take self` on a type that is neither a resource nor a task has no code (DOC-SPEC 5 limits Take to those) | [decisions.md](decisions.md), [011-method-calls.md](design/011-method-calls.md) |
| MB-3 | `pub fn` inside `impl I for T` is a second spelling (the interface decides visibility); no code fits | [decisions.md](decisions.md), [010-members.md](design/010-members.md) |
| VA-8 | `pub opaque` on a refinement hides nothing DOC-SPEC 4 names; read as hiding `R.of` (E0197 from another module) | [decisions.md](decisions.md), [013-values.md](design/013-values.md) |
| MB-8 | `Money.percent(m, 25)` is E0199 for now: which code, and is `I.m(a, b)` allowed when no E0220 forces it | [decisions.md](decisions.md), [010-members.md](design/010-members.md) |
| MB-9 | E0220 between two interfaces' associated functions has no working way to choose (`Animal.named("D")` cannot infer `Self`) | [decisions.md](decisions.md), [010-members.md](design/010-members.md) |
| MB-10 | DOC-SPEC 4 allows `A \| B` only as `Result`'s error argument; DOC-SPEC 9's `delay` takes a union parameter and calls a method on it | [decisions.md](decisions.md), [010-members.md](design/010-members.md) |

## Deferred work (owner: slice)

| ID | Summary | Next | Record |
| --- | --- | --- | --- |
| D1 | A missing `}` in a match, record type or impl/interface body swallows the rest of the file | Next parser-touching slice | [002-parser.md](design/002-parser.md) |
| D2 | Two parser messages have no test (unreachable from input) | None unless they become reachable | [002-parser.md](design/002-parser.md) |
| EXO-1 | `tests/examples.rs` duplicates helpers with `tests/spec_examples.rs` | When a third corpus arrives | [examples README](../conformance/examples/README.md) |
| EXO-2 | Nothing pins the 50-example count or rejects duplicate manifest keys | If the count becomes a contract | [examples README](../conformance/examples/README.md) |
| EXO-3 | Two string literals in `049-rbe-hashmap.agl` exceed 100 columns | Could become `"""` blocks | [examples README](../conformance/examples/README.md) |
| CHK-2 | Guard and deprecation rules. Done: E0161 on an unused error name (slice 006); E0170 on functions and associated paths, E0171, the `deprecated use` path (slice 007). Left: E0170 on method-call syntax (done, slice 008f); E0170 on interface calls and E0171 on type identity (closed, slice 008d: VA-6, VA-7); E0111 for a refutable inner pattern and the `guard let` fix on E0109 are done (slice 008b); E0112, else falls through (flow checks); the `deprecated` line in `api.agli` (`agl api`) | Flow, api | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md), [007-items-and-visibility.md](design/007-items-and-visibility.md) |
| FMT-1 | A comment kept from a dropped `-> ()` can land at column 0 between the header and the body (`fmt/144`); layout only, idempotent, nothing lost | Next formatter slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| CHK-1 | String and literal rules. E0163 (slice 006) and E0201 (slice 008a) are done. Left: E0910 (SQL must be a plain literal) and no add-`f` fix on E0163 for a SQL argument (N-19), on `sql.Statement` as ruled in T-17 | Slice 008g | [004-string-literals.md](design/004-string-literals.md) |
| VIS-1 | Visibility left after slices 007 and 008c (008c did `pub` on `impl` members, fields through `pub opaque`, `Type.member`): a private type in a `pub` signature (MB-4), a type parameter named like a type. Done in 008d: `m.State` and `Positive(3)` (VA-1, VA-2) | Slice 009 | [007-items-and-visibility.md](design/007-items-and-visibility.md) |

| TY-1 | Slice 008a's deferred findings: stored binding types not shared, `-(128)` folding, per-arm cascades after a wrong closure result, E0171 on `Ty` identity (#5, closed in slice 008d, VA-7) (#4, `mut self` calls, done in slice 008e) | When profiling or the formatter rule says (#1–#3) | [008-types.md](design/008-types.md) |
| TY-2 | The type pass does not type interpolation expressions or the parameters of an unannotated closure whose expected type is unknown, so member diagnostics (E0199, E0170, E0400, idioms) are missed there: `f"{b.old()}"`, `xs.map(fn(x) { x.old() })` | With STD-1 (closure parameters of std calls) and a slice that types placeholders | [012-deprecated-methods.md](design/012-deprecated-methods.md) |
| STD-1 | Std and prelude signatures (DOC-SPEC 13) are not modelled: their calls are `Unknown`, so `files.write(…)` as a statement is not E0330 and `json.parse(t)?` is not checked against the operand, and a `mut self` std method such as `xs.push(1)` on a read parameter is not E0400 | A slice of its own, before G1 | [008-types.md](design/008-types.md) (T-2, T-19) |

## Checker slices still to build (DOC-SPEC 15 step 2 onward)

Slices 006 (modules, imports and local names), 007 (items and visibility), 008a (types of
expressions), 008b (patterns), 008c (members), 008e (`mut self` receivers), 008f (deprecated method calls) and 008d (types used as values) are built. The rest, in order:

| Slice | Covers | Picks up |
| --- | --- | --- |
| 008g SQL statements (DOC-SPEC 1, 13) | E0910 with `sql.Statement`; no add-`f` fix on E0163 for a SQL argument | CHK-1, T-17, N-19 |
| 008h Interface-path calls (DOC-SPEC 5, 6) | `I.m(a)` typed, E0199 for an unknown member, E0240, E0210; design 013's review r1 findings 1–7 are its input. Needs the user's ruling on MB-8 first | MB-8, MB-9 |
| 009 Generics and interfaces | E0400 on a `mut self` call through a bound (`x.bump()` with `T: Bump`), E0230, E0231, E0240, E0250, E0350, E0351 | VIS-1 (type parameters), MB-4, MB-5, MB-10 |
| Flow checks (step 4) | E0107, E0108, E0110, E0112, E0410–E0441 (E0410 with a receiver, `v.merge(v)`; E0420 for a captured `var` receiver), E0500, E0501 | CHK-2 (part) |
| `agl api` (step 8) | `api.agli`, including the `deprecated` line | CHK-2 (part) |
