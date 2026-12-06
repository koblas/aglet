# 022: Tests are functions in test files

**Implements:** DOC-SPEC (rev 274) 1 (reserved words), 2 (grammar: no `TestDecl`), 3 (prelude
`Test`), 5 (deprecation: test files exempt from E0170), 8 ("Simulation and the real world"),
12 ("Tests"), 14 (E0028, E0043, E0800, E0801, E0820, E0821 rejecting side, E0830). DOC-SPEC 16
item 21 (the user's 3 December redesign, rev 265, refined to rev 271). **Status:** built

## Scope

| In | Out (open item) |
| --- | --- |
| `test`, `integration`, `expect` and `forall` lex as names. `TestDecl`, `ExpectStmt`, `ForallStmt`, `Binder` and the parser's test context leave the grammar; E0055 is retired | Running tests, `agl test`, generators, shrinking, `t.forall`'s 100 runs, and the runner's test-function predicate (TS-6): build steps 3 and 6 (TS-O1) |
| E0043 in the parser (`test name { }`, `test "…" { }`, `integration test …`, a statement `expect …`, `assert_eq!` / `assert_ne!`, `func TestX(…)`), the lexer (`#[test]`) and the checker (unknown names `expect`, `assert_eq`, `assert_ne`, as in `expect(ok)`) | `spec/*.spec.agl` and `spec/*.integration.agl`: §3 does not say what `module` line a file under `spec/` carries, so the checker does not load `spec/` yet; with it, E0821's accepting side (TS-O2, a ruling) |
| `.expect(…)` is an ordinary member name; the checker's method idioms give it E0028 like `.unwrap()` | Fenced examples in `///` comments compiled as test bodies (rev 271): needs a doc-comment code extractor and per-example synthetic units (TS-O3) |
| Checker: test files (`src/**/*_test.agl`), the prelude capability `Test` with its API typed, E0800, E0801, E0820 (`std.testing` outside a test file), E0821 (`t.system()` in a `src/` test file), the E0170 exemption in test files | E0830 at run time (TS-5); second-class rules for `Test` (E0440/E0441 are not built for any capability yet) |
| Formatter: the `TestDecl` / `ForallStmt` layouts go | |
| Churn: every case, corpus example, doc page and Rust test that wrote a `test` block; spec examples re-extracted from rev 274 | |

## Design

**Syntax** (`agl-syntax`). `Keyword::{Test, Integration, Expect, Forall}`, the node kinds
`TestDecl`, `ExpectStmt`, `ForallStmt` and `Binder`, `Parser::in_test` and E0055 are deleted.
Item- and statement-start keyword sets lose the four words. `idioms::foreign_test` runs on the
error path only, so `expect(x)`, `let test = 1` and a function named `forall` parse; it gives
E0043 for `test` (or `integration test`) at the start of an item or statement followed by a
name or a string, `expect` at the start of a statement followed by an operand, and `func Test…`.
`assert_eq!` / `assert_ne!` take E0043 in the macro rule, ahead of E0029. The lexer reports
`#[test]` as one E0043 token instead of E0018 at `#`. `.take(` keeps its keyword rule; `.expect(`
is an ordinary member.

**Checker** (`agl-check`).

- *File kinds.* `Package::test_file` holds, per unit, whether its path is
  `src/…/<name>_test.agl` with a non-empty `<name>` (`modules::is_test_path`). It is a sibling in
  its module's directory, so E0150 and the shared namespace need no change.
- *`Test` in the prelude.* Added to `PRELUDE_TYPES` and `NOT_DATA_PRELUDE`. `Env::member` on a
  `Test` value calls `test_member`: the field `io: Io`, and `Found::Prelude(sig)` for the
  methods `equal<T: Data>(self, got: T; want: T)`, `not_equal<T: Data>(self, got: T; unwanted: T)`,
  `check(self; that: Bool, reason: String)`, `fail(self, reason: String) -> Never`,
  `forall<T: Data>(self, body: fn(Test, T))`, `simulated(self; seed: Int) -> Io`,
  `system(self) -> Io`. `value_member` instantiates the signature like any method's. The `T: Data`
  bound comes from `written_bounds` for the `TEST_OWNER` parameter, so an unmet bound is the
  ordinary E0250. `Test` is closed (`Env::closed`): any other member is E0199. Explicit type
  arguments need nothing new: `explicit_type_args` unifies `t.forall<(A, B)>`'s with `T` before
  the closure is typed.
- *E0800.* In a file that is not a test file, an unqualified type name that resolves to the
  prelude `Test` (any type position: parameter, annotation, type argument, field, function type)
  is E0800 at the name (`Walk::test_upper`). The type still lowers to `Test`, so its uses do not
  cascade.
- *E0801.* `Package::may_use(unit, decl)`: an item of a test file may be used only from a test
  file of the same module. The scope walk checks value names, type and constructor names and
  qualified `m.x` (after E0197, which wins for a private item); the member pass checks methods
  reached through a value or `T.m`. An interface `impl` in a test file is E0801 at its target type
  unless the type or the interface is declared in a test file (`types/test_impls.rs`, TS-10),
  since other code would otherwise rely on an impl that builds leave out.
- *E0820.* A use of a listed `std.testing` value outside a test file, at `testing.x`. An unknown
  member keeps its E0199 alone.
- *E0821.* A call of `t.system()`: no file the checker loads is an integration file. Its result
  is still `Io`.
- *Deprecation.* `deprecated_use` and `deprecated_method` return early in a test file. The old
  exemption, "inside `test f { }` for `f` itself", is gone.
- `FnCx::Test` becomes `FnCx::Bench`; `law` keeps its `Bool` block.

**Churn.** Corpus programs moved their tests into a companion `NNN-name_test.agl` beside the
program (same `module` line, its own imports). `expect a == b` became `t.equal(a, want: b)`, and
any other `expect e` became `t.check(that: e, reason: "…")`. The syntax corpus harness parses and
fmt-checks each companion, and requires its program to be in the manifest. The check harness adds
the companion as `src/main_test.agl`. Check cases that used `test` blocks gained a
`src/main_test.agl`. Cases 1002 and 1027, which used `test` as the reserved word, now use `match`.
`spec-examples.py` treats a block whose first line is `// Test` as a signature listing.

## Errors and recovery

| Code | Where | After it |
| --- | --- | --- |
| E0043 | Parser error path at the foreign word; lexer at `#[test]`; checker at an unknown `expect` / `assert_eq` / `assert_ne` | Ordinary recovery; no E0050 or E0199 for the same site |
| E0028 | Checker, `.expect(` on a prelude, std or closed type | Call is `Unknown` (as `.unwrap`) |
| E0800 | `Test` type name outside a test file | Type is `Test`; uses of `t` add nothing |
| E0801 | Use of a test-file item from other code; an interface impl in a test file for ordinary types | Item resolves; no E0199. E0197 alone for a private item |
| E0820 | `testing.x` outside a test file | Member types as before |
| E0821 | `t.system()` | Result `Io` |
| E0250 | `T: Data` unmet on `equal`, `not_equal`, `forall` | As any bound |

An item-level E0043 (`test "x" { … }`) recovers like any bad item: to the next line that starts
with an item keyword. A second test block directly after it is skipped with it, so it gets no
report of its own until the first is fixed.

## Spec gaps

- **TS-1** What a test file is: `src/…/<name>_test.agl` with a non-empty `<name>`. `test.agl` and
  `_test.agl` are ordinary files (`check/1102`).
- **TS-2** E0800's scope. The code table says "outside a test function"; §12 says `Test` "exists
  only in test files" and that helpers take `t`. Reading: outside a test *file*; a helper in a test
  file may take `t: Test` with other parameters (`check/0037`). A wording defect for the user.
- **TS-3** Who may use a test-file item. §12 says "no other file"; read literally that covers a
  sibling test file too, yet test files "share their module's namespace". Built: any test file of
  the same module may; every other file, of this module or another, gets E0801. A ruling for the
  user, pinned both ways by `check/0037` and `check/1103`.
- **TS-4** What E0820 catches. `t.io` and `t.simulated` cannot appear outside a test file (E0800
  first), so as written E0820 is unreachable. Built: a `std.testing` use outside a test file
  (`check/1104`, `check/0016`). `Io.simulated(seed:)` is gone from rev 274. A ruling for the user.
- **TS-5** E0830 is the generator discard ratio, a run-time report. A type that cannot be
  generated at all fails `T: Data` on `t.forall<T>` and is E0250 (`check/1106`).
- **TS-6** What a test is, for the runner: a top-level private `fn` in a test file with no type
  parameters and exactly one positional parameter of type `Test`, of any name, returning `()` or
  `Result<(), E>`. Anything else in a test file is a helper. No diagnostic is defined for a near
  miss (`pub`, another result); the runner (step 3) owns the predicate and its tests.
- **TS-7** `.expect(…)` is E0028 in the checker, on the same types as `.unwrap()`: a package type
  may define its own `expect` (`check/0037`, `check/1066`).
- **TS-8** Imports in a test file feed the module import graph as any file's do, so a test file
  cannot import a module that imports its own (E0154, `check/1108`).
- **TS-9** Spec defect (W-2): §8 item 5 still says "An `integration test` runs compiled", the
  retired form. Read as "an integration test function". Open item for the user.
- **TS-10** An interface `impl` in a test file. The spec is silent; such an impl would let
  ordinary code satisfy a bound or use an operator that builds then lose. Built: E0801 at the
  impl unless its type or interface is declared in a test file; inherent impls are fine, and each
  use of their methods outside the tests is E0801 (`check/1103`, `check/0037`). A ruling for the
  user.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `lex/0002-keywords` | accepts | `test`, `integration`, `expect`, `forall` now lex as `lower` |
| `parse/0012-test-functions-and-bench` | accepts | a test function, a `Result` test, a bench |
| `parse/0020-test-words-as-names` | accepts | the four words as names, fields, labels, calls; `t.forall<…>` |
| `parse/1008-test-idioms` | rejects | E0043 for every parser and lexer form, one per site |
| `parse/1059-forall-block-is-gone` | rejects | the old `forall (x: T) { }` is an ordinary E0050 |
| `parse/1011-doc-comment-before-bench` | rejects | E0060 before `bench` |
| `parse/1077-member-keyword-idioms` | rejects | `.take(` only |
| `lex/1055-test-attribute` | rejects | `#[test]` as one E0043 error token; `#[test` without `]` is E0018 |
| `check/0037-test-files` | accepts | two test files sharing a helper (TS-3), helper with `t`, private items, the whole `Test` API, `?` in a `Result` test, `t.forall<(A, B)>` with a tuple-pattern closure, deprecated calls of a function and of methods (E0170 exemption), user functions named `expect` and `assert_eq`, a package `expect` method (TS-7), an impl for a test-file type (TS-10), a second module's test file |
| `check/0016-std-testing` | accepts | `std.testing` in a test file with `t.io` |
| `check/1102-test-outside-test-file` | rejects | E0800 (field, parameter, type argument, function type, a `Test.m` path; `test.agl`, `_test.agl`), E0196 for `type Test` |
| `check/1103-test-file-item-used` | rejects | E0801 (value, type, constructor, qualified value and pattern, method, static method, bound, impl, another module's test file from a test file), E0197 alone for a private one, E0231 alone for a misplaced impl, E0160 alone for a shadowing local |
| `check/1104-testing-outside-tests` | rejects | E0820 |
| `check/1105-system-io` | rejects | E0821 |
| `check/1106-test-api-misuse` | rejects | E0250, E0199, E0200 on the `Test` API |
| `check/1107-test-idiom-names` | rejects | checker E0043 |
| `check/1108-test-file-import-cycle` | rejects | E0154 through a test file (TS-8) |
| `check/1066-method-idioms` | rejects | `.expect(…)` E0028 |
| `check/1039-deprecated-use` | rejects | E0170 outside test files |
| Corpus (40 companions), spec example 022 (the §12 test file, parses and is canonical) | accepts | migration |

The §12 `Test` signature listing is now a listing skip, like section 13's. The old spec example
023 (the test file) is now 022.

## Review

- spec-reviewer (design, c83f6fd): fix-then-ship. 5 MAJOR fixed before code: E0821's rejecting
  side built; checker E0043 for `expect(…)`; impls in test files (TS-10); pinning cases for TS-1,
  TS-7, TS-8 and `type Test`; TS-6 recorded. MINORs: E0197 wins over E0801 (built); TS-2 and TS-4
  go to the user as defects.
- spec-reviewer (review, dcaf52b): fix-then-ship. 4 MAJOR fixed: E0801 after E0160 on a
  shadowing local; E0800 for a `Test.m` path; pinning cases for deprecated methods in test files
  and for a test file using another module's test-file item. MINORs fixed: checker E0043
  accepting case, TS-6 to the user, N-32 and TST-1 records. Deferred: `expect [1] == [1]` gives
  E0032, not E0043; `impl Test` gives E0231 beside E0800.
- rust-reviewer (review, dcaf52b): fix-then-ship. 3 MAJOR fixed: E0801 for a test-file interface
  as a bound; no E0801 beside E0231 on a misplaced impl; cases for `T.m` and qualified patterns.
  MINORs fixed: one `TEST_ADVICE` in `codes.rs`, named sentinel owners, `is_test_path` unit
  tests, `lex/1055`. Deferred: `expect -` then `}` is E0050.
- Gate on 05ab188 (rebased on #30): `verify.sh` rustc rc=0, fmt rc=0, clippy rc=0, test rc=0.

### Deferred

| # | Finding | Reason |
| --- | --- | --- |
| TS-D1 | **Done in design 053 (#38).** `expect [1] == [1]` as a statement gives E0032 at `[`, not E0043 at `expect` | Still one diagnostic; the parser's operand set would need `[` without breaking an index |
| TS-D2 | **Done in design 053 (#38).** `impl Test { }` gives E0231 beside E0800 at the same name | Pick which one stands with the next checker slice touching impls |
| TS-D3 | **Done in design 053 (#38).** `expect -` then `}` gives E0050 at `}`, not E0043 | One diagnostic, low value |
