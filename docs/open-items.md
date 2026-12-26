# Open items

Open work lives in [GitHub issues](https://github.com/koblas/aglet/issues), not in this
file. Each issue carries one kind label and one or more area labels.

| Label | Meaning | Open issues |
| --- | --- | --- |
| `deferred` | Work a slice or a Direct-lane change put off. The title says what is wrong and ends with its ID in parentheses; the body points at the record that holds the detail | [deferred](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Adeferred) |
| `ruling` | A spec defect or gap waiting on the user's ruling (a DOC-SPEC 16 candidate). Its row in [decisions.md](decisions.md) stays the record | [ruling](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Aruling) |
| `slice` | A planned checker slice (DOC-SPEC 15 build order) | [slice](https://github.com/koblas/aglet/issues?q=is%3Aissue+is%3Aopen+label%3Aslice) |

Gate labels, beside a kind: `g1` for an issue a G1 task hit, `post-g1` for one filed below the
bar in `agl-slice` (*Tracking work in issues*) and left until after G1, `g2` for a step of
gate G2 (speed) or an issue that counts against its bar. `gh issue list --label g2` lists the
work for that gate.

Area labels: `lexer`, `parser`, `fmt`, `check`, `cli`, `conformance`, `examples`, `perf`.

A PR that finishes an item says `Fixes #n` in its body. [decisions.md](decisions.md) still
records every choice the spec left open, each pinned by a conformance case.
