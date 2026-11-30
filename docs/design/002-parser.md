# 002: Parser

**Implements:** DOC-SPEC 1 (the newline rule), 2 (grammar), and the syntax-level rows of 7 and 14 (foreign idioms). **Pitfalls:** IMP-2 to IMP-6. **Status:** draft.

## Scope

This slice delivers:
- A parser from the lexer's tokens to a lossless concrete syntax tree for a whole `.agl` file.
- Syntax diagnostics, and the parser-level foreign-idiom codes.
- `agl parse`, and `agl check` running the parser.
- `conformance/parse/`.
- A machine check that parses every example in DOC-SPEC. This is handoff item 3: "Machine-check DOC-SPEC", and it settles W-2 for the grammar.

These are left to later slices:

| Slice | Holds |
| --- | --- |
| 003 formatter | `agl fmt`, E0010, idempotence. It reads this tree |
| 004 names | Resolution: E0150–E0162, foreign idioms that need name lookup (below), `result`/`old` outside `ensures` |
| Later | Typed AST views, `api.agli` parsing (§3, §14) |

## Design

**Tree.** The tree is a hand-rolled, homogeneous CST in `agl-syntax`, with no new dependency (`rust-compiler`: deps stay minimal; rowan would do the same job at the cost of a crate).

- `syntax_kind.rs`: one `SyntaxKind` enum (`u16`) covering every token kind and every node kind. Node kinds follow grammar productions: `File`, `ModuleDecl`, `ImportDecl`, `TypeDecl`, `RecordDef`, `SumDef`, `Variant`, `FnDecl`, `ParamList`, `Param`, `Clause`, `Block`, `LetStmt`, `BinExpr`, `CallExpr`, `ArgList`, `MatchExpr`, `MatchArm`, `Pattern*`, `Type*`, `TextLit`, `Error`, and so on. Each kind has a doc line naming its production.
- The parser does not build the tree directly. It emits events (`Start(kind)`, `Token`, `Finish`) through a `Marker` API: `start()` returns a marker, then `complete(kind)` or `abandon()`, and `precede()` lets a postfix or binary node wrap an expression already built. `tree.rs` turns the events into `Node { kind, span, children: Vec<Child> }`, where `Child` is `Token(TokenIdx)` or `Node`.
- **Every token goes into the tree.** That includes comments, doc comments and newlines that carry no meaning. The tree plus the source's spaces, tabs and CRs reproduces the file byte for byte (L-20). The parser attaches trivia to the innermost node open at that point, and the formatter slice will re-check that choice.
- Each node's span covers its children.

**Token cursor and newlines (§1 rule, IMP-3).** The cursor sits between the token vector and the parser. Its `current()` skips trivia, and it decides whether a `Newline` is significant.
- **The parser owns a newline-mode stack.** It pushes `Insensitive` on entering `( )`, `[ ]`, type arguments or type parameters `< >`, and the region from `fn` to the body's `{` (parameters, result type and clauses). It pushes `Sensitive` on entering a `{ }` block or body. The cursor reads the top of the stack, so the lexer stays free of context (L-1).
- **In a sensitive region, a newline ends the statement or item, with two exceptions:**
  - when the previous significant token is a binary operator, `,`, `=`, `:`, `->`, `=>`, or an opening bracket;
  - when the next significant token is `.`, `|` or `else`.
- Runs of newlines collapse into one statement end.
- `|` continuation makes `type Quote =\n  | Priced(…)\n  | OutOfStock` work (IMP-3). A comment line between a continued line and its continuation is trivia and does not break it.

**Ambiguities the grammar leaves.**

| Point | Rule |
| --- | --- |
| `<` after a path in an expression (IMP-2) | Checkpoint the event list and the cursor, then try to parse `TypeArgs`. Keep the result only if it succeeds and the next token is `(`; otherwise rewind and parse `<` as a comparison. The lookahead is bounded by the matching `>` or the first token that cannot appear in a type |
| `type X = …` | `{` makes a `RecordDef`, `new` a newtype, and a leading `|` a `SumDef`. Otherwise parse a `Type`: if `in`, `len` or `matching` follows, it is a refinement. If a `|` follows, re-read it as a `SumDef` from a checkpoint. A single `Upper` with neither is a type alias: E0056 with a review fix that adds a leading `|` (§4: "there are no type aliases") |
| `impl … {` | Parse a `Type`. If `for` follows, it was the interface; parse the target `Type` next |
| Assignment and expression statements | Parse an expression. If `=` follows and the expression is a `Place` (`lower {. lower}`), wrap both as `AssignStmt`. Any other target is E0057 (§7, E0400 belongs to the checker; this is only the shape) |
| Constructor sub-patterns (§2 note 2) | One field or several cannot be told apart without the declaration. Parse a generic `SubPatList` of `FieldPat` or `Pattern`, and leave the positional/labeled choice to the checker (slice 004) |
| Labeled arguments | `lower :` at the start of an argument makes a label. This one-token lookahead is safe because no expression begins `lower :` |
| `assert e, "text"` (IMP-5) | The statement parser consumes `,` and a `TextLit`, so the comma is never seen as a separator |
| Match arms (IMP-4) | Every arm ends with `,`. A missing comma before a newline and the next arm is E0053, with a safe fix that inserts it. An arm body is `Expr`, `Block` or `Jump` (`return` / `break` / `continue`) |
| Ranges (IMP-6) | In refinements, bounds are optional (`Int in 0..`). In `for` headers and patterns, both are required (E0058) |
| `expect` and `forall` | Parsed as statements anywhere, and reported outside `test` and `law` blocks as E0055. The parser tracks the enclosing test or law context, so this costs nothing |
| `a < b < c` (§7) | E0052: comparison does not chain. Review fixes: `a < b && b < c`, or parentheses |

**Error recovery.**
- Each production has a recovery set: the tokens that start the next item (`fn`, `type`, `pub`, `impl`, `interface`, `test`, …), a significant newline, a closing bracket of an enclosing level, and `}`.
- On an unexpected token, the parser reports once, wraps what it skips in an `Error` node, and resumes at the first token in the recovery set.
- After an error, further syntax diagnostics are held back until the parser has consumed a token successfully in a fresh statement or item. This is what keeps it to one diagnostic per root cause (§14).
- An unclosed `(`, `[` or `{` is a single E0051, at the opener. It does not also produce an E0050 at the end of the file.
- Lexer `Error` tokens are skipped silently; they already have a diagnostic.

**Foreign idioms (§14 catalog).** Codes that syntax alone decides are reported here. The rest need name lookup and go to slice 004.

| Code | Here (parser) | Slice 004 (names/types) |
| --- | --- | --- |
| E0020 | `try {`, `catch`, `throw x` in statement position | — |
| E0021 | — | `null`, `nil`, `undefined` as unresolved names |
| E0023 | `for (` | `range(n)` unresolved |
| E0024 | `let mut` | — |
| E0025 | `class` and `extends` in item position | `this` unresolved |
| E0026 | `c ? a : b`: a `?` postfix followed by `:` in an expression | — |
| E0027 | `async fn`, `await expr` | `.await` as a field |
| E0028 | — | `.unwrap()` / `.expect()` method not found |
| E0029 | `println!(…)`: a name, then `!`, then `(` | `print(…)` and `console.log` unresolved |
| E0030 | `import x as y`, `from x import y`, `use x::*` | — |
| E0031 | `;` where a statement ends | — |
| E0032 | `xs[i]`: postfix `[` | — |
| E0033 | `switch e {`, `case` | — |
| E0034 | `new Foo(…)` in an expression (`new` is reserved) | — |
| E0035 | `x => …`, `|x| …`, `lambda x:` | — |
| E0036 | `func`, `def` or `function` in item position | — |
| E0037 | unary `*p` | (`&` is already in the lexer) |
| E0038 | — | `"a" + b` on `Text` |
| E0039 | `if let` | — |
| E0040 | — | `.iter()`, `.collect()`, `.take(n)` |
| E0041 | `yield expr` in statement position | — |

An idiom code replaces the E0050 that the same tokens would otherwise produce, so each site gets one diagnostic.

**API.** `parse(src: &str) -> Parsed { tokens, tree, diagnostics }`. It calls `lex`, then parses, and merges the lexer's and the parser's diagnostics. No function in this crate reads files.

## Errors and recovery: new codes (all provisional, E0050–E0099)

| Code | Rule | Fix |
| --- | --- | --- |
| E0050 | Unexpected token. The message lists what was expected at most once per site | none |
| E0051 | Unclosed delimiter, reported at the opener | review: insert the closer at the end of the line |
| E0052 | Chained comparison | review |
| E0053 | Match arm missing its `,` | safe |
| E0054 | Missing `module` line, or one that is not first | none (E0150 checks the path itself) |
| E0055 | `expect` or `forall` outside `test` and `law` | none |
| E0056 | Type alias (`type X = Y`) | review: `type X = | Y` |
| E0057 | Assignment to something that is not a place | none |
| E0058 | A range bound is missing where both are required | none |

## Spec gaps

Each becomes a `P-` row in `docs/decisions.md`.

1. **Which `<` count as newline-insensitive.** The §1 rule says "inside `< >`". Read literally, that would make every comparison's `<` open a region. Only type-argument and type-parameter brackets count, and that holds because the parser opens the region only after it has decided which `<` it is seeing.
2. **Trivia between items.** A comment between items attaches to the following item if a `///` doc line does. A plain `//` comment stays in `File`. The formatter will re-check this.
3. **`{ ... }` in spec examples.** The spec uses `...` as a placeholder. The example check substitutes `todo` for a body that is exactly `...`, and treats any other `...` as a spec defect to report.
4. **Fragments.** Some spec examples are statements or expressions with no item around them, such as `// call site` lines and section 7 snippets. The check tries file, then items, then statements; it reports a fragment that parses as none of them. Section 13 library listings and `api.agli` blocks are signature listings, not source, and stay out of the check until the interface-file slice.
5. **Double prefix.** `- -x` and `!!x` are syntax errors: §2 allows one prefix operator. `a - -b` stays valid because the second `-` is the Mul operand's prefix (L-6).
6. **The final expression of a block.** The parser records statements only. Whether the last one is the block's value is decided by the checker (§7).

## Conformance plan

The layout is `conformance/parse/NNN-name/input.agl`, then `tree.json` (accepting) or `diagnostics.json` plus `tree.json` (rejecting). The `0`/`1` prefix rule (C-2) and the lossless check (L-20) apply. In `tree.json`, a node is `["Kind", children…]` and a token is `"kind text"`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| 001-module-imports | accept | §2 File, ModuleDecl, ImportDecl |
| 002–012 one per item kind | accept | TypeDecl (record, sum with leading `|` on lines, newtype, refinement), Interface + law, Impl (inherent, `for`, generic), FnDecl with `;` labels and clauses, ConstDecl, Foreign, Test (named, text), Bench budget |
| 013–020 statements | accept | let/var/assign/for (both forms)/while/while-let/return/assert/expect/forall |
| 021–030 expressions | accept | precedence table, postfix chains, `?`, labeled and `mut`/`take` args, lambda with tuple param, if/else-if, match arm kinds, text interpolation, list/tuple/unit |
| 031 generic-call-vs-compare | accept | IMP-2: `decode<Order>(t)` versus `a < b` and `a<b>(c)` |
| 032 newline-continuation | accept | §1: trailing operator, leading `.` `|` `else`, inside parentheses, `fn` header across lines |
| 033 comments-everywhere | accept | lossless trivia |
| 101–109 | reject | E0050–E0058, one case each, and a cascade check: each input breaks exactly one construct and expects exactly one diagnostic |
| 110–129 | reject | one per parser-level foreign idiom in the table |
| 130 unclosed-at-eof | reject | E0051 alone, with no E0050 at the end of the file |

The **spec-example check** is a test in `agl-syntax`. It reads `~/.cache/agl-spec/*.md` when that file exists, and skips with a printed note when it does not. Every AGL code block must parse under gap 4's rules. Its failures are listed in `docs/decisions.md` as spec defects (W-2), not fixed in the spec.
