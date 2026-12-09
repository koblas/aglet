# Status

aglet is a spike. Its goal is gate G1: the Phase 1 conformance suite passes,
with enough of the language running to measure whether the design works for
agent-authored code. It is built in the order DOC-SPEC 15 gives, one reviewed
slice at a time.

## Phase 1 build order

| Step | Covers | State |
| --- | --- | --- |
| 1 | Lexer | Done, at specification rev 208 (string forms, no duration literals). Cases in `conformance/lex` |
| 1 | Parser: a lossless syntax tree that keeps comments | Done, with error recovery and the syntax-level foreign idioms; includes `guard let` and the attributes (`@deprecated`, `@noalloc`, `@budget`). Cases in `conformance/parse` |
| 1 | Formatter, tested for idempotence | Done (`agl fmt`, `format-file-not-canonical`). Cases in `conformance/fmt` |
| 2 | Name resolution and modules; types, then generics and interfaces | Modules, imports, local names, items, visibility and deprecation done (`agl check` on a package; cases in `conformance/check`). Types, generics and interfaces not started |
| 3 | An interpreter for pure code, and `agl test` running test functions | Built: the core language, the std runtime, closures and sequences, interface dispatch, traps and limits |
| 4 | Flow checks: exhaustiveness, second-class values, exclusivity, linearity, intervals | Not started |
| 5 | The simulated `Io`, tasks, channels and the seeded scheduler | Not started |
| 6 | Intervals, refinements, contracts, generators, `t.forall` and laws | Not started |
| 7 | Diagnostics in full: fixes, the foreign-idiom catalog, `agl explain`, `agl guide` | `agl explain` and JSON output built |
| 8 | `agl api`, `agl query` and the test cache | Not started |

Phase 2 is the Rust backend behind `agl build`.

## How a slice lands

Each slice starts from the specification, gets a design note when it adds a
data structure or makes a choice the specification leaves open, and has that
note reviewed before code is written. Conformance cases come before the
implementation. A slice is done when the gate (format, lints, tests) passes,
every rule and code it owns has an accepting and a rejecting case, and two
reviewers, one for fidelity to the specification and one for the Rust, have
no open blocking findings.

- [Design notes](https://github.com/koblas/aglet/tree/main/docs/design)
- [Implementation decisions](https://github.com/koblas/aglet/blob/main/docs/decisions.md)
- [Changes](https://github.com/koblas/aglet/commits/main)
