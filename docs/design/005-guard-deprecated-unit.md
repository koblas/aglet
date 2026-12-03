# 005: `guard let`, `deprecated use` and the unit pattern (spec rev 208)

**Implements:** DOC-SPEC 1 (reserved words `guard` and `deprecated`), 2 (`Stmt` `guard let`, `Clause` `deprecated use FnPath`, `FnPath`, `Pattern` `"(" ")"`), 4 ("The unit type": a declaration never writes `-> ()`), 5 ("Deprecation", syntax only), 7 ("Guard", syntax only), 14 (E0111). D-28, D-29. **Pitfalls:** IMP-22 (`while let` is not generalised). **Status:** built

## Scope

**Parser.**
- `guard let Pattern = Expr else [ lower | "_" ] Block` becomes the `GuardStmt` node. The `else` name is a `GuardElse` child holding a `BindPat` or `WildcardPat`.
- `deprecated use FnPath` becomes a new `Clause`. It shares the clause list with `requires`, `ensures` and `noalloc`. `use` is a contextual word, accepted only after `deprecated`, so it stays an ordinary name everywhere else.
- `()` is a pattern, `UnitPat`. It was E0050 (P-7).
- Lexer: `guard` and `deprecated` become reserved words.

**What the parser can check alone.**

| Code | Where | Rule |
| --- | --- | --- |
| E0111 | Pattern head | The pattern's head must be `Some(…)` or `Ok(…)`, with no module qualifier. The sub-pattern's shape is left to the checker (P-9) |
| E0050 | Else name, with `Ok` | `Ok(p)` needs a name or `_`. There is no fix, so the writer has to decide about the error (INV-11) |
| E0050 | Else name, with `Some` | `Some(p)` takes none. A review fix removes the name; it is review because the block may use it |
| E0050 | Second `deprecated` | At most one per function (P-28) |
| E0050 | `guard` with no `let` | The message names `if`, for Swift's boolean guard |
| — | Idiom detector | E0030's `use x` detector does not fire after `deprecated` |

**Formatter.**
- Lays out `guard let`.
- Prints the `deprecated` clause in the clause list.
- Drops `-> ()` from `FnDecl`, `FnSig` and `ForeignDecl` (F-25). It is kept on a function type and on a lambda, whose result is otherwise inferred (IMP-11).

**Deferred to the checker slice (CHK-2).**
- E0111 when the inner `p` can fail to match. That needs the constructor's declaration.
- E0112, an `else` block that can fall through. That needs `Never` typing.
- E0161 for an unused error name.
- The `guard let` fix on E0109.
- E0170 and E0171, the clause's visibility and signature rules.
- The `deprecated` line in `api.agli`.

## Design

**Syntax kinds.** `GuardStmt`, `GuardElse`, `UnitPat` and `FnPath` are new. The `deprecated` clause is an ordinary `Clause` node that holds an `FnPath` of up to three names separated by `.`, so the formatter's clause layout covers it unchanged.

**Parsing the guard.** `stmts::guard_stmt` runs after `guard`:
1. Expect `let`, then parse the pattern, `=` and the expression.
2. Expect `else`, then an optional `lower` or `_`, then the block.
3. After the pattern is parsed, check its head (E0111): the first token is `Upper` `Some` or `Ok`, followed by `(`, one sub-pattern and `)`. The span is the pattern.
4. Check the name against the head. When E0111 fired there is no head to check against, so the name gets no further diagnostic (one root cause).

**Parsing the clause.** `items::clauses` accepts `deprecated` and expects `use` as a word: a `Lower` token whose text is `use`. `fn_path` then parses `lower` (`.` `Upper`)? (`.` `lower`)? by lookahead, which allows `name`, `module.name`, `Type.method` and `module.Type.method`. The grammar's `[ lower "." ] [ Upper "." ] lower` admits exactly these.

**Parsing `()`.** In `tuple_pat`, a list of zero elements produces `UnitPat` instead of E0050.

**Formatter.**
- **`guard let`** prints as `guard let P = E else name {`. The block always breaks, exactly as a statement `if` does (F-22): it is a statement block, and the user's readability rulings keep statement blocks broken. DOC-SPEC 7's example writes `else { return … }` on one line, so the spec example becomes a fmt defect and gets an open-items row for a user ruling (F-26).
- **`deprecated use x`** is one clause line, laid out like `requires` (F-17).
- **`-> ()` removal (F-25).**
  - The builder skips the `->` and the `()` when a `FnDecl`, `FnSig`, `ForeignDecl` or `Lambda` has a return type that is a bare `()` with no comments.
  - A comment inside it keeps it, so no comment is ever lost.
  - The self-check normaliser drops the same tokens, so the self-check still compares like with like.

## Errors and recovery

- A missing `let` after `guard` is E0050 with the existing recovery, which skips to the end of the line.
- E0111 does not stop the parse. The rest of the statement is parsed as usual.
- Without `use` after `deprecated`, E0050 is reported and the parser recovers at the next clause or at `{`.
- `guard` used as a name is now E0050. No corpus file uses it, which was checked before the slice.

## Spec gaps

| ID | Gap | Choice |
| --- | --- | --- |
| P-25 | The code for a wrong `else` name | E0050, which the parser owns. A missing name with `Ok` gets a review fix that inserts `_`, because the safe reading is unknown and `_` discards the error. A name with `Some` gets a safe fix that removes it |
| P-26 | The E0111 split | The parser checks the head (`Some(…)` / `Ok(…)` with one sub-pattern). The checker checks that the inner pattern is irrefutable (CHK-2) |
| P-27 | `use` outside `deprecated` | It stays an ordinary name (DOC-SPEC 5: "a keyword only in this position"). E0030's `use x` detector still fires at the start of a statement |
| F-25 | Which functions drop `-> ()` | Every one but a function type (DOC-SPEC 4: "a declaration never writes `-> ()`… a function type must write it"). Lambdas are included, under INV-8 |
| F-26 | The `guard` block layout | Always broken, like a statement `if` (F-22). Needs a user ruling, because it differs from §7's one-line example |

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `lex/0002-keywords` | accepts | `guard` and `deprecated` are keywords, and `use` is a name |
| `parse/0039-guard-let` | accepts | `Some` and `Ok`, `else name`, `else _`, nested `p` |
| `parse/0040-deprecated-clause` | accepts | All four `FnPath` shapes, mixed with `requires`; `use` as a name elsewhere |
| `parse/0041-unit-pattern` | accepts | `Ok(()) =>`, `() =>` |
| `parse/1065-guard-pattern-not-some-or-ok` | rejects E0111 | `None`, `Err(e)`, `x`, `option.Some(z)` |
| `parse/1070`–`175` | rejects E0050 | `deprecated` as a name and on `FnSig`/`foreign`; malformed `FnPath`; `fn(Io)`; `(,)`; `guard x > 0`; two clauses |
| `parse/1066-guard-else-name` | rejects E0050 | `Ok` with no name (review fix), `Some` with a name (safe fix) |
| `parse/1067-deprecated-without-use` | rejects E0050 | `deprecated price_of` |
| `parse/1068-guard-as-name` | rejects E0050 | `let guard = 1` |
| `parse/1050-bad-match-arms` | rejects E0050 | `()` arm removed, Float and `2kg` kept |
| `fmt/0023-guard-and-deprecated` | accepts | The broken `guard` block, the clause line |
| `fmt/1043-unit-result-dropped` | rejects E0010 | `fn f() -> () {}`, `FnSig`, `foreign`, lambda; `fn(Io) -> ()` kept |
| `spec-examples/004`, `010` | accepts | Removed from `known-defects.json`. `010` goes to `fmt-defects.json` (F-26) |

## Review

- spec-reviewer (design): fix-then-ship. 4 MAJORs and 2 MINORs, all folded in before code:
  - no fix for an `Ok` guard missing its name;
  - F-25 limited to declarations;
  - P-28 for duplicate clauses and clause order;
  - the rejecting and accepting cases it listed (`parse/0039`, `170`–`175`);
  - the `Some` name fix made review;
  - CHK-2, P-7 and F-26 recorded.
- The E0111 head check no longer looks at the sub-pattern's shape, so `Ok(value: v)` is the checker's call.
- spec-reviewer (review, 3597bdc): fix-then-ship. 1 BLOCKER fixed: `-> (())` crashed the formatter's self-check. `unit_results` now looks through redundant parentheses, pinned in `fmt/1043`. 3 MINORs handled: `_` after `Some` is pinned in `parse/1066` and recorded in P-25; clause order has an open-items row (P-28); the span of a missing `else` still lands on the next line and is left as cosmetic.
- rust-reviewer (review, 3597bdc): fix-then-ship. No panic or cascade across about 40 malformed inputs. 2 MAJORs fixed: a line break between `->` and `()` crashed `fmt`, so `unit_results` now skips to the next node; the comment-keeping path is pinned by `fmt/1044`. MINORs: the guard head with a comment and a line break is pinned in `parse/0039`; a kept comment's column is recorded as FMT-1.
