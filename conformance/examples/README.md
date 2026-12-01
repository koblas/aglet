# Language examples

Fifty small AGL programs, each a port of one page from
[Go by Example](https://gobyexample.com/) (30) or
[Rust by Example](https://doc.rust-lang.org/rust-by-example/) (20). They are test
cases for core functionality: today the parser must accept every one
(`crates/agl-syntax/tests/examples.rs`); later slices will check, run and format them.

## Provenance

Every file starts with a header that ties it to its origin, so that as the language
evolves a port can be rewritten to keep the original's intention rather than its
current AGL shape:

```
// Origin: <site>, "<page title>"
//   <url>
// Intent: what the original page sets out to teach
// Adaptation: what the AGL port changes, and the spec rule that forces it
```

`manifest.json` repeats the URL (the harness checks the two agree) and adds:

| Field | Meaning |
| --- | --- |
| `source`, `title`, `url` | Where the example comes from |
| `features` | Tags for the language features it exercises |
| `stdout`, `exit` | Expected output of `main` under the simulated `Io`, for when the interpreter lands (DOC-SPEC 15 `run/` cases) |
| `provisional` | The expected output depends on something the spec leaves open: `float-show`, `debug-format`, `json-layout` or `text-split-replace` (decision EX-2), or `simulated-main`, a `main` run under the simulated `Io` (EX-5) |

`known-defects.json` lists any example that does not parse, with the reason. It is
empty.

Each file is a standalone single-file package; several share a `module` name, so
the directory is not one package. To check or run one, wrap it as `agl.toml` plus
`src/main.agl` (decision EX-1).

## Writing rules

The ports follow the whole spec, not just the grammar, so they stay valid as the
checker grows: no two positional parameters of one type (E0310), no shadowing
(E0160), no unused bindings (E0161), every `Result` used (E0330, E0331), closures that
neither capture a capability (E0441) nor assign to a capture (E0420). Where a test is
natural, a `test` block pins the computed values. Output that depends on task
scheduling is collected and printed afterwards, so `stdout` does not depend on the seed.

## Open items

Deferred from the code review of the corpus (rust-reviewer and spec-reviewer, PR #4).
Spec defects and gaps found while porting are in `docs/decisions.md` (EX-2 to EX-8). All open items,
across the repo, are indexed in `docs/open-items.md`.

| ID | Item | Why deferred |
| --- | --- | --- |
| EXO-1 | `tests/examples.rs` duplicates `dir`, `read_json` and the known-defects reconciliation in `tests/spec_examples.rs` | Worth a shared `tests/common` module only when a third corpus arrives |
| EXO-2 | Nothing pins the count of 50 or rejects a duplicate key in `manifest.json` (a duplicate silently wins) | Low risk; add if the count becomes a contract |
| EXO-3 | The two reply literals in `049-rbe-hashmap.agl` exceed the formatter's 100 columns | One-line string literals cannot break; resolve when the formatter slice decides how long literals are handled (a `"""` block is the multi-line form) |
| EXO-4 | Expected `stdout` tagged `provisional` rests on guesses (EX-2, EX-5) | Revisit when the spec settles `Show`, `string.debug`, JSON layout and how `run/` cases supply `Io` |

## Index

| # | From | Original | Features |
| --- | --- | --- | --- |
| [`001`](001-go-hello-world.agl) | Go | [Hello World](https://gobyexample.com/hello-world) | io |
| [`002`](002-go-values.agl) | Go | [Values](https://gobyexample.com/values) | literals, operators, text |
| [`003`](003-go-variables.agl) | Go | [Variables](https://gobyexample.com/variables) | let, var, tuple-pattern, assignment |
| [`004`](004-go-constants.agl) | Go | [Constants](https://gobyexample.com/constants) | const, float, option |
| [`005`](005-go-for.agl) | Go | [For](https://gobyexample.com/for) | while, for-range, break, continue |
| [`006`](006-go-if-else.agl) | Go | [If/Else](https://gobyexample.com/if-else) | if-else, if-expression |
| [`007`](007-go-switch.agl) | Go | [Switch](https://gobyexample.com/switch) | match, sum, int-range-pattern, wildcard |
| [`008`](008-go-slices.agl) | Go | [Slices](https://gobyexample.com/slices) | list, option, value-semantics, nested-generics |
| [`009`](009-go-maps.agl) | Go | [Maps](https://gobyexample.com/maps) | map, option, structural-equality, lambda-tuple-param |
| [`010`](010-go-functions.agl) | Go | [Functions](https://gobyexample.com/functions) | fn, labeled-params, test-fn |
| [`011`](011-go-multiple-return-values.agl) | Go | [Multiple Return Values](https://gobyexample.com/multiple-return-values) | tuple, tuple-pattern |
| [`012`](012-go-variadic-functions.agl) | Go | [Variadic Functions](https://gobyexample.com/variadic-functions) | list, fold, capability-param |
| [`013`](013-go-closures.agl) | Go | [Closures](https://gobyexample.com/closures) | lambda, fn-type, seq-unfold, capture |
| [`014`](014-go-recursion.agl) | Go | [Recursion](https://gobyexample.com/recursion) | recursion |
| [`015`](015-go-structs.agl) | Go | [Structs](https://gobyexample.com/structs) | record, show, field-assignment, text-escapes |
| [`016`](016-go-methods.agl) | Go | [Methods](https://gobyexample.com/methods) | impl, mut-self, value-semantics |
| [`017`](017-go-interfaces.agl) | Go | [Interfaces](https://gobyexample.com/interfaces) | interface, generic-bound, sum, float, const |
| [`018`](018-go-enums.agl) | Go | [Enums](https://gobyexample.com/enums) | sum, show, match |
| [`019`](019-go-generics.agl) | Go | [Generics](https://gobyexample.com/generics) | generic-fn, data-bound, generic-type, impl-generic |
| [`020`](020-go-range-over-iterators.agl) | Go | [Range over Iterators](https://gobyexample.com/range-over-iterators) | seq, seq-unfold, keep-while, for-seq |
| [`021`](021-go-errors.agl) | Go | [Errors](https://gobyexample.com/errors) | result, error-sum, nested-pattern |
| [`022`](022-go-custom-errors.agl) | Go | [Custom Errors](https://gobyexample.com/custom-errors) | error-union, is-pattern, record |
| [`023`](023-go-channels.agl) | Go | [Channels](https://gobyexample.com/channels) | task-group, spawn, join, channel |
| [`024`](024-go-closing-channels.agl) | Go | [Closing Channels](https://gobyexample.com/closing-channels) | channel, close, while-let, task-group |
| [`025`](025-go-worker-pools.agl) | Go | [Worker Pools](https://gobyexample.com/worker-pools) | task-each, clock, duration, simulated-time |
| [`026`](026-go-timeouts.agl) | Go | [Timeouts](https://gobyexample.com/timeouts) | within, timed, duration, cancellation |
| [`027`](027-go-mutexes.agl) | Go | [Mutexes](https://gobyexample.com/mutexes) | locked, task-group, error-union |
| [`028`](028-go-sorting-by-functions.agl) | Go | [Sorting by Functions](https://gobyexample.com/sorting-by-functions) | sort-by, lambda |
| [`029`](029-go-string-functions.agl) | Go | [String Functions](https://gobyexample.com/string-functions) | text-methods, std-text, seq-repeat |
| [`030`](030-go-json.agl) | Go | [JSON](https://gobyexample.com/json) | std-json, generic-call, qualified-variant-pattern, text-escapes |
| [`031`](031-rbe-print-display.agl) | RBE | [Display](https://doc.rust-lang.org/rust-by-example/hello/print/print_display.html) | show, text-debug |
| [`032`](032-rbe-tuples.agl) | RBE | [Tuples](https://doc.rust-lang.org/rust-by-example/primitives/tuples.html) | tuple, tuple-pattern, text-debug |
| [`033`](033-rbe-structs.agl) | RBE | [Structures](https://doc.rust-lang.org/rust-by-example/custom_types/structs.html) | record, record-pattern, nested-record, unit-sum, text-debug |
| [`034`](034-rbe-enum.agl) | RBE | [Enums](https://doc.rust-lang.org/rust-by-example/custom_types/enum.html) | sum, match, field-patterns, impl-on-sum |
| [`035`](035-rbe-linked-list.agl) | RBE | [Testcase: linked-list](https://doc.rust-lang.org/rust-by-example/custom_types/enum/testcase_linked_list.html) | recursive-sum, impl, rest-pattern |
| [`036`](036-rbe-loop.agl) | RBE | [loop](https://doc.rust-lang.org/rust-by-example/flow_control/loop.html) | while, break, continue |
| [`037`](037-rbe-while.agl) | RBE | [while](https://doc.rust-lang.org/rust-by-example/flow_control/while.html) | while, if-else-chain |
| [`038`](038-rbe-match.agl) | RBE | [match](https://doc.rust-lang.org/rust-by-example/flow_control/match.html) | match, int-range-pattern, bool-pattern, match-expression |
| [`039`](039-rbe-destructure-enum.agl) | RBE | [enums](https://doc.rust-lang.org/rust-by-example/flow_control/match/destructuring/destructure_enum.html) | sum, field-patterns |
| [`040`](040-rbe-while-let.agl) | RBE | [while let](https://doc.rust-lang.org/rust-by-example/flow_control/while_let.html) | while-let, option, var |
| [`041`](041-rbe-methods.agl) | RBE | [Associated functions & Methods](https://doc.rust-lang.org/rust-by-example/fn/methods.html) | impl, associated-fn, mut-self, record-pattern |
| [`042`](042-rbe-hof.agl) | RBE | [Higher Order Functions](https://doc.rust-lang.org/rust-by-example/fn/hof.html) | seq, keep-while, filter, fold, capture |
| [`043`](043-rbe-generics-bounds.agl) | RBE | [Bounds](https://doc.rust-lang.org/rust-by-example/generics/bounds.html) | interface, generic-bound, data-bound, text-debug |
| [`044`](044-rbe-trait.agl) | RBE | [Traits](https://doc.rust-lang.org/rust-by-example/trait.html) | interface, self-type, mut-self, capability-param |
| [`045`](045-rbe-operator-overloading.agl) | RBE | [Operator Overloading](https://doc.rust-lang.org/rust-by-example/trait/ops.html) | operator-interface, add, sub, show |
| [`046`](046-rbe-iterators.agl) | RBE | [Iterators](https://doc.rust-lang.org/rust-by-example/trait/iter.html) | seq, seq-unfold, split-first, limit, skip |
| [`047`](047-rbe-question-mark.agl) | RBE | [Introducing ?](https://doc.rust-lang.org/rust-by-example/error/result/enter_question_mark.html) | result, question-mark, ok-or |
| [`048`](048-rbe-define-error-type.agl) | RBE | [Defining an error type](https://doc.rust-lang.org/rust-by-example/error/multiple_error_types/define_error_type.html) | result, combinators, show |
| [`049`](049-rbe-hashmap.agl) | RBE | [HashMap](https://doc.rust-lang.org/rust-by-example/std/hash.html) | map, text-pattern, for-map |
| [`050`](050-rbe-mapreduce.agl) | RBE | [Testcase: map-reduce](https://doc.rust-lang.org/rust-by-example/std_misc/threads/testcase_mapreduce.html) | task-each, checkpoint, enumerate, const |

## Not ported

These pages have no counterpart in AGL 0.1, or need a library the spec does not yet
list:

| Pages | Why |
| --- | --- |
| Go: Pointers; RBE: Box, Rc, borrowing, lifetimes, `move` | Values are not references (DOC-SPEC 10, E0037) |
| Go: Panic, Defer, Recover | Traps cannot be caught by code; `io.isolate` is the boundary (DOC-SPEC 9) |
| Go: Select, Non-Blocking Channel Operations | No `select`; several sources share one channel with a sum-typed message (DOC-SPEC 11) |
| Go: String Formatting, Text Templates; RBE: formatted print verbs | No format verbs; `f` literals (no format options) and `Show` only |
| Go: Regular Expressions, XML, SHA256, Base64, URL Parsing | Not in the 0.1 standard library (DOC-SPEC 13, 16) |
| Go: Struct Embedding; RBE: trait default methods, `derive` | No embedding, no default methods; `Data` is compiler-provided |
| RBE: macros, `unsafe`, attributes, crates | Not in 0.1 |
