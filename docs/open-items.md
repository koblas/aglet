# Open items

Open work lives in [GitHub issues](https://github.com/koblas/aglet/issues), not in this
file. Each issue carries one kind label and one or more area labels.

| Label | Meaning | Open issues |
| --- | --- | --- |
| `deferred` | Work a slice or a Direct-lane change put off. The issue keeps its old ID (`GN-11: …`) and links the record that holds the detail | [deferred](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Adeferred) |
| `ruling` | A spec defect or gap waiting on the user's ruling (a DOC-SPEC 16 candidate). Its row in [decisions.md](decisions.md) stays the record | [ruling](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Aruling) |
| `slice` | A planned checker slice (DOC-SPEC 15 build order) | [slice](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Aslice) |

Area labels: `lexer`, `parser`, `fmt`, `check`, `cli`, `conformance`, `examples`, `perf`.

A PR that finishes an item says `Fixes #n` in its body. [decisions.md](decisions.md) still
records every choice the spec left open, each pinned by a conformance case.

## Not yet moved

The spec rulings TS-2, TS-3, TS-4, TS-6, TS-9, TS-10 and TS-O2 are being closed in their own
PR (session `ts-o2`). Their records are in [decisions.md](decisions.md) and
[022-test-functions.md](design/022-test-functions.md). Any still open when that PR lands get a
`ruling` issue.
