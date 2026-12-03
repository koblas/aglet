# 021: Function results need `return`

**Implements:** DOC-SPEC (rev 271) 7 ("Block value" and "Function results"; "Discarding"), 14
(E0010). **Decision:** D-36 (DOC-NOTES, accepted 3 Dec, U-26). **Status:** built

## Scope

| In | Out |
| --- | --- |
| A function or closure body with statements whose final entry is a bare expression with a value: E0330 with a safe fix that inserts `return ` | The test redesign at rev 265 (`fn name(t: Test)`, `*_test.agl`, E0800–E0821): its own slice. `test` blocks still parse and check as before |
| A body `{ return x }`: not canonical, E0010; `agl fmt` prints `{ x }` | Run-time semantics of `return` (step 3) |
| Churn: every case, corpus example and spec example whose body has statements and a final value gains `return`; spec examples re-extracted from rev 271 | A body with statements that can fall off its end without `return` in a non-`()` function: unchanged (today's E0200 on the block) |

## Design

**Terms.** A *function body* is the `Block` child of a `FnDecl` (free function, method, interface
default) or of a `Lambda`. `test`, `bench` and `law` blocks and `if`/`match`/block expressions are
not function bodies. A body *has statements* when it has two or more entries, or one entry that is
not an `ExprStmt` (`let`, `var`, assignment, `for`, `while`, `guard`, `return`, …). An empty body
has none. A single `if` or `match` is one expression: `fn f(c: Bool) -> Int { if c { 1 } else { 2 } }`
stays as it is, and its branches keep yielding their final expression.

**Checker** (`agl-check/src/types/infer.rs`). E0330 already lives in `Walk::discard`; the new
case extends the existing path, it does not add a second one.

- `setup` of a `Block` whose parent frame is `FnDecl` or `Lambda` and that has statements records
  `tail: Some(stmt)` when its last entry is an `ExprStmt`. `last_expr` stays as today, so the tail
  is still typed against the function's result: literals, empty lists and lambdas keep their
  expected type, and the block's type is the tail's, so no "falls off the end" E0200 cascades.
- When the result is `()` (no `->`, a written `-> ()`, or a closure result that resolves to `()`)
  the tail is a plain expression statement: `Expect::Discard`, and `discard` reports E0330 with
  today's review fix `let _ = ` (RT-4).
- Otherwise, leaving the tail `ExprStmt` with type `t` (a literal variable first takes its
  default, as `discard` does, so `fn() { g(); 1 }` is caught): unless `t` is `()`, `Never` or an
  unresolved variable, one E0330 at the expression, "this body has statements, so it returns
  with `return`", with a **safe** fix inserting `return ` at its start. A tail of unknown type
  (a std call) counts when the result is known and not `()` (RT-8). A tail that does not fit the
  result keeps its E0200 and gets E0330 too, worded "this value" (RT-3).
- A tail `if`/`match`/block is typed against the result, so its branches get no E0330 of their
  own; the one E0330 covers the whole expression and the fix gives `return if …` (RT-7). An
  `if` or `match` whose branches all leave is now `Never` under an expected type, so a body
  ending in one needs no `return`.
- A closure with no written or expected result types its tail against its fresh result variable,
  so `fn(x) { let y = x * 2; y }` gets E0330 and the fixed closure returns `Int` (RT-5).

- `codes.rs`: E0330's explain text gains the missing-`return` case and its fix.

**Formatter** (`agl-syntax/src/fmt`). `unit_results` already lists what the printer drops and the
self-check ignores (`-> ()`, `total: total`). It gains `returns: HashSet<u32>`: each `ReturnStmt`
with a value that is the only entry of a `Block` whose *direct* parent is a `FnDecl` or `Lambda`.
`{ return x }` as an `if` branch, a `match` arm or a `test`/`bench`/`law` block returns from the
enclosing function, so it is never touched. Its `return` token goes in `tokens` (so
`drop_token` keeps its comments), and `normalise` reads the node as an `ExprStmt`, so the
re-parsed `{ x }` matches. `atom_body` and `statement_if` treat a listed `ReturnStmt` as an
`ExprStmt`, so `fn f() -> Int { return 1 }` prints `{ 1 }` in one pass (idempotence). A lone
A body's last `return` or `return ()` (through redundant parentheses) goes in `nodes` with its
value; the builder skips it, and `Trivia::move_before` hands its comments to the body's `}`, so
`{ return }` prints `{}` and `{ g()` / `return }` prints `{ g() }` (RT-6, ruled at rev 274). E0010 follows from `check_file` unchanged.

**Churn.** Done mechanically: `agl check --fix` over `conformance/check/*` and the corpus
(`conformance/examples/`), then `agl fmt` for any `{ return x }`. No accepting case may gain a
`diagnostics.json`; rejecting cases whose spans move are re-blessed and read. Inline AGL in Rust
tests (`agl-check/src/lib.rs`, `fmt/tests.rs`, `cli.rs`) and the user docs read by
`docs_examples.rs` are churned by hand. `parse/`, `lex/` and `fmt/` cases never reach the
checker; they are churned too where a body has statements and a final value, so no case shows
the retired form, except where the input is deliberately malformed. Spec examples are
re-extracted from rev 271; `known-defects.json` and `fmt-defects.json` are re-keyed by section
and line. The section 12 `Test` signature listing and any example in the new test form that does
not parse are expected skips pointing at the tests slice. A rev 271 example with a `{ return x }`
body is a spec defect (W-2): decisions row and open item.

## Errors and recovery

- E0330 (missing `return`): one per body, at the tail expression; nothing else in the body
  changes, the block type is the tail's, so no E0200 follows. Applying the fix gives a clean file.
- E0330 (value in a `()` body): unchanged path and fix.
- E0010: unchanged mechanism; the fix is the formatter's output.

## Spec gaps

- **RT-1** Which bodies: `FnDecl` and `Lambda` only; `test`/`bench`/`law` keep their rules.
- **RT-2** "Contains any statement": two or more entries, or one non-`ExprStmt` entry. A lone
  `if`/`match` is a single expression.
- **RT-3** Ruled at rev 274: a tail that does not fit the result gets E0200 and E0330.
- **RT-4** A `()` function's tail value: E0330 with the `let _ =` review fix, not `return`.
- **RT-5** An inferred closure result is typed from the tail, which then gets E0330.
- **RT-6** Ruled at rev 274: a body's last `return` or `return ()` is E0010; `agl fmt` drops it
  and moves its comments before the `}`. `{ return x }` prints `{ x }`.
- **RT-8** A tail of unknown type in a function with a known non-`()` result: E0330.
- **RT-9** The fix may leave E0010 (`return if` can join onto one line); `agl fmt` settles it.
- **RT-7** One E0330 for a tail `if`/`match`, not one per branch.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `check/0036-function-results` | accepts | single-expression bodies (fn, method, closure), `return` in statement bodies, `()` bodies, tail `if`/`match` inside a single-expression body, `Never` tails, branch values, RT-1, RT-2 |
| `check/1100-missing-return` | rejects | E0330 + safe `return` fix in a fn, a method, a closure with an inferred result, a tail `match`; RT-5, RT-7 |
| `check/1101-missing-return-mismatch` | rejects | RT-3: E0200 + E0330; RT-4: `()` tail, written `-> ()` and an expected `fn() -> ()` closure get `let _ =` |
| `fmt/1051-final-return-dropped` | rejects (E0010) | a final `return`, `return ()`, `return (())`, with comments before, after and on the line; in a closure |
| `fmt/1050-return-only-body` | rejects (E0010) | `{ return x }` in fn and lambda becomes `{ x }`, comment kept; `{ return }` becomes `{}` |
| `fmt/0026-return-kept` | accepts | `return` in an `if` branch, a `match` arm, a guard `else`, a loop body, an `if` in a lambda, a `test` block; `{ // c` / `return }` |

The check harness applies each safe fix alone and re-checks (`conformance.rs::check_fixes`), so
`1100`'s fixes are proven to clear their E0330 and add nothing.

## Review

- spec-reviewer (design, 5a371fc): fix-then-ship. 6 MAJOR fixed before build: RT-3 now emits E0330
  with E0200; `Unknown` tails count (RT-8); `{ return }` is E0010 (RT-6, trailing form open item);
  case numbers settled by main's four-digit scheme (C-4, PR #28); RT-1 pinned with `law`/`test`;
  decisions RT-1 to RT-9 recorded.
  MINORs 7–10 fixed with cases; 11 (separate spec-example commit) done as its own commit.
- rust-reviewer (review, c8823f1): fix-then-ship — 2 MAJOR fixed: no E0330 on a tail with its own
  error (diagnostics inside the tail, or an `Unknown` that does not trace to std); the E0200-only
  exception reads the recorded mismatch, not the last diagnostic. MINORs fixed: one comment rule in
  `lone_return`, simpler control flow, more `fmt/1050` cases. Not fixed: `return // c` then a value
  on the next line parses as two statements, so it is not a lone `return x`.
- spec-reviewer (review, c8823f1): fix-then-ship — 3 MAJOR fixed: `check/1081` and `check/1065`
  restored from main (the churn's `agl fmt` had made 1081's PM-12 input canonical); a `()` tail and
  an `if` with no `else` give E0200 alone (`check/1101`); RT-8 pinned in `check/1100`. MINORs fixed:
  all-arms-leave `match` and `bench` pinned in `check/0036`; `{ return () }` and a commented
  `{ return }` folded into the RT-6 open item.
- rust-reviewer (RT-6 delta, 3b91db0): fix-then-ship — 2 MAJOR fixed: a comment inside a
  `return (…)` value keeps the statement; a trailing run of valueless returns goes as a whole
  (both pinned in `fmt/1051`). Deferred: `return ()` in a non-`()` function is dropped too (E0200
  before and after); `fn f() { // c` + empty body indents its `}` (pre-existing, open item F-26).
