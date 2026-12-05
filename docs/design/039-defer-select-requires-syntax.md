# 039: Syntax for defer, select and requires on resource types

**Implements:** DOC-SPEC (rev 400) 1 (reserved words `select`, `defer`), 2 (`TypeDecl` with
`Requires`, `Stmt` `"defer" Expr`, `Primary` `Select`, `SelArm`), 7 ("Defer", "Select"),
10 (rule 4 `requires`; "Defer": E0505), 11 ("Select", grammar only), 14 (`agl fmt`).
**Pitfalls:** IMP-4 (arms end with `,`), W-2. **Issues:** #171. **Status:** built

## Scope

| In | Out (owner) |
| --- | --- |
| `select` and `defer` reserved; a program using either as a name is E0050 | Typing of `select`, guards, arms, bindings; E0620, E0621, E0622 (#174 SEL-1) |
| `TypeDecl` `[ Requires ]`, in `.agl` and `.agli` | E0500 with `requires`, E0504 (#173 RS-2) |
| `"defer" Expr` statement, and E0505 (decidable from syntax, below) | What a deferred call does, its order, `?` on it (#173, runtime later) |
| `select { … }` with `SelArm` and `else` arms, as a `Primary` (so `select { … }?` parses) | The stream runtime (#175), std signatures (#172) |
| Select-arm scope in the checker; `defer` lowered as not built | Running deferred calls (#173) |
| `agl fmt` layout and round trip for all three, comments in select arms | |
| Re-extract `conformance/spec-examples/` at rev 400 (its §10 `defer` examples) | §11 is a listing section for the extractor, so the `select` example stays out; a parse case copies it |

## Design

All in `agl-syntax`.

- **Lexer.** `Keyword::Select = "select"`, `Keyword::Defer = "defer"`. Nothing else changes: the
  E0002 rename fix already refuses to land on a reserved word.
- **New `SyntaxKind`s.** `Requires` (`"requires" lower { "|" lower }`), `DeferStmt`,
  `SelectExpr`, `SelectArm`, `SelectGuard` (`"if" Expr`, so the guard is told apart from the
  body without counting children), `SelectElse` (`"else" "=>" body ","`).
  A `SelectArm`'s binder is a `BindPat` (`lower`) or `WildcardPat` (`_`), the nodes patterns
  already use, so scope code in #174 binds it like a match-arm name.
- **`type_decl`.** After `TypeParams`, `requires` starts a `Requires` node. It is accepted on any
  `TypeDecl`; whether the type is a resource and whether each name is a `take self` method is
  E0504's question (#173). In an `.agli` file the existing "opaque or resource type with no `=`"
  path is checked after `Requires`, so `pub resource type Writer<K: Sink> requires finish`
  (DOC-SPEC 13) parses.
- **`stmt`.** `defer` → `defer_stmt`: bump, `expr`, then the E0505 check, `DeferStmt`.
- **`primary`.** `select` → `select_expr`, built like `match_expr`: `delimited` `{ … }` in a
  Sensitive region, `line_seq(LineEnd::Arm)`. `starts_expr` gains `Select`. An arm is `else`
  `=>` body, or binder `=` `postfix` [`if` `expr`] `=>` body, where body is `Block`, `Jump` or
  `expr`, as in `arm`. The `,` check is shared with match arms (one E0053 per select).
- **Formatter.** `SelectExpr` gets `Layout::Braced { blank: false }` and a `Block` inside a
  `SelectArm` or `SelectElse` gets the match-arm block layout (always broken, F-26 style). So
  `select {` and `}` frame one arm per line, every arm ending in `,`. `Requires` and `defer`
  print with the generic token spacing: `requires commit | rollback`, `defer out.finish()?`.

## Errors and recovery

| Input | Diagnostic | After it |
| --- | --- | --- |
| `let select = 1`, `fn defer()` | E0050 "expected a pattern, found `select`" (existing path) | As for any reserved word (`parse/1068-guard-as-name`) |
| `requires` with no name, a trailing or leading `|`, an `Upper` name | E0050 "expected a method name" | The `Requires` node ends; `=` and the definition parse as usual |
| `defer` followed by no expression | E0050 only (no E0505: one root cause) | Statement ends at the newline |
| `else` arm followed by another arm | E0050 "the `else` arm of a `select` is written last, and only once" | Later arms parse |
| `defer x`, `defer a + b`, `defer if …`, `defer Some(x)`, `defer f()?.g()`, `defer f(x?)`, `defer f()??` | E0505 on the expression, no fix | `DeferStmt` complete; nothing else reported |
| `let d = defer f()` | E0050 "expected an expression, found `defer`" | Statement recovery as today |
| Arm head that is not `lower`, `_` or `else` (`Some(x) = …`, `x.y = …`) | E0050 "expected a name, `_` or `else`" | `skip_arm` to the next `,` or line |
| Arm missing `=`, `=>` | E0050 | `skip_arm` |
| Arm missing `,` | E0053 "every select arm ends with `,`", grouped per select as P-12 | As for match |
| An arm expression that is binary (`x = a.recv(io) + 1 =>`) | E0050 "expected `=>`" (grammar says `Postfix`) | `skip_arm` |

**E0505 without types.** DOC-SPEC 10 says `defer` takes one call, with an optional trailing `?`,
and anything else is E0505. Syntax decides it (RS-3): after removing parentheses, the expression
is a `CallExpr`, or a `TryExpr` whose operand is one; the callee's last segment is not `Upper` (a
constructor); the callee holds no other call, `?` or function literal; the arguments hold no `?`.
The check runs on the finished tree (`stmts::defer_not_call`), and skips a `defer` that already
has a diagnostic in its span or a lexer error token in it. The parser registers E0505
(`defer-not-call`, not provisional: DOC-SPEC 14 assigns it).

**`else` last.** An `else` arm that another arm follows is E0050 (RS-5), reported as a rule on a
complete tree, so later arms still parse. `else =>` on the line after an arm whose body ends in
`if … { … }` is not that `if`'s else branch (RS-8).

**Checker in the interim.** `agl-check` gains no rules, only what keeps it from reporting false
errors or running wrong code:
- a `SelectArm` opens a scope, and its name is bound for the body only (RS-10), so two `line =`
  arms in one loop are not E0160, and the channel expression and guard do not see the name;
- the checker types a `SelectExpr` as unknown until #174, so `select { … }?` is not E0320;
- lowering turns a `DeferStmt` or a `SelectExpr` into a not-built node, so `agl test` fails at
  it ("not built yet … (#173)", "(#174)") rather than dropping it (RS-9).

Linearity still walks a deferred call as an ordinary call, so `defer w.finish()` then
`w.write(…)` is E0501 today. That is #173's, and no case pins it.

`agl api` writes `requires` into `api.agli` and reads it back (`api/0015-requires`, INV-12).

Left to later issues: running deferred calls and their order (#173); guard purity, which
DOC-SPEC 11 rule 4 states with no code (#174); a select with no channel arm (ruling #176).

## Spec gaps

Recorded as RS-1 to RS-10 in `docs/decisions.md`. RS-6 is a conflict between DOC-SPEC 11 rules 1
and 7 and went to ruling #176.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `lex/0017-select-defer` | accepts | both lex as keywords |
| `parse/0047-requires` | accepts | one and several names, type params, record and sum, a leading-`|` continuation line, a non-resource type (RS-1) |
| `parse/0048-defer` | accepts | method call, `?`, plain, generic and parenthesised calls, calls in arguments |
| `parse/0049-select` | accepts | binder and `_`, guard, block, expr and jump bodies, `else`, `select {…}?`, an `if … else` arm body, `select {}`, the DOC-SPEC 11 example |
| `parse/1089-select-defer-as-names` | rejects | E0050 for each name use |
| `parse/1090-requires-malformed` | rejects | no name, trailing and leading `|`, `Upper` name, no `=` in `.agl`, `foreign resource type … requires`; RS-2 parses |
| `parse/1091-defer-not-call` | rejects | E0505 for each RS-3 form; a missing expression, an item-level `defer` and an unclosed call get only E0050/E0051 |
| `parse/1092-select-arms-malformed` | rejects | bad head, missing `=` and `=>`, binary arm expression, E0053, `defer` as a value, `else` first and twice, RS-8, `else if` |
| parser unit `interface_resource_requires` | both | `.agli` accepts `resource type … requires f` with no `=`; `.agl` rejects it |
| `fmt/0028-defer-select-requires` | accepts | canonical layout is a fixed point |
| `fmt/1053-select-layout` | rewrites | flat select broken one arm per line, spacing, comments above, inside and trailing select arms |
| `api/0015-requires` | accepts | `requires` in `api.agli`, opaque and not |
| `test/1016-defer-select-not-built` | rejects | a `defer` or `select` fails its test instead of being dropped |
| `check/0080-select-arm-scope` | accepts | two arms bind one name; `select {…}?` types |
| `check/1195-select-arm-scope` | rejects | the name is unseen by its channel expression, its guard and after the select |
| `spec-examples` (rev 400) | accepts | the §10 `defer` examples |

## Review

- spec-reviewer (design, note draft): fix-then-ship — 5 MAJOR fixed before code review (checker scope and defer lowering, `else` last, RS-3 tightened, cases added, decisions rows); MINOR RS-6 to ruling #176, the rest folded into the note
- spec-reviewer (review, 01eae99): fix-then-ship — 4 MAJOR fixed (select lowered as not built and typed unknown, arm name bound for the body only, check cases, `?` inside a literal argument accepted); MINORs fixed (strict overlap, `if =>` advice) or deferred (#179)
- rust-reviewer (review, 01eae99): fix-then-ship — 2 MAJOR fixed (overlap scan in log time, unexercised arm paths covered); MINORs fixed (`else` check after a valid head, `if_expr` loop)
- spec-reviewer (review round 2, 1c435c1): ship — no BLOCKER or MAJOR in the fix pass
