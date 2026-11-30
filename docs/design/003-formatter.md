# 003: Formatter

**Implements:** DOC-SPEC 14 (Formatter, `agl fmt`, E0010), 15 step 1 ("test that formatting is idempotent"); INV-8. **Pitfalls:** none in DOC-NOTES 8 name the formatter; P-1 (fn header region), P-3 (continuation), P-6 (trailing commas), P-17 (paren nodes), P-21 (spec corpus), L-5, L-13. **Status:** built

## Scope

- `agl fmt [path…]`: rewrites `.agl` files into canonical form, writing a file only when it changes.
- **E0010** "not in canonical form", reported by `agl check`, with a safe fix, so `agl fix` formats. `agl fmt` has no `--check`, because `agl check` already answers that question (INV-8).
- The DOC-SPEC 14 rules:
  - two-space indent and 100 columns;
  - imports sorted with `std` first;
  - one blank line between items;
  - a list on one line if it fits, else one element per line with a trailing comma;
  - redundant parentheses removed;
  - comments kept in place and never reflowed.
- The layout of every node kind the parser produces, and the literal spellings that L-5 and L-13 left to the formatter.
- **Out of scope:**
  - `agl fix` itself (slice 004 or later). This slice only produces the E0010 fix.
  - Files with syntax errors.
  - Printing `api.agli`.

## Design

**Principle.** The output depends only on the significant tokens and the comments, plus one bit per comment: whether a newline precedes it (own-line or trailing). Spacing, indentation, blank lines and line breaks in the input are discarded.

**Modules** in `crates/agl-syntax/src/fmt/`:

| Module | Does |
| --- | --- |
| `mod.rs` | The API |
| `trivia.rs` | Attaches comments to tokens |
| `build.rs` | Tree → doc IR |
| `parens.rs` | Paren removal |
| `imports.rs` | Import order |
| `measure.rs` | Group widths |
| `print.rs` | Layout |
| `normalize.rs` | Self-check normaliser |
| `check.rs` | `check_file`, E0010 |

**API.**
- `enum FmtError { Syntax(Vec<Diagnostic>), Internal(String) }`.
- `format_parsed(src, &Parsed, root) -> Result<String, FmtError>`, where `root` is a new public `Root { File, Items, Stmts }`; a public `parse_root(src, Root)` replaces the three entry points' shared helper and serves the self-check's re-parse. `format(src)` is the `File` shorthand.
- `fmt::check_file(src) -> Result<Vec<Diagnostic>, FmtError>` parses once and returns the parse diagnostics, plus E0010 when there are no errors and the output differs. `Internal` is never a `Diagnostic`, because `Diagnostic::error` asserts a registered code.
- `agl check` calls `check_file`. `agl fmt` reuses `agl_files`, calls `format`, and continues past failing files.
  - A file with syntax errors: print its diagnostics, and say that `agl fix` applies the safe fixes (E0001 for CRLF and tabs, for example). Exit 1.
  - An `Internal` error: print it with the file name, and exit 2 at the end.
- `apply_edits` moves to `diag.rs`, for the harness now and for `agl fix` later.

**Pipeline.**

1. **Gate.** If `Parsed` has an `error`, return `Syntax`. A broken tree is never printed.
2. **Trivia** (`trivia.rs`). This runs at token level before the walk, because comments sit as siblings at arbitrary nodes (`tree.rs`). Each comment is either:
   - **leading**: own-line, attached to the next significant token; or
   - **trailing**: attached to the previous one, and printed after any separator that follows that token. So the output is `b, // y` and `A => 1, // y`, never `b // y,`.

   A `DocComment` the parser attached stays with its item.
3. **Build** (`build.rs`).
   - Walk with `preorder` (explicit stack) and emit a flat `Vec<Doc>` with these variants:
     - `Text`, `Space`
     - `Line` (a space when flat), `SoftLine` (nothing when flat), `HardLine`, `BlankLine`
     - `IfBroken(",")`
     - `LineSuffix(comment)`
     - `Group(Open|Close)`, `Indent(Open|Close)`
   - Nesting is by matched markers, never `Box`.
   - Kind rules index **significant** children only, through a helper that skips trivia and returns `Option`.
   - An unexpected child shape falls back to printing its tokens space-joined, and the self-check judges the result. The builder never indexes or panics.
4. **Left-recursive chains are flattened.** A node is *transparent* (no markers) when it is the first child of a parent of the same chain kind:
   - a `BinExpr` at the same precedence level;
   - a postfix chain (`FieldExpr`, `CallExpr`, `TryExpr`);
   - an `else if`;
   - a `UnionType`.

   The list of kinds is derived from the loops in the parser that build left-nested nodes with `precede`. Each kind has its own stress test. A chain root decides F-5 (segment count, lambda argument) from its left spine; lambda presence uses prefix counts of `Lambda` over the preorder numbering, so each lookup is O(1). A flag stack keeps `Enter`/`Leave` matched. One chain is then one group with one indent, so `a+a+…` with 100,000 terms prints in O(n) output, not O(n²), and breaks after every operator of the level at once.
5. **Measure** (`measure.rs`) is one backward pass with two accumulators. For each `Group(Open)` it computes:
   - its flat width, counting `IfBroken` as 0;
   - its **tail**: the flat width of what follows, up to the next line break outside it, counting `IfBroken` as 1.

   A `LineSuffix` is emitted at its token's position, and a group's `Close` goes before the suffix of the group's last token. A `LineSuffix` between a group's `Open` and `Close` makes that group infinite. In a tail it counts 0, so `f(a, b) // long` stays flat (F-21) while `(b // y` + newline + `, c)` breaks. A group containing a `HardLine` has infinite width.
   - **Trailing lambda (F-20).** The call's argument list closes its group at the lambda's `{` (`Group(HeadClose)`), so the head is measured only up to there. The body sits outside that group. Its `HardLine`s still make every *ancestor* group infinite.
6. **Print** (`print.rs`), Wadler/Oppen style. A group is flat if `column + width + tail <= 100`; otherwise it is broken. A broken outer group does not force its inner groups to break. A pending `LineSuffix` is buffered and flushed at the next newline; a `Space` after it is dropped. A trailing lambda's body starts with `Reset`, which returns to break mode, so statements in it are laid out on their own even when the head printed flat. Columns count scalar values. Output ends with exactly one LF.
7. **Self-check** (`normalize.rs`). Re-parse the output with the same root. It must have no errors. Then compare normalised preorder sequences of the input tree and the output tree. Each element is `Enter(kind)`, a token `(kind, value, text)`, or `Leave`. Both sides are normalised the same way:
   - drop each `ParenExpr`/`ParenType` with its own `(` `)`;
   - drop newline tokens and plain comments;
   - drop any `,` before a closer or before `;`;
   - compare literal tokens by kind and cooked value, not by text, so F-8 is checked rather than assumed;
   - sort the `ImportDecl` ranges by their normalised sequence.

   `DocComment` tokens stay in the structure. Plain comments are compared as a sorted multiset of their text. Re-lexing alone would miss a break placed where P-3 does not continue a line, because the tokens survive but the statement splits. On mismatch, return `Internal`. This check is what makes the E0010 fix `safe`. It does not prove comments stayed *in place*; cases 014, 104, 117 and 118 pin that.

**Layout rules.**

| Construct | Flat | Broken |
| --- | --- | --- |
| Comma lists: args, params, type args and params, tuples, list literals, record fields and patterns, lambda params | `(a, b)`, `{ a: T, b: T }` | one element per line, indented, trailing `,` |
| **Trailing lambda** (F-20): a call whose last argument is a lambda, labelled or not | the other arguments stay on the call line, and the lambda's body breaks inside its braces (spec 004, 006) | the full list rule, if the head up to `fn(…) {` does not fit |
| Body of a `fn`, `law`, `test` or `bench` | `{ e }` only when the one statement is an atom: a literal (an interpolated text literal included), a name or `todo` (spec 001, 003, 004) | `{`, statements, `}` |
| Small block: lambda body, `if`/`else` branch, or match-arm block, with one statement that contains no block and no comment | `{ e }` (spec 004, 005, 006) | `{`, statement, `}` |
| Any other block | — | always broken, one statement per line, no blank lines (F-1) |
| `match` body | — | always broken, one arm per line, each ending in `,` |
| `if c { a } else { b }` | one line if every branch of the whole `else if` chain is small and the chain fits | `} else {`, `} else if` |
| Binary chain | `a + b * c` | break after each operator of the outermost level, +2 |
| Method chain (≥ 2 `.name(…)` segments) | flat if it fits and no segment takes a lambda | receiver and first call stay; each later segment on its own line, +2 (spec 006) |
| `fn` header of a `FnDecl` or lambda (P-1 region) | one line through the return type | break before `->` (+2), then inside `( )`; `{` on its own line at the item indent (spec 001) |
| Header of a `FnSig`, `foreign fn` or fn type (ordinary newline rules, P-1) | one line | break only inside `( )`, never before `->` or `=` |
| Clauses (`requires`, `ensures`, `noalloc`, all of §2 `Clause`) | — | one per line, +2; then `{` on its own line |
| `;` parameter separator | `a: A; b: B` | one parameter per line; the last positional line ends in `;`, with no `,` before it (F-18) |
| Sum def | `= | A | B` | one `| Variant` per line, +2 |
| Items and members | — | one blank line between items (fn and `test` included), and between `impl` and `interface` members; doc comments directly above. A comment block between items gets the blank line **before** it, so it attaches to the next item. Comments after the last item follow one blank line |
| File | — | `module`, blank, imports (no blanks between them), blank, items |

**Spacing.**
- One space each side of binary operators, `->`, `=>`, `=` and `|`.
- One space after `,`, `;` and `:`.
- Nothing inside `()`, `[]` and `<>`; one space inside a one-line block or record `{ }`. Interpolation braces take no spaces: `"{a}"`.
- No space around `?`, `!`, `.`, prefix `-` and `!`, `..` and `..=`.
- Interpolations print flat with the same spacing and never break (E0003).

**Comments.** Breaks next to a comment are legal, because the source had a newline at the same token boundary (P-3). Any group that contains a comment is broken. Parens that contain a comment are kept. Comment text is unchanged except for trailing spaces (F-11), and a comment longer than 100 columns stays as it is.

**Imports.**
- Sort order:
  - `std` paths first;
  - then segment by segment in byte order;
  - the sort is stable, so duplicates keep their order and their comments.
- An own-line comment directly above an import, and a trailing comment on it, travel with that import.
- Comments between `module` and the first import stay above the sorted block (F-10).

**Redundant parentheses** are removed exactly when the re-parse gives the same tree without the paren node. `parens.rs` decides this from:
- binding power;
- associativity, so the right operand of a left-associative operator at the same level keeps its parens, as in `a - (b - c)` and `a + (b + c)`;
- the parser's one-prefix-operator limit: `-(-a)` keeps its parens, since `- -a` is E0050.

A name or field in parens before `<` keeps them only when the parser's type recogniser, run over the output tokens from that `<`, finds type arguments followed by `(`: `f((a) < B, C > (d, e))` would otherwise re-parse as the generic call `a<B, C>(d, e)` (017), while `(a) < b` loses them (115). Comparisons don't chain, so `(a < b) == c` keeps its parens. An `if`, `match` or lambda used as an operand or receiver loses them, because the parser yields the same tree (probe by spec-reviewer). In types, `(A | B)` inside type arguments is redundant (spec 001); a union or fn type in a slot where the re-parse would differ keeps its parens. The conformance cases pin each kept form, and the self-check catches any miss.

**Depth and size.** Every pass is iterative. A test formats 255 nested levels of each production in a thread with a 2 MB stack. One stress test per left-recursive production (binary, postfix, `else if`, union, sum) asserts that output size is linear in the input.

## Errors and recovery

- **E0010** (registered, not provisional; DOC-SPEC 14 assigns it). One per file.
  - Span: from the first differing byte to the end of that line.
  - Fix: `safe`, one edit over the smallest differing region. The common prefix and suffix are computed on bytes, both ends are snapped to char boundaries, and the suffix is clamped to `min(len) − prefix`, so the two never overlap.
  - Applying the fix yields `format(input)`, and a harness check proves it.
- A file with syntax errors gets its parse diagnostics and no E0010: one root cause, one diagnostic.
- `Internal` is never a diagnostic. A sweep test proves that no conformance case, spec example or char-boundary prefix of one trips it.

## Spec gaps and defects

| Id | Question | Choice | Why |
| --- | --- | --- | --- |
| F-1 | Blank lines inside blocks | Dropped | INV-8. Not forced, because the lexer's LF tokens would allow keeping one: **for the user to rule on** |
| F-2 | Who reports E0010 | `agl check` only, on error-free files, with a safe fix | D-04 rejected "an optional formatter". The fix lets `agl fix` format |
| F-3 | One-line blocks | Item bodies only for an atom. Small blocks for one block-free statement. Others never | Matches spec 001, 003, 004, 005 |
| F-4 | `match` layout | Always broken | Spec examples; arms end in `,` |
| F-5 | Method chains | Flat if it fits and has no lambda argument. Otherwise receiver and first call, then one segment per line | Spec 006 breaks a chain that fits |
| F-6 | Sum layout | Flat with leading `|` if it fits; otherwise one variant per line | Spec 010 |
| F-7 | Long binary expressions | Break after each operator of the outermost level | P-3 allows a break only after the operator |
| F-8 | Literal spelling (L-5, L-13) | Exponent `e` lowercase with no `+`. Hex digits uppercase. **`_` grouping kept as written**, so `1000` and `1_000` are both canonical | INV-8 would argue for normalising grouping, but grouping carries intent (`0xFFFF_0000`): **for the user to rule on** |
| F-9 | Redundant parens | Removed exactly when the re-parse gives the same tree | DOC-SPEC 14, INV-8 |
| F-10 | Import order details | `std` first, then segment-wise byte order, stable. Header comments stay above the block | Duplicates belong to the checker |
| F-11 | Comment text | Unchanged except trailing spaces | "Never reflowed" |
| F-12 | Lines over 100 columns | Allowed where no break exists (a long literal, name or comment) | Not an error |
| F-13 | Interpolations | Flat, with normal spacing | E0003 forbids a break |
| F-14 | Spec examples | Formatted with their manifest root. Not fixed points: 001 (a fragment, P-21), 008 and 010 (adjacent items with no blank line), 008, 011 and 012 (comments aligned by hand). Listed in `conformance/spec-examples/fmt-defects.json`, not `known-defects.json`, which means "does not parse" | DOC-SPEC 14 wins over the examples (W-2) |
| F-15 | E0010 position and fix | First differing byte. One minimal safe edit | One diagnostic per file |
| F-16 | Files with syntax errors | Not formatted, no E0010. `agl fmt` says to run `agl fix` | One root cause |
| F-17 | Broken `fn` header | FnDecl and lambda: break before `->` first, `{` on its own line. FnSig, foreign fn and fn type: break inside `( )` only | P-1: a newline before `->` is legal only inside the header region (spec-reviewer probe) |
| F-18 | `;` separator when broken | Ends the last positional line, with no `,` before it | P-6 accepts `,;`; this keeps one spelling |
| F-19 | Trailing comment spacing | One space before `//`, no alignment | Spec 008, 011 and 012 align by hand at no consistent column |
| F-20 | **Spec defect.** Trailing lambda | The last-argument lambda stays on the call line, and its body breaks | Spec 004 and 006 do this. DOC-SPEC 14's "otherwise one element per line" would break every argument. **For the user to rule on** |
| F-21 | Width of a trailing comment | Not counted. `f(a, b) // long` keeps the list flat | A comment never changes code layout |

## Conformance plan

**Layout.** Cases live in `conformance/fmt/NNN-name/`, following DOC-SPEC 15, each with `input.agl` and `expected.agl`. A `0xx` case is already canonical: `expected == input`, with no E0010. A `1xx` case is not, and also has a `diagnostics.json` holding the single E0010.

**What the harness checks on each case.**
- `format(input) == expected`.
- `format(expected) == expected` (idempotence).
- `apply_edits(input, E0010 fix) == expected`.
- The self-check passes.

**The sweep** runs over every accepting `parse/` case and every spec example, using each one's root:
- idempotence;
- the self-check;
- on every char-boundary prefix, no panic; and wherever `format` returns `Ok`, idempotence again.

| Case | Kind | Pins |
| --- | --- | --- |
| 001-canonical-file | accepts | module, imports, items, spacing |
| 002-one-line-lists, 003-broken-lists | accepts | list rule, trailing comma |
| 004-blocks-and-if, 005-match | accepts | F-3, F-4 |
| 006-chains, 007-sums, 008-binary-break | accepts | F-5, F-6, F-7 |
| 009-comments, 010-long-lines | accepts | F-11, F-12, F-21 (a long literal, a long comment, a trailing comment past column 100) |
| 011-fn-header-broken, 012-semicolon-params-broken, 013-sig-and-foreign-broken | accepts | F-17, F-18 |
| 014-comments-between-items, 015-trailing-lambda | accepts | comment blocks, F-20 (including a long binary chain in the body and a labelled last argument) |
| 016-width-100-exactly | accepts | exactly 100 columns, with non-ASCII scalars in a text literal |
| 017-parens-kept | accepts | each kept form (F-9) |
| 101-indent-and-spacing | rejects | indent, spacing |
| 102-unsorted-imports, 103-std-not-first, 104-import-comments | rejects | F-10, comments that travel, header comment, trailing import comment |
| 105-blank-lines-between-items, 106-blank-lines-in-block | rejects | item separation, F-1 |
| 107-list-too-long, 108-list-trailing-comma-flat, 109-width-101 | rejects | list rule both ways, boundary |
| 110-one-line-body, 111-one-line-match, 112-long-sum, 113-long-binary, 114-long-fn-header | rejects | F-3, F-4, F-6, F-7, F-17 |
| 115-redundant-parens | rejects | F-9, including `(if …) + 1`, `(match …).f()`, `(fn() { 1 })()`, `Result<T, (A | B)>` |
| 116-literal-spelling | rejects | F-8, including `0x1E` next to `+1` |
| 117-comment-forces-break, 118-trailing-comma-before-comment | rejects | comments, the separator before a trailing comment (list and match) |
| 119-interpolation-spacing | rejects | F-13: `"{a+b}"`, `"{a}{b}"`, `"{a} {b}"`, a nested text |
| 120-syntax-error-not-formatted | rejects (parse error only) | F-16 |
| 121-chain-with-lambda, 122-comma-before-semicolon, 123-comment-alignment | rejects | F-5, F-18, F-19 |
| 124-e0010-utf8, 125-e0010-overlap, 126-e0010-final-lf | rejects | F-15 edge cases: a differing byte inside a scalar, a shrinking run of blank lines, a missing final LF |
| spec examples | fixed points, except those listed in `fmt-defects.json` | F-3, F-5, F-17, F-20, the layout table |

Unit tests: measure at element ends of 99, 100 and 101 columns; the stress tests above.

## Review

- spec-reviewer (design round 2, 61ed5fd): ship. 6 MINOR fixed in this revision: F-20 measure, interpolation spacing, interpolated atom, `-(-a)` reason, comment placement left to cases, `else if` chains.
- rust-reviewer (design round 2, 61ed5fd): fix-then-ship. 2 MAJOR fixed in this revision: `LineSuffix` placement in measure, the F-20 head group with `Reset`. 3 MINOR adopted: parser-derived chain kinds with prefix counts, public `Root`, grouping not caught by the cooked-value comparison (accepted under F-8).
- spec-reviewer (design, 86402e8): fix-then-ship. 1 BLOCKER (parens kept around an if, match or lambda operand) and 7 MAJOR. All are addressed in this revision: F-9 (re-parse rule), F-17 (P-1 header forms), F-20 (spec defect), F-14 (adjacent items, manifest roots), F-8 (flagged for the user), and the missing cases. MINORs: F-2 wording, `noalloc` clauses, import comments. All fixed.
- rust-reviewer (design, 86402e8): fix-then-ship. 7 MAJOR, all addressed: trivia pass, transparent chains with linear-size tests, `FmtError`, E0010 diff clamping with 3 cases, `fmt-defects.json`, self-check normalisation (cooked values, doc comments kept, comment multiset), measure accumulators and F-21. MINORs adopted: stable import sort, interpolation cases, prefix sweep, `apply_edits` in `diag.rs`, the F-16 message, module split.
