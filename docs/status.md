# Status

aglet is a spike. Its goal is gate G1: the Phase 1 conformance suite passes,
with enough of the language running to measure whether the design works for
agent-authored code. It is built in the order that
[the specification, section 15](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76), gives, one reviewed slice at a time.

## Phase 1 build order

Each state below was observed by running `agl` on a small package.

| Step | Covers | State |
| --- | --- | --- |
| 1 | Lexer | Built, `@` included. `agl lex` prints the tokens. Cases in `conformance/lex` |
| 1 | Parser: a lossless syntax tree that keeps comments | Built, with error recovery and the `foreign-…` diagnostics for forms from other languages. `agl parse` prints the tree. The attributes `@deprecated`, `@noalloc`, `@budget`, `@notrap` and `@trusted_pure` are parsed, and the older `deprecated use`, `noalloc` and `budget(...)` spellings are `syntax-attribute-spelling-stale` with a `safe` fix. Cases in `conformance/parse`; the productions are in [Grammar](language/grammar.md) |
| 1 | Formatter, tested for idempotence | Built. `agl fmt` rewrites layout only, and `agl check` reports a file that is not in canonical form as `format-file-not-canonical`. Cases in `conformance/fmt` |
| 2 | Name resolution and modules; types, then generics and interfaces | Built. `agl check` on a package reports the `name`, `import`, `type` and `call` diagnostics, checks bounds and `impl` lines (`type-impl-member-missing`, `type-operator-not-defined`), and types calls into the standard library. Cases in `conformance/check` |
| 3 | An interpreter for pure code, and `agl test` running test functions | Built. `agl test [filter]` runs `test_…` functions, doc-comment examples and laws, and `agl run` runs `main`. Traps and limits are enforced |
| 4 | Flow checks: exhaustiveness, second-class values, exclusivity, linearity, intervals | Built: `match-arms-not-exhaustive`, `capability-storage-forbidden`, `call-arguments-overlapping`, `resource-value-not-finished`, `contract-refinement-not-proved` and `contract-divisor-zero` |
| 5 | The simulated `Io`, tasks, channels and the seeded scheduler | Built for tests: `t.io` is a simulated world with files, a virtual clock, console, groups, tasks and channels, and `agl test --seed n` and `--explore n` choose the schedule. Under `agl run`, the real `Io` has the console, the clock and `Rand`, which reads the operating system's entropy; `Fs`, `Net`, `Proc` and `read_line` are not built yet and stop with exit status 2 |
| 6 | Intervals, refinements, contracts, generators, `t.forall` and laws | Built. Refinements are proved at check time, a `requires` that a call breaks is `contract-requires-violated`, `t.forall<T>` generates and shrinks values, and each law of an interface runs as a test for every type with an `impl` line |
| 7 | Diagnostics in full: fixes, the foreign-idiom catalog, `agl explain`, `agl guide` | Built: `agl fix` and `agl fix --review`, the `foreign-…` diagnostics, `agl explain <name>` and `agl guide`. Diagnostics have names, not numeric codes: [Diagnostics](toolchain/diagnostics.md) |
| 8 | `agl api`, `agl query` and the test cache | `agl api`, `agl api --check`, `agl query` (ten questions) and `agl oracle-diff` (without the changes of access) are built. The test cache is not built yet: `agl test` runs every test, and `--all` and `--copies` exit with status 2 |

Phase 2 is the LLVM backend behind `agl build`. Its first part is built:
`agl build` compiles a `main` over integers, `Float`, `Bool`, records, tuples,
sums, collections, closures, resources and `defer`, with the console, the
environment, the clock and the log, to a native executable that prints, traps
and exits as `agl run` does. A trap unwinds and releases what each frame holds.
Tasks, channels, files, HTTP and randomness compile too. `--release` optimises
further and leaves out the checks of private clauses. `agl build` refuses a program that uses something it does
not compile yet, with exit status 2. See [`agl build`](toolchain/build.md),
which lists it.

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
