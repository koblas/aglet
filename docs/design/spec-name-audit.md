# Spec name audit (DOC-SPEC rev 801)

U-55 replaced every numbered diagnostic code in DOC-SPEC with a name taken from
`docs/diagnostic-names.md`. Where one old number covered several causes, the spec editor chose
a name for each citation by reading the rule. This note checks each citation against what aglet
emits for that cause.

## Method

- The "Language specification" tab was exported at rev 801. Every token shaped like a diagnostic
  name was extracted: 229 citations in rule text, outside the DOC-SPEC 14 name table, covering
  149 distinct names.
- Each name was checked against the registry (`crates/agl-syntax/src/codes.rs`) and its row in
  `docs/diagnostic-names.md`. Every registered name the spec cites has a conformance case that
  pins it.
- 103 citations name a cause from a split old code. Each was read against its row's cause. The
  doubtful ones were then probed with `agl check` (HEAD a302f201) or matched to an existing case.
- **Uncited-sibling sweep.** For each split code, any sibling the spec never cites was checked
  against the sentence that cites another sibling, to see whether that sentence also covers the
  sibling's cause.
- DOC-NOTES (rev 196) names no further choices to check. Its U-55 entries cover the format
  names of D-62. The only choices flagged as guesses are the two in DOC-SPEC 16.
- Names that belong to D-54, D-55, D-56, D-57 and D-62 were skipped, because parallel sessions
  are adding them.

## Findings

### (a) The spec cites one name for a cause aglet already separates (spec correction, no code change)

| Spec | Rule text | Spec cites | aglet emits | Evidence |
| --- | --- | --- | --- | --- |
| 12, L1411 | "A test\_ function with any other signature is error test-signature-invalid, and so is any use of a test\_ function" | `test-signature-invalid` for a use | `test-call-forbidden` | `check/1251-test-called` |
| 7, L779 | `guard let`: "`p` cannot fail to match. Anything else is error match-guard-pattern-invalid" | `match-guard-pattern-invalid` for a refutable `p` | `match-guard-pattern-refutable` | probe `guard let Some(Some(x)) = o` |
| 7, L615 | "The place must start at a `var` or a `mut` parameter … (name-binding-immutable)" | `name-binding-immutable` for a place that starts at a call | `syntax-assignment-target-invalid` (`mk().x = 2`) | probe |

Suggested spec text: cite `test-call-forbidden` for the use of a test; cite
`match-guard-pattern-refutable` for a refutable `p`; and for an assignment target that is not a
variable or a field of one, cite `syntax-assignment-target-invalid` alongside
`name-binding-immutable`.

### (b) aglet used one name where the spec now separates two causes

| Spec | Cause | Was | Now | Change |
| --- | --- | --- | --- | --- |
| 12, L1360 | `old` with other than one argument | `type-value-mismatch` | `call-arguments-mismatch` | `old.rs:old_form`; red case `check/1132-old-forms`; decision OL-5 |

The spec itself (DOC-SPEC 16, L2367) flags two choices as guesses: `type-value-mismatch` for
`old(result)` and for a name bound inside `ensures`. Both match aglet (OL-1, OL-4,
`check/1132-old-forms`).

### (c) The spec names a diagnostic that aglet does not emit

| Name | Old code | Tracking |
| --- | --- | --- |
| `call-release-todo-forbidden` | E0340 | #636 |
| `contract-clause-not-pure` | E0720 | #637 |
| `contract-allocation-forbidden` | E0730 | #638 (#634 covers only the `@noalloc` syntax) |
| `package-lock-missing`, `package-lock-stale`, `package-hash-mismatch` | E0920, E0922 | #557 (and #62) |
| `package-path-dependency-forbidden` | E0924 | #558 |

### Unsound accept or false reject

None found. The probes behind this: a type parameter that reuses a visible type, or a prelude
type, is rejected (`name-shadowing-forbidden`). Rebinding a parameter in a function's top block
is accepted, as DOC-SPEC 7 says. The prelude has no lower-case names, so the rule that "no
binding may reuse a prelude name" can only fire for type parameters and items.

### Spec gaps (a cause aglet names, with no citation in the rule text)

These are not wrong citations. DOC-SPEC 14 lists each name, but no rule cites it.

- `match-loop-pattern-refutable`: `while let Some(p)` with a refutable `p` (L629 says only "no
  other pattern").
- `syntax-jump-label-redundant`: a jump that names a label where the bare form is required (L651).
- `call-mode-marker-mismatch`, `call-value-not-callable`, `type-value-not-iterable`,
  `type-refinement-range-empty`, `name-temporary-immutable` (a temporary passed as `mut`, or
  given a `mut self` call).

The E0400 mapping row says `name-temporary-immutable` also covers assignment to a temporary.
That branch of `scope.rs:check_place` cannot be reached from source, because the parser rejects
every such target first (`mk().x = 2` and `(mk()).x = 2` both give
`syntax-assignment-target-invalid`). The row's cause should read "`mut` argument or `mut self`
call on a temporary".

### Registry names missing from the spec table

`name-deprecated-replacement-invalid` and `syntax-deprecated-clause-duplicate` are registered
but not in DOC-SPEC 14. They belong to the `deprecated use` clause, which D-56/D-57 (#634)
replaces. `build-thing-invalid`, `type-a-b-not` and `type-not-ok` are fixtures in the
registry's unit test, not registered names.

## Every cited name

Spec lines are in the rev 801 markdown export. "Case" is one conformance case that pins the name.

| Name | Spec lines | aglet cause (old code) | Case | Verdict |
| --- | --- | --- | --- | --- |
| `call-arguments-mismatch` | 1360 | arguments do not match the callee's parameters (E0200) | `check/1012-map-set-is-empty-misuse` | (b) fixed: `old` arity was `type-value-mismatch` (OL-5) |
| `call-arguments-overlapping` | 447 | one variable passed twice where one may change or take it (E0410) | `check/1140-overlapping-mut` | ok |
| `call-attribute-arguments-mismatch` | 499 | — | — | skipped: D-56/D-57/D-62 |
| `call-bool-label-missing` | 446 | positional `Bool` parameter (E0311) | `check/1052-unlabeled-bool` | ok |
| `call-cause-type-unreachable` | 963 | `find_cause` looks for a type that cannot occur (E0350) | `check/1093-cause-cannot-occur` | ok |
| `call-discard-forbidden` | 687 | `let _ =` discards a `Result`, resource or task (E0331) | `check/1055-discarded-result` | ok |
| `call-method-ambiguous` | 481 | method supplied by two interfaces (E0220) | `check/1064-ambiguous-method` | ok |
| `call-method-receiver-missing` | 481 | method reached through a type or interface instead of a value (E0199) | `check/1063-unknown-type-member` | ok |
| `call-positional-type-duplicate` | 446 | two positional parameters share a type (E0310) | `check/1051-positional-same-type` | ok |
| `call-propagate-result-mismatch` | 688 | `?` in a function or closure whose result does not fit (E0320) | `check/1053-try-mismatch` | ok |
| `call-release-todo-forbidden` | 689 | `todo` in a release build (E0340) | — | (c) no emitter (old E0340); #636 |
| `call-return-missing` | 685 | final expression of a statement body never used (no `return`) (E0330) | `check/1100-missing-return` | ok |
| `call-type-argument-missing` | 582, 2053 | type argument of a call cannot be inferred (E0210) | `check/1077-interface-path-infer` | ok |
| `call-union-method-missing` | 966 | union member lacks the interface of a called method (E0351) | `check/1092-union-lacks-interface` | ok |
| `call-union-signature-mismatch` | 966 | interface method's signature differs by union member (E0351) | `check/1092-union-lacks-interface` | ok |
| `call-value-unused` | 383, 687 | value never used (E0330) | `check/1054-unused-value` | ok |
| `capability-storage-forbidden` | 580, 582, 810, 1445 | capability or task stored in a `var`, a collection, a type argument or a closure result (E0440) | `check/1106-test-api-misuse` | ok |
| `closure-capability-capture-forbidden` | 460, 811, 1445 | closure captures a capability or task (E0441) | `check/1145-second-class-tuple` | ok |
| `closure-capture-immutable` | 461, 1336 | closure assigns to, or calls `mut self` on, a captured variable (E0420) | `check/1068-mut-self-receiver` | ok |
| `closure-parameter-type-missing` | 458 | function literal parameter type cannot be inferred (E0210) | `check/1233-literal-capture` | ok |
| `closure-resource-capture-forbidden` | 1116, 1445 | closure captures a resource (E0421) | `check/1142-closure-captures-resource` | ok |
| `contract-allocation-forbidden` | 1106 | `noalloc` function allocates (E0730) | — | (c) no emitter (old E0730); #638 |
| `contract-clause-not-pure` | 1361 | impure expression in a contract (E0720) | — | (c) no emitter (old E0720); #637 |
| `contract-divisor-zero` | 596, 1310, 1325 | integer divisor may be zero (E0710) | `check/1131-overflowing-interval` | ok |
| `contract-matching-pattern-invalid` | 1312 | `matching` pattern outside the subset or too large (E0702) | `check/1153-matching-pattern-subset` | ok |
| `contract-refinement-not-proved` | 1310, 1339, 1348 | value not proved to lie in its refinement (E0700) | `check/1131-overflowing-interval` | ok |
| `contract-requires-violated` | 1362 | call makes a `requires` clause certainly false (E0701) | `check/1268-requires-certainly-false` | ok |
| `foreign-grant-missing` | 842, 853 | foreign item in a package the manifest does not grant (E0900) | `check/1130-foreign-without-grant` | ok |
| `foreign-signature-type-invalid` | 873 | parameter or result type that cannot cross to C (E0901) | `check/1131-foreign-no-grants-table` | ok |
| `foreign-symbol-invalid` | 854 | foreign symbol is not a C identifier (E0902) | `check/1138-foreign-symbol-not-identifier` | ok |
| `foreign-try-catch` | 2058 | `try`, `catch`, `throw` (E0020) | `check/1025-foreign-idiom-names` | ok |
| `format-conversion-redundant` | 367 | conversion to the type the value already has (E0010) | `check/1262-conversion-to-own-type` | ok |
| `format-literal-conversion-redundant` | 367 | conversion of a literal (type belongs on the binding) (E0010) | `check/1266-conversion-literal-in-context` | ok |
| `format-loop-condition-redundant` | 646 | — | — | skipped: D-56/D-57/D-62 |
| `format-negated-test-redundant` | 1465 | — | — | skipped: D-56/D-57/D-62 |
| `format-return-redundant` | 685 | — | — | skipped: D-56/D-57/D-62 |
| `import-alias-ambiguous` | 255 | one alias names two modules (E0159) | `check/1120-one-alias-two-modules` | ok |
| `import-alias-duplicate` | 255 | one module imported under two aliases (E0159) | `check/1116-second-alias` | ok |
| `import-alias-redundant` | 255 | alias on an import that does not clash (E0158) | `check/1115-alias-without-clash` | ok |
| `import-cycle-forbidden` | 258 | import cycle (E0154) | `check/1006-import-cycle` | ok |
| `import-item-forbidden` | 617 | import path names an item, not a module (E0160) | `check/1017-import-names-an-item` | ok |
| `import-module-unknown` | 253 | import of a module that does not exist (E0198) | `check/1010-unknown-module` | ok |
| `import-name-unused` | 618, 2050 | import never used (E0162) | `check/1008-unused-import` | ok |
| `import-qualifier-duplicate` | 255 | import binds a qualifier already bound, by another import or by a module item (ruling #618) (E0153) | `check/1004-import-clash` | ok |
| `lex-closing-delimiter-misplaced` | 89 | block string's closing delimiter not on the last content line (E0008) | `lex/1046-block-closing-alone` | ok |
| `lex-escape-invalid` | 73 | unknown or malformed escape in a string literal (E0004) | `check/1205-matching-pattern-lexer-escape` | ok |
| `lex-identifier-invalid` | 25 | identifier does not have the shape its kind needs (E0002) | `lex/1004-camel-case` | ok |
| `lex-number-suffix-invalid` | 46 | letter directly after a number literal (octal prefix, unit suffix, other) (E0003) | `lex/1015-letter-after-number` | ok |
| `lex-placeholder-invalid` | 64 | placeholder holds something other than one simple expression (E0007) | `lex/1038-string-in-placeholder` | ok |
| `lex-placeholder-missing` | 70 | `f` literal with no placeholder (E0006) | `lex/1045-f-without-placeholder` | ok |
| `lex-string-not-closed` | 75 | line break inside a one-line string literal (E0005) | `lex/1007-line-break-in-string` | ok |
| `lex-whitespace-forbidden` | 15 | tab or carriage return in source (E0001) | `lex/1001-tab` | ok |
| `match-arm-unreachable` | 625 | `match` arm never reached (E0108) | `check/1124-match-unreachable-arm` | ok |
| `match-arms-not-exhaustive` | 9, 625, 2029, 2040, 2050, 2054 | `match` does not cover every value (E0107) | `check/1121-match-not-exhaustive` | ok |
| `match-binding-pattern-refutable` | 612, 784 | refutable pattern in a `let`, a `for` or a parameter (E0109) | `check/1060-refutable-let` | ok |
| `match-coverage-uncheckable` | 625 | `match` too large to check for exhaustiveness (E0107) | `check/1129-match-too-large` | ok |
| `match-guard-not-diverging` | 781 | `guard` `else` block can fall through (E0112) | `check/1127-guard-else-falls-through` | ok |
| `match-guard-pattern-invalid` | 779 | `guard let` pattern is not `Some` or `Ok` (E0111) | `parse/1065-guard-pattern-not-some-or-ok` | (a) L779 covers a refutable `p`; aglet: `match-guard-pattern-refutable` |
| `match-loop-pattern-invalid` | 629 | `while let` pattern is not `Some(p)` (E0110) | `check/1126-while-let-not-some` | ok; spec gap: refutable `p` (`match-loop-pattern-refutable`) uncited |
| `name-attribute-unknown` | 497 | — | — | skipped: D-56/D-57/D-62 |
| `name-binding-immutable` | 615 | assignment to, or `mut self` call on, an immutable binding (E0400) | `check/1048-type-mismatch` | (a) L615 covers a place that starts at a temporary; aglet: `syntax-assignment-target-invalid` |
| `name-binding-unused` | 618, 782 | binding never used (E0161) | `check/1012-rebind-same-block` | ok |
| `name-constructor-value-forbidden` | 410 | constructor with several fields used as a value (E0199) | `check/1173-ctor-value-fields` | ok |
| `name-function-deprecated` | 517, 527 | use of a deprecated function or method (E0170) | `check/1039-deprecated-use` | ok |
| `name-member-unknown` | 1339 | module, type, interface or type parameter has no such member (E0199) | `check/1012-map-set-is-empty-misuse` | ok |
| `name-module-line-mismatch` | 251 | `module` line does not match the file's directory (E0150) | `check/1001-module-path-mismatch` | ok |
| `name-plain-placeholder-forbidden` | 71 | `{name}` in a plain string literal (E0163) | `check/1022-placeholder-in-plain-literal` | ok |
| `name-prelude-redefinition-forbidden` | 616 | item named after a prelude name (E0196) | `check/1038-redefine-prelude` | ok |
| `name-private-type-exposed` | 259 | private type shown by a `pub` signature (E0197) | `check/1035-private-member` | ok |
| `name-qualifier-invalid` | 252 | dotted qualifier at a use (E0155) | `check/1112-dotted-qualifier` | ok |
| `name-self-misplaced` | 448 | `self` outside the first parameter of a method (E0194) | `check/1273-self-outside-receiver` | ok |
| `name-shadowing-forbidden` | 616 | name rebound in the same block, name bound twice in one pattern or parameter list, type parameter reusing a type or prelude name (E0160) | `check/1012-rebind-same-block` | ok |
| `name-spec-directory-forbidden` | 251 | `src/spec/` directory holds modules (E0150) | `check/1111-src-spec-reserved` | ok |
| `name-variant-duplicate` | 257 | variant name used twice in one module (E0152) | `check/1003-duplicate-variant` | ok |
| `package-handle-duplicate` | 254 | dependency handle declared twice (E0157) | `check/1113-handles` | ok |
| `package-handle-invalid` | 254 | dependency handle reserved or malformed (E0157) | `check/1113-handles` | ok |
| `package-hash-mismatch` | 256 | package does not match its hash (E0922) | — | (c) no emitter; #557 |
| `package-interface-misplaced` | 283 | `api.agli` in a directory with no module (E0930) | `api/1001-stale` | ok |
| `package-interface-missing` | 283 | `api.agli` missing (E0930) | `api/1001-stale` | ok |
| `package-interface-stale` | 283 | `api.agli` stale (E0930) | `api/1001-stale` | ok |
| `package-lock-missing` | 256 | `agl.lock` missing (E0920) | — | (c) no emitter; #557 |
| `package-lock-stale` | 256 | `agl.lock` out of date (E0920) | — | (c) no emitter; #557 |
| `package-manifest-invalid` | 236 | `agl.toml` is not valid TOML or has the wrong shape (E0940) | `check/1027-reserved-package-name` | ok |
| `package-revision-duplicate` | 256 | two revisions of one package (E0921) | `check/1473-two-revisions` | ok |
| `resource-defer-target-invalid` | 1132 | `defer` of something that is not a call (E0505) | `parse/1091-defer-not-call` | ok |
| `resource-loan-consumed` | 1110, 1150 | lent resource finished or given away (E0503) | `check/1146-second-class-var` | ok |
| `resource-requires-method-invalid` | 1113 | `requires` names a method that does not take `take self` (E0504) | `check/1231-requires-not-method` | ok |
| `resource-requires-method-unknown` | 1113 | `requires` names a method the type does not have (E0504) | `check/1231-requires-not-method` | ok |
| `resource-requires-missing` | 1113, 1115, 1128 | resource type holds a value that must be finished but declares no `requires` (E0506) | `check/1235-requires-not-declared` | ok |
| `resource-storage-forbidden` | 580, 582, 857, 1115, 1267, 1445 | resource held in a `var`, a list, a message, a plain record field or a type argument (E0422) | `check/1130-testing-handle-arguments` | ok |
| `resource-take-target-invalid` | 448 | `take self` or `take` on a type that is not a resource or task (E0502) | `check/1068-mut-self-receiver` | ok |
| `resource-value-consumed` | 1110 | resource used after it was given away (E0501) | `check/1156-used-after-take` | ok |
| `resource-value-not-finished` | 1113 | resource not finished on some path, dropped by `_`, `..` or a temporary, or taken apart (E0500) | `check/1151-resource-stored` | ok |
| `select-arm-invalid` | 1264 | `select` arm is not a direct `recv` or `send` (E0620) | `check/1210-select-arm-not-channel` | ok |
| `select-channel-arm-missing` | 1269 | `select` with no channel arm (E0623) | `check/1213-select-no-channel-arm` | ok |
| `select-else-missing` | 1269 | every `select` arm guarded and no `else` arm (E0622) | `check/1212-select-else` | ok |
| `select-else-unreachable` | 1269 | `select` `else` arm that can never run (E0622) | `check/1212-select-else` | ok |
| `select-guard-not-pure` | 1266 | `select` guard is not pure (E0624) | `check/1303-guard-impure` | ok |
| `syntax-attribute-forbidden` | 498 | — | — | skipped: D-56/D-57/D-62 |
| `syntax-attribute-spelling-stale` | 505 | — | — | skipped: D-56/D-57/D-62 |
| `syntax-enclosing-loop-missing` | 630 | `break` or `continue` outside a loop (E0061) | `check/1174-stray-jump-stops-names` | ok |
| `syntax-jump-label-unknown` | 651 | jump names a label that labels no enclosing loop (E0063) | `parse/1094-label-not-needed` | ok |
| `syntax-loop-label-duplicate` | 652 | label repeats the label of an enclosing loop (E0063) | `parse/1094-label-not-needed` | ok |
| `syntax-loop-label-missing` | 650, 651 | `break` or `continue` that needs a label (E0062) | `parse/1093-label-needed` | ok |
| `syntax-loop-label-unused` | 651 | label that no jump needs (E0063) | `parse/1094-label-not-needed` | ok |
| `syntax-range-end-ambiguous` | 633 | — | `parse/1183-range-end-ambiguous` | ok |
| `syntax-tuple-element-missing` | 226 | tuple pattern or expression with one element (E0050) | `parse/1041-one-element-tuple` | ok |
| `task-locked-contents-invalid` | 1061, 1062 | `Locked` contents hold a handle or a function (E0610) | `check/1301-message-handle` | ok |
| `task-message-type-invalid` | 1062 | channel message type holds a `Receiver` or a function (E0611) | `check/1301-message-handle` | ok |
| `test-bench-misplaced` | 1376 | bench outside `spec/` (E0800) | `check/1376-bench-outside-spec` | ok |
| `test-helper-unused` | 1411 | helper in a test file that nothing calls (E0803) | `check/1105-system-io` | ok |
| `test-inputs-unsatisfiable` | 1365 | generated inputs almost all fail `requires` (E0830) | `test/1046-contract-e0830` | ok |
| `test-integration-item-forbidden` | 1414 | integration test item or impl reached from another file (E0821) | `check/1105-system-io` | ok |
| `test-item-use-forbidden` | 1414 | test-file item used by code outside the module's test files (E0801) | `check/1103-test-file-item-used` | ok |
| `test-shipped-impl-forbidden` | 1414 | `impl` in a test file for shipped type and interface (E0801) | `check/1103-test-file-item-used` | ok |
| `test-signature-invalid` | 1411 | `test_` function with another signature (E0802) | `check/1250-test-prefix-signature` | (a) L1411 also cites it for any use of a `test_` function; aglet: `test-call-forbidden` |
| `test-simulation-forbidden` | 840 | `std.testing` used outside a test file (E0820) | `check/1104-testing-outside-tests` | ok |
| `test-system-io-forbidden` | 841 | `t.system()` outside an integration test (E0821) | `check/1105-system-io` | ok |
| `test-type-forbidden` | 1414 | `Test` named outside a test file (E0800) | `check/1102-test-outside-test-file` | ok |
| `type-annotation-missing` | 614 | type of a binding or conversion source cannot be inferred (E0210) | `check/1050-cannot-infer` | ok |
| `type-argument-count-mismatch` | 580 | wrong number of type arguments on a type (E0200) | `check/1088-member-not-in-bound` | ok |
| `type-associated-function-ambiguous` | 555 | associated function of two interfaces clashes (E0220) | `check/1064-ambiguous-method` | ok |
| `type-bound-not-satisfied` | 580, 604, 966, 1311 | type does not implement an interface a bound, `main`, an `f` placeholder or an interface path needs (E0240) | `check/1076-bound-not-met` | ok |
| `type-constant-cycle-forbidden` | 483 | constant needs its own value (E0260) | `check/1168-cyclic-constants` | ok |
| `type-constant-foreign-forbidden` | 483 | constant initializer reaches a foreign call (E0263) | `check/1359-foreign-constant-dependency-value-call-local-then-direct` | ok |
| `type-constant-traps` | 483 | constant initializer traps (E0261) | `check/1153-constant-past-instance-limit` | ok |
| `type-constant-unfinished` | 483 | constant initializer does not finish within the budget (E0262) | `check/1180-unfinished-constants` | ok |
| `type-conversion-lossy` | 366 | conversion by type name that can lose information (E0202) | `check/1071-type-as-value` | ok |
| `type-data-not-satisfied` | 556, 580, 1413 | type is not `Data` where `Data` is needed (E0250) | `check/1076-bound-not-met` | ok |
| `type-impl-duplicate` | 555, 1311 | second `impl` of one interface for one type, a refinement of a base that has it included (E0231) | `check/1084-duplicate-impl` | ok |
| `type-impl-member-missing` | 554 | `impl` lacks members its interface declares (E0230) | `check/1082-impl-conformance` | ok |
| `type-impl-misplaced` | 555 | `impl` outside the interface's or the type's module (E0231) | `check/1083-misplaced-impl` | ok |
| `type-impl-pub-forbidden` | 555 | `pub` on a member of an `impl Interface for Type` (E0232) | `check/1079-pub-in-impl` | ok |
| `type-impl-signature-mismatch` | 554 | `impl` member does not match the interface's signature (E0230) | `check/1082-impl-conformance` | ok |
| `type-instantiation-unbounded` | 580 | generic type or function needs a copy for ever larger types (E0251) | `check/1130-std-ord-cycle` | ok |
| `type-json-not-satisfied` | 580, 581, 1736 | type has no JSON codec (E0253) | `check/1191-std-type-args` | ok |
| `type-literal-unrepresentable` | 40, 364, 372, 640 | literal outside the range of its type, or of a refinement's base (E0201) | `check/1049-literal-out-of-range` | ok |
| `type-main-signature-invalid` | 261 | root `pub fn main` has the wrong signature (E0195) | `check/1221-main-shape-params` | ok |
| `type-opaque-construction-forbidden` | 259 | value of a `pub opaque` type made outside its module (E0197) | `check/1072-refinement-of` | ok |
| `type-range-bounds-mismatch` | 639 | — | `check/1489-range-bounds-mismatch` | ok |
| `type-refinement-base-oversized` | 1310 | refinement base larger than 1024 types (E0254) | `check/1315-refinement-base-too-large` | ok |
| `type-refinement-chain-excessive` | 1310 | refinement base chain deeper than 128 levels (E0254) | `check/1298-refinement-chain-past-depth-cap` | ok |
| `type-refinement-cycle-forbidden` | 1310 | refinement base cycle (E0254) | `check/1130-refinement-base-cycle` | ok |
| `type-sql-statement-invalid` | 59, 1962 | SQL statement is not a plain literal (E0910) | `check/1073-sql-statement-not-literal` | ok |
| `type-tag-field-forbidden` | 1736 | variant field named `tag` (E0252) | `check/1194-json-codecs` | ok |
| `type-union-member-duplicate` | 415 | member repeated in a union type (E0196) | `check/1094-bare-union` | ok |
| `type-union-member-invalid` | 415 | union member that is not a declared type (E0200) | `check/1094-bare-union` | ok |
| `type-union-misplaced` | 415 | union type used other than as `Result`'s error argument (E0200) | `check/1082-impl-conformance` | ok |
| `type-value-mismatch` | 367, 1360, 1445 | value's type differs from the expected type (E0200) | `api/1002-check-errors` | ok; both guesses (L1360 `old(result)`, a name bound in `ensures`) match aglet |
