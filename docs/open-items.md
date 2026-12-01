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
| F-26 | Ruled: a `guard` block always breaks. DOC-SPEC 7's one-line example (spec example `010`) should be updated to match | [decisions.md](decisions.md) |
| N-2 | Ruled: E0199 for an unknown name, E0198 for an unknown module. DOC-SPEC 14 should assign both | [decisions.md](decisions.md) |
| N-8 | Ruled: an unused `x is T` is E0161 with no fix. DOC-SPEC 7 should say so | [decisions.md](decisions.md) |
| N-14 | Ruled: an import that names a module item is E0160. DOC-SPEC 7 should say so | [decisions.md](decisions.md) |
| N-15 | Ruled: E0161's fix on a whole binding is review until types exist. DOC-SPEC 7's "safe fix" should be qualified | [decisions.md](decisions.md) |
| N-20 | Provisional E0196 (duplicate item, prelude name) and E0197 (private member); E0199 extended to unknown upper-case names and members `m.x`. Needs a ruling | [decisions.md](decisions.md) |
| N-24 | `TrapKind`'s variants are not in the prelude list, so nothing can name them | [decisions.md](decisions.md) |
| N-30 | A type-parameter bound cannot name another module's interface (`TypeParam` takes a bare `Upper`) | [decisions.md](decisions.md) |
| N-31 | `std.c` declares prelude names (`Int8`…`UInt64`) and `Int64`, which §4 says does not exist | [decisions.md](decisions.md) |
| N-29 | E0170 gives no fix when the use site lacks the replacement's import or the replacement is unchecked; DOC-SPEC 5 and 16 promise every caller a safe fix | [decisions.md](decisions.md) |
| N-32 | A deprecated method cannot have an inline test, so DOC-SPEC 5's exemption does not reach methods | [decisions.md](decisions.md) |

## Deferred work (owner: slice)

| ID | Summary | Next | Record |
| --- | --- | --- | --- |
| D1 | A missing `}` in a match, record type or impl/interface body swallows the rest of the file | Next parser-touching slice | [002-parser.md](design/002-parser.md) |
| D2 | Two parser messages have no test (unreachable from input) | None unless they become reachable | [002-parser.md](design/002-parser.md) |
| L-19 | Name-based idioms are done (slice 006, N-17). Left: the method-based E0028 (`.unwrap()`) and E0040 (`.iter()`), which need method resolution | Slice 008 | [decisions.md](decisions.md) |
| EXO-1 | `tests/examples.rs` duplicates helpers with `tests/spec_examples.rs` | When a third corpus arrives | [examples README](../conformance/examples/README.md) |
| EXO-2 | Nothing pins the 50-example count or rejects duplicate manifest keys | If the count becomes a contract | [examples README](../conformance/examples/README.md) |
| EXO-3 | Two string literals in `049-rbe-hashmap.agl` exceed 100 columns | Could become `"""` blocks | [examples README](../conformance/examples/README.md) |
| CHK-2 | Guard and deprecation rules. Done: E0161 on an unused error name (slice 006); E0170 on functions and associated paths, E0171, the `deprecated use` path (slice 007). Left: E0170 on method-call syntax and interface calls, and E0171's comparison on slice 008's type identity (N-27, N-29); E0111 for a refutable inner pattern and the `guard let` fix on E0109 (slice 008); E0112, else falls through (flow checks); the `deprecated` line in `api.agli` (`agl api`) | Slices 008, flow, api | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md), [007-items-and-visibility.md](design/007-items-and-visibility.md) |
| FMT-1 | A comment kept from a dropped `-> ()` can land at column 0 between the header and the body (`fmt/144`); layout only, idempotent, nothing lost | Next formatter slice | [005-guard-deprecated-unit.md](design/005-guard-deprecated-unit.md) |
| CHK-1 | String and literal rules. E0163 is done (slice 006). Left: E0201 (literal out of range), E0910 (SQL must be a plain literal), and no add-`f` fix on E0163 for a SQL argument (N-19) | Slice 008 | [004-string-literals.md](design/004-string-literals.md) |
| P-9 | Constructor sub-pattern arity against the declaration | Slice 008 | [decisions.md](decisions.md) |
| VIS-1 | Visibility left after slice 007: `pub` on `impl` members beyond E0171, fields through `pub opaque`, members of `Type.member`, a private type in a `pub` signature, an opaque sum's name used as a value (`m.State`), calls on refinements (`Positive(3)`), a type parameter named like a type | Slices 008, 009 | [007-items-and-visibility.md](design/007-items-and-visibility.md) |
| EXO-4 | `provisional` expected output rests on EX-2 and EX-5 | When those are ruled | [examples README](../conformance/examples/README.md) |

## Checker slices still to build (DOC-SPEC 15 step 2 onward)

Slices 006 (modules, imports and local names) and 007 (items and visibility) are built. The
rest, in order:

| Slice | Covers | Picks up |
| --- | --- | --- |
| 008 Types without generics (DOC-SPEC 4–7) | E0200, E0201, E0210, E0109 with the `guard let` fix, E0111's inner pattern, constructor arity, E0310, E0311, E0320, E0330, E0331, E0400, E0910, method-based E0028 and E0040, a safe E0161 fix on whole bindings, E0170 on method calls | CHK-1, CHK-2 (part), P-9, L-19, N-15, VIS-1 (part) |
| 009 Generics and interfaces | E0220, E0230, E0231, E0240, E0250, E0350, E0351 | VIS-1 (type parameters) |
| Flow checks (step 4) | E0107, E0108, E0110, E0112, E0410–E0441, E0500, E0501 | CHK-2 (part) |
| `agl api` (step 8) | `api.agli`, including the `deprecated` line | CHK-2 (part) |
