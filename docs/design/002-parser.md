# 002: Parser

**Implements:** DOC-SPEC 1 (newline rule), 2 (grammar), and the syntax-level rows of 7 and 14 (foreign idioms). **Pitfalls:** IMP-2 to IMP-6. **Status:** built (111fbe9). Code review and fix pass done; one deferred item, D1 below.

## Scope

This slice delivers:
- A parser from the lexer's tokens to a lossless concrete syntax tree.
- Syntax diagnostics, and the parser-level foreign-idiom codes.
- Entry points for a file, a list of items and a list of statements.
- `agl parse`, and `agl check` running the parser.
- `conformance/parse/`.
- A checked-in corpus of every AGL example in DOC-SPEC, parsed in CI. This settles handoff item 3 and W-2 for the grammar.

These are left to later slices:

| Slice | Holds |
| --- | --- |
| 003 formatter | `agl fmt`, E0010, idempotence. It reads this tree and owns the trivia-attachment rule |
| 004 names | E0150–E0162; the name-based foreign idioms (table below); `result`/`old` outside `ensures`; constructor sub-pattern arity |
| Later | Typed AST views, and `api.agli` signature listings (§3, §14) |

## Design

### Tree: flat, built afterwards, and every consumer iterative

- **`syntax_kind.rs`:** `SyntaxKind` (`u16`) holds **node kinds only**: `File`, `ModuleDecl`, `TypeDecl`, `SumDef`, `FnDecl`, `Block`, `BinExpr`, `MatchArm`, `Error`, and so on. Each has a doc line naming its production. Tokens stay `TokenKind`, so there is one table per thing.
- **`tree.rs`:** an arena. `Tree { nodes: Vec<NodeData>, children: Vec<Child> }`, where `NodeData { kind, span, first_child, len }` and `Child` is `Token(TokenIdx)` or `Node(NodeIdx)`.
  - No `Box`, no recursive `Drop`.
  - Walkers (`preorder`, the JSON dumper, later the formatter and checker) use an explicit stack. **No consumer of the tree may recurse on it.** This becomes a rule in the `rust-compiler` skill.
- **The parser emits events** (`Start(kind)`, `Token(idx)`, `Finish`) through a `Marker` API: `start`, then `complete` or `abandon`, plus `precede`, which builds a left-nested binary or postfix chain iteratively.
  - Events hold **significant tokens only**, including the newlines the parser consumed as statement ends.
- **The builder is total.** It never panics and closes any node left open at the end. It interleaves the trivia afterwards: comments, doc comments the parser did not consume, newlines not consumed, and lexer `Error` tokens already placed (see Recovery).
  - Rule: a trivia token goes into the deepest node that contains both its nearest significant neighbours. It goes into `File` when it lies before the first or after the last significant token.
  - A node's span runs from its first significant token to its last, so leading comments never widen a diagnostic span.
  - The formatter slice may change this rule without touching the parser.
- **Depth limit.** One shared depth counter goes up in `with_region` and in every expression, type and pattern entry. Past 256 it reports **E0059** once, wraps the rest of the input in `Error`, and stops; the stop also suppresses the end-of-input E0051 pass, so `((((…` gives exactly one diagnostic.
  - Left-nested chains (`a+a+a…`, `f()()()…`) are built by `precede` without recursion and do not count.
  - A test nests 255 levels of each production inside a thread with a 2 MB stack, in a debug build.

### Token cursor and newline significance (§1, IMP-3)

**One region stack.** Its entries are `{ mode: Sensitive | Insensitive, closer, opener }`. The parser enters a region only through `with_region(mode, closer, |p| …)`, which pops it on every path, early return included.

| Region | Mode |
| --- | --- |
| `( )`, `[ ]`, type arguments and type parameters `< >`, text interpolation `{ }` | Insensitive |
| FnDecl or Lambda header, from `fn` to the body's `{` | Insensitive |
| Block, `RecordDef { }`, match body `{ }`, item bodies of `impl` and `interface`, `File` | Sensitive (as §1 says: only brackets, `< >` and the `fn` header are insensitive) |

**The header region closes in two ways:**
- at the body's `{`;
- at a line that starts with an item or statement keyword (`fn type pub impl interface test integration bench foreign law module import let var for while return`), which also gives E0050 "expected a body".

It applies only where a body follows: FnDecl and Lambda. FnSig, ForeignDecl and FnType have no body, so they follow the ordinary rules (gap 1).

**In a Sensitive region, a newline ends the statement or item, with two exceptions:**
- **The last significant token continues the line** when it is one of these: a binary operator *acting as one* (`+ - * / % == != < <= > >= && ||`), `|`, `=`, `,`, `:`, `->`, `=>`, `..`, `..=`, or an opening bracket. The parser tags each token it bumps with its role, so the cursor knows which kind of `<`, `>` or `|` it saw. A `>` that closes type arguments does not continue the line. Neither does `?`, `!` or `.` (gap 7).
- **The next significant token continues the line** when it is `.`, `|` or `else`.

**Runs of newlines collapse into one end.** Comments between the lines are trivia. A `///` between a line and its continuation is skipped when the cursor looks for the next significant token. **A newline directly before the current region's closer is not significant** (gap 11), so `{` NL `a: Int,` NL `}` and a newline before a match's `}` both work.

**The cursor resolves its position once per `bump` or region change, and caches it**, so blank and comment lines are skipped once rather than on every look.

**Fuel.** The cursor counts *stuck* steps: looks (`current`, `nth`) since the last `bump`. Every `bump` resets the count. At 1,000 stuck steps, `current()` returns `Eof` with one internal diagnostic, so no bug can hang the parser. A test parses a long valid file and asserts that the budget never trips.

### Ambiguities, settled without backtracking

The parser never rewinds events. Where a lookahead is needed, a **pure recogniser** answers it: a function over the token slice that returns where a type ends, or nothing. It is memoised by start index and depth-limited, so the total work stays linear in the number of tokens.

- Only results that do not depend on depth are memoised; a failure caused by the depth limit is not stored.
- The recogniser and the type parser implement one grammar twice, so a test asserts that they agree on every type in the spec corpus and the conformance suite.
- "The next token" always means the cursor's next significant token under the outer region's mode. So in a Sensitive region, `a<B>` NL `(c)` is not a call.

| Point | Rule |
| --- | --- |
| `<` after a path in an expression (IMP-2) | Run the recogniser for `TypeArgs` at the `<`. Type arguments only when it succeeds and the next token is `(`; otherwise a comparison. `a<B>(c)` is a call. `a<b>(c)` is `(a < b) > (c)`, so E0052. In `a<b<c<…`, memoisation keeps a long run without `>` linear |
| `type X = …` | `{` gives a record; `new` a newtype; a leading `|` a sum. Then `Upper` followed by `|`, or by `( … )` and then `|`, gives a sum: `type Q = Priced(total: Money) \| OutOfStock` is valid, and a union is never a type declaration. A single variant without its leading `|` (`type Q = Priced(total: Money)`) is E0056, with the fix that adds `|` (§2: a one-variant sum is written `| Variant`). If the recogniser finds a `Type` followed by `in`, `len` or `matching`, it is a refinement. A lone `Upper` or other `Type` gives E0056, with a review fix adding a leading `|` |
| `impl … {` | Parse a `Type`; if `for` follows, that was the interface |
| Assignment | An expression followed by `=` is an `AssignStmt`. The target must be a Place, which is `(lower \| self) {. lower}` (gap 5). Any other target is E0057 |
| Constructor sub-patterns | A generic `SubPatList` of `FieldPat` or `Pattern`. Slice 004 decides the arity |
| Labeled arguments | An argument starting `lower :` is labeled |
| `assert e, "text"` (IMP-5) | The statement parser consumes the `,` and a TextLit |
| Match arms (IMP-4) | Every arm ends with `,`, the last before `}` included. The match body is Sensitive, so a significant newline after an arm with no `,` is E0053 with a safe fix. `0 => a` NL `-1 => b,` is E0053, not `a - 1`. An arm body is an `Expr`, a `Block` or a `Jump` |
| Ranges (IMP-6) | In refinements, bounds are optional. In `for` headers and patterns, both are required (E0058). A range anywhere else, such as `let r = 0..10`, is E0050 ("ranges are not values", §7) |
| `expect` and `forall` | Parsed anywhere. Outside `test` and `law` blocks they are E0055 |
| `a < b < c` | E0052, with review fixes. `(a < b) == c` is valid |
| Prefixes | One prefix operator at most (§2 `Unary`). `- -x` and `!!x` are E0050. `a - -b` is valid (L-6) |
| Trailing commas | Accepted in **every** comma-separated list (gap 6), except a parenthesised form with one element: `(x,)`, `(a,) =>`, `fn((a,))` and `(Int,)` are E0050, because tuples have two or more elements and `(x)` is already one spelling |

### Recovery

- **Recovery sets.** At item level: the item keywords. At statement level: those plus `let var for while return break continue assert expect forall`. At every level: the closer of any open region, and a significant newline.
- **Unwinding.** When recovery meets a closer that belongs to an enclosing region, it unwinds to that region instead of consuming the closer.
- **Progress.** Every list loop records the cursor position. If an iteration consumed nothing, it moves one token into an `Error` node. So `fn f() { let x = fn }` cannot spin.
- **One diagnostic per root cause.** After a syntax diagnostic, further ones are held back until the parser consumes a token successfully in a new statement or item.
- **Unclosed brackets.** At end of input, every region still open reports one E0051 at its opener, and E0050 is not also reported there. Mid-block, as in `g(a` then `let b = 1`, the statement keyword ends the inner region with one E0051.
- **Lexer error tokens fill a slot.** They are never dropped, and none of these adds a parser diagnostic:
  - **Operand position.** If an operand starts after the token on the same line, the token acts as a **prefix**, and the operand is parsed after an optional `mut` or `take`: `let p = &x` and `f(&mut x)` give only E0037. Otherwise it completes the operand as an `ErrorExpr`: `let c = 'a'` gives only E0007.
  - **Operator position.** If an operand starts after it on the same line, it acts as a **binary** operator: `x += 1` gives only E0022. Otherwise it acts as a **postfix**: `x++` NL `y = 1` gives only E0022.
  - **Newlines.** An error token is never in the continuation set, so it never joins two lines.
  - **Elsewhere**, it goes into the nearest `Error` node.

### Foreign idioms (§14)

An idiom code is chosen **only on the error path**. When the parser is about to report E0050, `idiom_at(cursor) -> Option<Code>` looks at the offending tokens. If they match, it reports that code instead.

`idiom_at` runs only when the diagnostic will actually be emitted (not while diagnostics are held back), and it scans at most 64 tokens ahead, so a long line full of errors stays linear.

This keeps the success path free of special cases, and words like `case`, `catch`, `from`, `try` and `switch` remain valid names. For example, `for (k, v) in m`, `catch(x)` and `fn f(case: Int)` all parse, and each gets an accepting case.

| Code | Parser (on the error path) | Slice 004 |
| --- | --- | --- |
| E0020 | `try {`, `throw x`, `catch` before `{` | — |
| E0021 | — | `null`, `nil`, `undefined` unresolved |
| E0023 | `for (` whose tuple pattern fails (`for (i = 0; …)`) | `range(n)` |
| E0024 | `let mut` | — |
| E0025 | `class`, `extends` in item position | `this` |
| E0026 | `?` then an expression then `:` on the same line | — |
| E0027 | `async fn`, `await expr` | `.await` |
| E0028 | — | `.unwrap()`, `.expect()` |
| E0029 | `name!(` | `print(…)`, `console.log` |
| E0030 | `import x as y`, `from x import y`, `use x::*` | — |
| E0031 | `;` where a statement ends | — |
| E0032 | `[` used as a postfix: `xs[i]`, and `xs[i] = 5` (one diagnostic) | — |
| E0033 | `switch e {`, `case p:` | — |
| E0034 | `new Foo(` in an expression | — |
| E0035 | `x => …` outside a match, `\|x\| …`, `lambda x:` | — |
| E0036 | `func`, `def`, `function` in item position | — |
| E0037 | `*p` as a prefix | — |
| E0038 | — | `"a" + b` |
| E0039 | `if let` | — |
| E0040 | — | `.iter()` and the others |
| E0041 | `yield expr` | — |

### Doc comments

A `///` line is significant where an Item may follow (§2 `Item`), and also before impl and interface members (gap 8). There the parser consumes it into the item node. Anywhere else (before `test` or `bench`, inside a block, at end of file) it is **E0060**, with a safe fix that turns it into `//`.

### API and layout

- **Entry points:** `parse_file(src)`, `parse_items(src)` and `parse_stmts(src)`. Each returns `Parsed { tokens, tree, diagnostics }`, with the lexer's diagnostics merged into the parser's.
- **Layout:** `parser/{mod, cursor, region, items, types, exprs, patterns, stmts, recover, idioms}.rs`. No code in this crate reads files.

## New codes (provisional, E0050–E0099)

| Code | Rule | Fix |
| --- | --- | --- |
| E0050 | Unexpected token. The message says what was expected | none |
| E0051 | Unclosed delimiter, reported at the opener | review: add the closer at the end of the line |
| E0052 | Chained comparison | review |
| E0053 | Match arm missing its `,` | safe |
| E0054 | `module` line missing or not first | none |
| E0055 | `expect` or `forall` outside `test` and `law` | none |
| E0056 | Type alias | review: add a leading `\|` |
| E0057 | Assignment to something that is not a Place | none |
| E0058 | Missing range bound where both are required | none |
| E0059 | Nesting deeper than 256 | none |
| E0060 | Doc comment with nothing to document | safe: change to `//` |

## Spec gaps and defects

Each item becomes a `P-` row in `docs/decisions.md` when it is built. Items marked **defect** also go to the user as candidates for DOC-SPEC 16; the spec doc is not edited.

1. **defect: the `fn` header region.** §1 makes newlines whitespace "between `fn` and the opening brace of its body". FnSig, ForeignDecl and FnType have no body, so read literally the region never closes and the §6 `Ord` example fails. The region applies only to FnDecl and Lambda.
2. **The `<` that opens an insensitive region.** "Inside `< >`" counts only type-argument and type-parameter brackets, never a comparison.
3. **`...` in examples** is a placeholder. The corpus script replaces a body that is exactly `...` with `todo`. Any other `...` is reported as a defect.
4. **Fragments.**
   - Examples that are statements or expressions are parsed with `parse_stmts`.
   - Section 13 listings and `api.agli` blocks are signature listings, not source. They stay outside the corpus until the interface-file slice.
5. **defect: `self` and `Self`.**
   - §2 `Place` is `lower {. lower}`, which leaves out `self`. That contradicts §7, where a `mut self` receiver can be assigned to, as in `self.n = …`.
   - §2 `TypePath` admits only `Upper`, but `Self` is a keyword, and the §6 `Ord` example uses `other: Self`.
   - Both productions are widened to admit them.
6. **defect: trailing commas.** §14 says a list broken over lines ends with a trailing comma. But §2's Positional, TypeParams, TypeArgs, FnType, LamParam, Budget and Binder lists forbid one. The parser accepts a trailing comma in every list, and the formatter (003) will decide where one is required.
7. **"Operator" in the continuation rule.** This means a binary operator in its binary role, plus `|`, `..` and `..=`.
   - Neither `?` (postfix) nor `!` (prefix) continues a line. If `?` did, `files.open(from)?` at the end of a line would join the next statement, and §10's example would break.
   - A trailing `.` does not continue a line either. §1 lists only a leading `.`.
8. **Doc comments on members.** §2 attaches `DocLine` only to Items, but impl and interface members are FnDecl, ConstDecl and FnSig, which deserve documentation. They accept `///` too. Before `test` or `bench`, a `///` is E0060.
9. **defect: `Literal` is undefined.** The `Pattern` production uses it without defining it. Following the §7 table, it is defined as `["-"] IntLit | TextLit (no interpolation) | true | false`. Float, Duration and `()` patterns are E0050.
10. **The final expression of a block** is recorded as a statement. The checker decides whether it is the block's value (§7).
11. **A newline before a closing `}`.** §1 says a newline ends a statement, but before a region's closer there is nothing left to end. Treating it as insignificant lets record types and match bodies stay Sensitive, as §1 requires, while ending their last line naturally.
12. **E0059's limit of 256** is this implementation's choice. §9's StackOverflow trap is for user programs, not the compiler. The limit is far above hand-written code, and low enough that a 2 MB stack in a debug build cannot overflow.
13. **E0060 (doc comment with nothing to document)** follows from gap 8. A `///` must attach to something, and a `//` is the one spelling for a comment that does not.

## Conformance plan

`conformance/parse/XNNN-name/` holds `input.agl`, `tree.json`, and `diagnostics.json` when the case rejects. The 0/1 prefix rule (C-2) applies, and so does the lossless check (L-20). In `tree.json` a node is `["Kind", …children]` and a token is `"kind text"`.

| Range | Kind | Pins |
| --- | --- | --- |
| 001–012 | accept | Module and imports; each item kind: record, sum with and without the leading `\|`, newtype, refinement (`List<T> len 1..`), interface with a law and `Self`, impl (inherent, `for`, generic), FnDecl with `;` labels and multi-line clauses, Const, Foreign, Test (named and text), Bench |
| 013–020 | accept | Statements: let, var, assignment (including to `self.n`), both `for` forms, while, while-let, return, assert, expect and forall inside a test and inside a law |
| 021–031 | accept | Precedence; postfix chains; `?` at the end of a line; labeled, `mut` and `take` arguments; a lambda with a tuple parameter; else-if; every match-arm kind; text interpolation; list, tuple and unit; `a<B>(c)`; `(a < b) == c` |
| 032 | accept | Continuation: a trailing binary operator, a leading `.`, `\|` or `else`, parentheses, a `fn` header over several lines, a FnSig followed by a law, a ForeignDecl followed by `fn` |
| 033 | accept | Comments everywhere; docs on impl members; a `///` before a variant's continuation `\|` |
| 034 | accept | Idiom words as ordinary names: `for (k, v) in m`, `catch(x)`, `fn f(case: Int)`, `from`, `try`, `switch` as names |
| 035 | accept | Trailing commas in every list kind; `Int in 0..` |
| 101–111 | reject | E0050–E0060, one case each, each expecting exactly one diagnostic: `a<b>(c)`, `- -x`, `-` then `+ 2` on the next line, top-level `let`, `let r = 0..10`, `Foo(.., a)`, a Float pattern, deep nesting (E0059), and `///` before `test` |
| 112–131 | reject | One case per parser-level foreign idiom in the table |
| 132–138 | reject | Lexer error tokens fill their slot, so only the lexer's diagnostic appears: `let c = 'a'`, `x += 1`, `let p = &x`, `f(&mut x)`, `x++` NL `y = 1`. An unclosed `(` mid-block: one E0051. An unclosed `(` at end of input: one E0051 |
| 139–143 | reject | `0 => a` NL `-1 => b,` (E0053); `type Q = Priced(total: Money)` (E0056); `(x,)` (E0050); `fn f()` NL `foreign fn g() -> Int = "x"` (one E0050); `((((…` 300 deep (exactly one E0059) |

**Spec corpus.** `.claude/scripts/spec-examples.py` reads the cached export (`agl-spec`) and writes each AGL code block to `conformance/spec-examples/NNN.agl`. It records the block's section and entry point (`file`, `items` or `stmts`) in `manifest.json`. Known defects go in `known-defects.json` with the gap number that explains each.

The cargo test reads only the checked-in directory, so CI never depends on `~/.cache`. It fails when an entry in `known-defects.json` starts parsing, so the list cannot go stale. A spec revision is picked up by re-running the script and reviewing the diff.

## Review

- spec-reviewer (design, cee3903): fix-then-ship. 13 MAJOR, 1 MINOR. All resolved in 2b55dc8: five spec defects recorded as gaps 1, 5, 6 and 9.
- rust-reviewer (design, cee3903): fix-then-ship. 1 BLOCKER (recursive tree, no depth limit) and 6 more. All resolved in 2b55dc8.
- rust-reviewer (design, 2b55dc8): fix-then-ship. All round-1 findings resolved. New: fuel definition, the E0059 cascade, stack size, recogniser drift, idiom scan cost, `///` in continuations, and stale known defects. All resolved in this revision.
- spec-reviewer (design, 2b55dc8): fix-then-ship. Round 1 resolved apart from three partials. New: prefix and postfix roles for error tokens, match and record braces kept Sensitive per §1, no one-element tuples, the region-close keyword list, single-variant E0056, and gaps for E0059/E0060. All resolved in this revision.

No third design round: the round-2 changes are local rules and test additions, and the structure is unchanged (agl-slice step 3). The code review at the end of the build will check them.
- spec-reviewer (review, 432d343): fix-then-ship. 2 BLOCKER, 3 MAJOR, 7 MINOR (numbered S1–S12 below).
- rust-reviewer (review, 432d343): fix-then-ship. 1 BLOCKER, 2 MAJOR, 6 MINOR plus untested messages (R1–R10 below). About 800k fuzzed inputs found no other panic, hang or losslessness break.
- fix pass (43592d9): S1 fixed, S2 fixed, S3 fixed, S4 fixed, S5 fixed, S6 fixed, S7 changed: a documented variant's node starts at its `///` and so also holds its leading `|`, because events stay in token order; S8 fixed, S9 changed: a missing `,` before a non-pattern line removes the fix from the match's one E0053, so the grouped safe fix always clears it; S10 fixed, S11 fixed, S12 fixed, R1 fixed, R2 fixed, R3 fixed, R4 fixed, R5 fixed, R6 changed: the tokens are borrowed unless a block comment or BOM is present, and then all are cloned; R7 fixed, R8 fixed, R9 fixed, R10 changed: two messages are unreachable and untested ("expected `in`, `len` or `matching`" after the recogniser, and the internal fuel message, P-19), and `type X = 5` now reports the record/sum message.

### Code-review findings (fix pass)

| ID | Finding | Resolution to implement |
| --- | --- | --- |
| S1 BLOCKER | Interpolation `"{a b}"`: `expect_closer` holds diagnostics unconditionally on a missing `InterpClose`, which silences everything after it, so `check` exits 0 | Hold only when the lexer reported an error (E0003 and the like) on that line; otherwise report E0050 there |
| S2 BLOCKER | Empty `<>`, `()` and `(;)` lists are accepted: `fn f<>`, `List<>`, `impl<>`, `type T = \| A()`, `Foo() =>`, `fn f(;)`, `fn f(a: Int;)` | E0050. §2 requires at least one element. The type parser and the recogniser must agree |
| S3 MAJOR | `type P = {}`, `budget()`, `law l()`, `forall ()`, `Foo(..)` are accepted | E0050, following §2 (Fields, Budget, Params, Binder, and SubPats needing a FieldPat before `..`) |
| S4 MAJOR | One diagnostic for several bad match arms (`1.5 =>`, `2ms =>`, `() =>`) | Release holding at the start of each arm |
| S5 MAJOR | `List<List<Int>>= y` | E0050 with a safe fix that inserts a space (`> =`). The lexer stays context-free. New row P-22 |
| S6 MINOR | E0050–E0060 have no decisions row | Add P-24 listing them, as L-2 does for the lexer codes |
| S7 MINOR | A doc on a variant lands in `SumDef`, not in `Variant` | Attach it inside `Variant`, as for fields. Re-bless 033 |
| S8 MINOR | `a` NL `\|> b` gives E0035 | Require the `\|x\|` shape for E0035 |
| S9 MINOR | The E0053 fix before a non-pattern line leaves a new E0050 | Offer the fix only when the next line starts a pattern |
| S10 MINOR | Interpolation in a foreign symbol or a test or bench name | E0050 "must be a plain text literal". `assert` messages may interpolate. New row P-23 |
| S11 MINOR | P-5's text about `Self.empty()` is stale | Correct P-5 |
| S12 MINOR | Idiom variants with no rejecting case: `throw`, `use x::*`, `lambda x:`, `func`, `function`, `case`, `extends`, `forall` outside a test | Add cases |
| R1 BLOCKER | `if if if …` and `match match …` overflow the stack: the condition and scrutinee `expr` skip `enter_depth` | Wrap them in `enter_depth`/`leave_depth`. Add `if` and `match` condition rows to `nests()`. Extend P-16 |
| R2 MAJOR | `skip_one` passes `continues = true`, so `skip_line` runs on to the closer or EOF, swallowing later statements (blessed in 102, 114, 116, 129) | Pass `continues(k)`. Re-bless those four trees and read them. Test: `let x = 1 2` NL `let y = 3 4` gives two E0050 |
| R3 MAJOR | A missing `}` reads the next `fn g()` as a lambda and adds a bogus E0050 | In a Sensitive block, a line that starts at column 1 with an item keyword breaks the region. Add a case |
| R4 MINOR | Fuel runs out when unwinding 150 to 200 or more unclosed regions | Reset `stuck` in `pop_region`. Add a unit test |
| R5 MINOR | `to_text` and `to_json` indent by depth, which is quadratic on chains | Cap the indent at 64 |
| R6 MINOR | `view` clones every Token | Map kinds on read, or clone only the tokens that change |
| R7 MINOR | `"{a` gives E0051 on top of the lexer errors | Hold the E0051 when a lexer error precedes it on the same line |
| R8 MINOR | The release/newline/progress/skip_line loop is duplicated 4×, and there are 3 keyword lists | One shared helper and one keyword predicate |
| R9 MINOR | `unwrap_or(Completed(0))` at exprs.rs:455 | Return the completion directly |
| R10 MINOR | 12 error messages are reached by no test | Add a case or unit test for each |

### Deferred

| ID | Item | Reason |
| --- | --- | --- |
| D1 | **Done in design 053 (#32).** A missing `}` in a match body, record type or impl/interface body still swallows the rest of the file; R3 fixed this for blocks only | These are item-level regions. A column-1 item keyword is a valid member line inside impl and interface bodies, so the R3 rule cannot simply be extended. It needs its own rule (for example, an indentation heuristic) and its own review. Next parser-touching slice |
| D2 | **Unit-tested in design 053 (#33).** Two messages have no test: "expected `in`, `len` or `matching`" (only reachable after the recogniser has seen one) and the internal fuel message (P-19) | Not reachable from input |

No confirming code-review round: the fixes leave the design unchanged. The orchestrator re-ran each BLOCKER's input against 111fbe9, and verify.sh passes.
