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
| P-1 | `fn` header newline region applies only to forms with a body | [decisions.md](decisions.md) |
| P-5 | `Place` and `TypePath` omit `self` and `Self` | [decisions.md](decisions.md) |
| P-6 | Trailing commas: §14 requires them where §2 forbids them | [decisions.md](decisions.md) |
| P-7 | `Literal` is used in the grammar but never defined | [decisions.md](decisions.md) |
| EX-3 | `import std.test` cannot parse: `test` is reserved | [decisions.md](decisions.md) |
| EX-4 | `main`'s error type cannot implement `Show` | [decisions.md](decisions.md) |
| EX-6 | `task.each` takes an impure body, against the purity rule | [decisions.md](decisions.md) |
| EX-7 | `Sender`, `Receiver`, `Locked` missing from the prelude | [decisions.md](decisions.md) |
| EX-8 | Sum types: no discriminants, variant listing, derived `Ord` or `Show` | [decisions.md](decisions.md) |
| F-1 | Blank lines: §14 is silent; ruled gofumpt style (keep one, collapse runs), to be written into §14 | [decisions.md](decisions.md) |
| F-20 | Trailing lambda: amend §14's "otherwise one element per line" to match the ruling | [decisions.md](decisions.md) |
| F-6 | Sums with fields always break: §4 `Quote`, §11 `Timed` and §13 net/http/process `Error` are written flat in the spec text | [decisions.md](decisions.md) |
| F-22, F-23 | Statement `if` and match-arm blocks always break: spec examples 005 and 006 must change | [decisions.md](decisions.md) |
| EX-2, EX-5 | Example output guesses Float `Show`, `string.debug`, JSON layout, split/replace, and a simulated `main` | [decisions.md](decisions.md) |
| L-25 | E0003 "letter after a number" literally rejects `0xFF` and `1.0e9`; read as excluding a number's own letters | [decisions.md](decisions.md) |
| P-28 | Clause order is free (`requires`, `ensures`, `noalloc`, `deprecated use` in any order), so a function has more than one canonical form; INV-8 would fix one order | [decisions.md](decisions.md) |
| F-26 | `guard` block always breaks (like a statement `if`); DOC-SPEC 7 and spec example `010` write it on one line | [decisions.md](decisions.md) |
| F-24 | Block strings: closing `"""` at line indent + 4 (as §1's examples) departs from two-space indent | [decisions.md](decisions.md) |

## Deferred work (owner: slice)

| ID | Summary | Next | Record |
| --- | --- | --- | --- |
| D1 | A missing `}` in a match, record type or impl/interface body swallows the rest of the file | Next parser-touching slice | [002-parser.md](design/002-parser.md) |
| D2 | Two parser messages have no test (unreachable from input) | None unless they become reachable | [002-parser.md](design/002-parser.md) |
| L-19 | Name-based foreign idioms (E0021, E0028, E0040, parts of E0023/25/27/29) | Checker slice | [decisions.md](decisions.md) |
| EXO-1 | `tests/examples.rs` duplicates helpers with `tests/spec_examples.rs` | When a third corpus arrives | [examples README](../conformance/examples/README.md) |
| EXO-2 | Nothing pins the 50-example count or rejects duplicate manifest keys | If the count becomes a contract | [examples README](../conformance/examples/README.md) |
| EXO-3 | Two string literals in `049-rbe-hashmap.agl` exceed 100 columns | Could become `"""` blocks | [examples README](../conformance/examples/README.md) |
| CHK-2 | Checker-level guard and deprecation rules: E0111 for a refutable inner pattern, E0112 (else falls through), E0161 on an unused error name, the `guard let` fix on E0109, E0170, E0171, and the `deprecated` line in `api.agli` | Checker slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| FMT-1 | A comment kept from a dropped `-> ()` can land at column 0 between the header and the body (`fmt/144`); layout only, idempotent, nothing lost | Next formatter slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| CHK-1 | Checker-level string and literal rules: E0163 (`{name}` in a plain literal, including `"${x}"`), E0201 (literal out of range), E0910 (SQL must be a plain literal) | Checker slice | [004-string-literals.md](design/004-string-literals.md) |
| EXO-4 | `provisional` expected output rests on EX-2 and EX-5 | When those are ruled | [examples README](../conformance/examples/README.md) |
