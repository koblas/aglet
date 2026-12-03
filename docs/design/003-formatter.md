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

**Principle.** The output depends only on the significant tokens and the comments, plus one bit per comment: whether a newline precedes it (own-line or trailing), and one bit per comment and statement start: whether a blank line precedes it (F-1). Spacing, indentation, runs of blank lines and other line breaks in the input are discarded.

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
- `fmt::check_file(src) -> Result<Vec<Diagnostic>, String>` parses once and returns the parse diagnostics, plus E0010 when there are no errors and the output differs; `Err` is a failed self-check's message. `Internal` is never a `Diagnostic`, because `Diagnostic::error` asserts a registered code.
- `agl check` calls `check_file`. `agl fmt` reuses `agl_files`, calls `format`, and continues past failing files.
  - A file with syntax errors: print its diagnostics, and say the file was not formatted. Exit 1.
  - A changed file is written to a temporary file beside it and renamed over it.
  - An `Internal` error: print it with the file name, and exit 2 at the end.
- `apply_edits` moves to `diag.rs`, for the harness now and for `agl fix` later.

**Pipeline.**

1. **Gate.** If `Parsed` has an `error`, return `Syntax`. A broken tree is never printed.
2. **Trivia** (`trivia.rs`). This runs at token level before the walk, because comments sit as siblings at arbitrary nodes (`tree.rs`). Each comment is either:
   - **leading**: own-line, attached to the next significant token; or
   - **trailing**: attached to the previous one, and printed after a `,` or `;` that follows that token. So the output is `b, // y` and `A => 1, // y`, never `b // y,`. It moves past nothing else: before any other text or group the builder emits `CommentBreak`, a newline at continuation indent (+2), legal because the source had a newline right after the comment.

   A `DocComment` the parser attached stays with its item.
3. **Build** (`build.rs`).
   - Walk with `preorder` (explicit stack) and emit a flat `Vec<Doc>` with these variants:
     - `Text`, `Space`
     - `Line` (a space when flat), `SoftLine` (nothing when flat), `HardLine`, `BlankLine`, `CommentBreak`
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
   - a `UnionType` is one flat node, so it needs no flattening; it is one group with one indent, breaking before each `|`.

   The list of kinds is derived from the loops in the parser that build left-nested nodes with `precede`. Each kind has its own stress test. A chain root decides F-5 (segment count, lambda argument) from its left spine; lambda presence uses prefix counts of `Lambda` over the preorder numbering, so each lookup is O(1). A flag stack keeps `Enter`/`Leave` matched. One chain is then one group with one indent, so `a+a+…` with 100,000 terms prints in O(n) output, not O(n²), and breaks after every operator of the level at once.
5. **Measure** (`measure.rs`) is one backward pass with two accumulators. For each `Group(Open)` it computes:
   - its flat width, counting `IfBroken` as 0;
   - its **tail**: the flat width of what follows, up to the next line break outside it, counting `IfBroken` as 1. A later group counts only up to its own first line break, since it can break on its own (`let x: List<T> = [ … ]` breaks the list, not `<T>`; fmt 133). Inside an interpolation, where groups cannot break, it counts at its flat width.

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
| Comma lists: args, params, type args and params, tuples, list literals, record fields and patterns, lambda params | `(a, b)`, `{ a: T, b: T }` | one element per line, indented, trailing `,`; a single source blank line between elements is kept (F-1) |
| **Trailing lambda** (F-20): a call whose last argument is a lambda, labelled or not | the other arguments stay on the call line, and the lambda's body breaks inside its braces (spec 004, 006) | the full list rule, if the head up to `fn(…) {` does not fit |
| Body of a `fn`, `law`, `test` or `bench` | `{ e }` only when the one statement is an atom: a literal (an interpolated text literal included), a name or `todo` (spec 001, 003, 004) | `{`, statements, `}` |
| Small block: lambda body or `if`/`else` branch, with one statement that contains no block and no comment (a match-arm block always breaks, F-23) | `{ e }` (spec 004, 005, 006) | `{`, statement, `}` |
| Any other block | — | always broken, one statement per line; a single source blank line between statements or comments is kept, none after `{` or before `}` (F-1) |
| `match` body | — | always broken, one arm per line, each ending in `,` |
| `if c { a } else { b }` | only as a value (not an `ExprStmt`, looking through `?` and dropped parens), and only if every branch of the whole `else if` chain is small and the chain fits (F-22) | `} else {`, `} else if` |
| Binary chain | `a + b * c` | break after each operator of the outermost level, +2 |
| Postfix chain (≥ 2 `.name` segments, fields or calls; `?` attaches) | flat if it fits, unless ≥ 2 calls and a lambda argument after the receiver | receiver and first segment stay; each later segment on its own line, +2. With the lambda, only calls break, always (spec 006) |
| Union type | `A \| B` | a break before each `\|`, +2 |
| Range | `0..n` | never breaks (F-12) |
| Paren kept for a comment | — | always broken: `(`, content +2, `)` on its own line, no trailing comma |
| `fn` header of a `FnDecl` or lambda (P-1 region) | one line through the return type; measured through `{`, so the body does not count | break before `->` (+2), then inside `( )`; `{` on its own line at the item indent (spec 001) |
| Header of a `FnSig`, `foreign fn` or fn type (ordinary newline rules, P-1) | one line | break only inside `( )`, never before `->` or `=` |
| Clauses (`requires`, `ensures`, `noalloc`, all of §2 `Clause`) | — | one per line, +2; then `{` on its own line |
| `;` parameter separator | `a: A; b: B` | one parameter per line; the last positional line ends in `;`, with no `,` before it (F-18) |
| Sum def | `= | A | B`, only when no variant has fields (F-6) | one `| Variant` per line, +2 |
| Items and members | — | one blank line between items (fn and `test` included), and between `impl` and `interface` members; doc comments directly above. A comment block between items gets the blank line **before** it, so it attaches to the next item. Comments after the last item follow one blank line |
| File | — | `module`, blank, imports (no blanks between them), blank, items |

**Spacing.**
- One space each side of binary operators, `->`, `=>`, `=` and `|`.
- One space after `,`, `;` and `:`.
- Nothing inside `()`, `[]` and `<>`; one space inside a one-line block or record `{ }`. Interpolation braces take no spaces: `"{a}"`.
- No space around `?`, `!`, `.`, prefix `-` and `!`, `..` and `..=`.
- Interpolations print flat with the same spacing and never break (E0003). The builder tracks interpolation depth: inside one, a `HardLine` becomes a `Line` (a space), a chain break becomes nothing, and a trailing lambda gets no `Reset`.

**Comments.** Breaks next to a comment are legal, because the source had a newline at the same token boundary (P-3). Any group that contains a comment is broken. Parens that contain a comment are kept, and laid out broken. A trailing comment moves only past `,` or `;` (step 2). A run of comment groups between items merges into one block. Comment text is unchanged except for trailing spaces (F-11), and a comment longer than 100 columns stays as it is.

**Imports.**
- Sort order:
  - `std` paths first;
  - then segment by segment in byte order;
  - the sort is stable, so duplicates keep their order and their comments.
- An own-line comment directly above an import, and a trailing comment on it, travel with that import.
- Comments between `module` and the first import stay above the sorted block (F-10), even one that describes an import that sorts later (case 104).

**Redundant parentheses** are removed exactly when the re-parse gives the same tree without the paren node. `parens.rs` decides this from:
- binding power;
- associativity, so the right operand of a left-associative operator at the same level keeps its parens, as in `a - (b - c)` and `a + (b + c)`;
- the parser's one-prefix-operator limit: `-(-a)` keeps its parens, since `- -a` is E0050.

After the drop decisions, every comparison `<` whose left operand would end, in the output, in a name or field (walking binary right operands, prefix operands and dropped parens) is checked with the parser's type recogniser over the output tokens. If it reads type arguments followed by `(`, one dropped paren is restored: the outermost one closing just before the `<`, else the first one with a delimiter in the recognised span whose restoring breaks the reading. This repeats, with a fresh recogniser per pass, until nothing changes; it ends because restoring only turns a drop into a keep and the input parses as it does. `f((a) < B, C > (d, e))` would otherwise re-parse as the generic call `a<B, C>(d, e)` (017), while `(a) < b` loses them (115). A literal receiver loses its parens (`1.f` lexes as `1`, `.`, `f`), and a field used as a callee keeps them (`(r.f)(x)`, F-9). Comparisons don't chain, so `(a < b) == c` keeps its parens. An `if`, `match` or lambda used as an operand or receiver loses them, because the parser yields the same tree (probe by spec-reviewer). In types, `(A | B)` inside type arguments is redundant (spec 001); a union or fn type in a slot where the re-parse would differ keeps its parens. The conformance cases pin each kept form, and the self-check catches any miss.

**Depth and size.** Every pass is iterative. A test formats 255 nested levels of each production in a thread with a 2 MB stack. One stress test per left-recursive production (binary, postfix, `else if`, union, sum), at 20,000 terms, asserts that output size is linear in the input; another formats a call with 16,000 lambda arguments (the trailing-lambda test is O(1) per lambda).

## Errors and recovery

- **E0010** (registered, not provisional; DOC-SPEC 14 assigns it). One per file.
  - Span: from the first differing byte to the end of that line.
  - Fix: `safe`, one edit over the smallest differing region. The common prefix and suffix are computed on bytes, both ends are snapped to char boundaries, and the suffix is clamped to `min(len) − prefix`, so the two never overlap.
  - Applying the fix yields `format(input)`, and a harness check proves it.
- A file with syntax errors gets its parse diagnostics and no E0010: one root cause, one diagnostic.
- `Internal` is never a diagnostic. A sweep test proves that no conformance case, spec example or char-boundary prefix of one trips it, nor any of five fixed mutations of each (a comment after every line, a comment line before every line, a break after every `,`, lines joined after an opener or `,`, longer names).

## Spec gaps and defects

| Id | Question | Choice | Why |
| --- | --- | --- | --- |
| F-1 | Blank lines inside blocks | A run collapses to one; a single blank line is kept (user ruling, gofumpt style) | Readability over compactness; weakens INV-8 by design |
| F-2 | Who reports E0010 | `agl check` only, on error-free files, with a safe fix | D-04 rejected "an optional formatter". The fix lets `agl fix` format |
| F-3 | One-line blocks | Item bodies only for an atom that fits; after clauses, `{ x }` on its own line. Small lambda and `if` branch blocks for one block-free statement; match-arm blocks never (F-23). Others never | Matches spec 001, 003, 004 |
| F-4 | `match` layout | Always broken | Spec examples; arms end in `,` |
| F-5 | Postfix chains | Segments are `.name`s, fields or calls. Flat if it fits, unless two or more calls and a lambda argument force the calls to break. Otherwise receiver and first segment, then one segment per line | Spec 006 breaks a chain that fits |
| F-6 | Sum layout | Flat only when no variant has fields and it fits; otherwise one variant per line | User ruling: comprehension over compactness |
| F-7 | Long binary expressions | Break after each operator of the outermost level | P-3 allows a break only after the operator |
| F-8 | Literal spelling (L-5, L-13) | Exponent `e` lowercase, no `+`, no leading zeros. Hex digits uppercase. `\u{…}` uppercase, no leading zeros. **Kept as written**: `_` grouping, zeros after `0x`/`0b`, trailing zeros of a float, an escape versus its character | INV-8 would argue for normalising these, but grouping carries intent (`0xFFFF_0000`): **ruled by the user: keep as written** |
| F-9 | Redundant parens | Removed exactly when the re-parse gives the same tree; also kept around a field used as a callee, `(r.f)(x)` | DOC-SPEC 14, INV-8; a function-valued field may resolve differently from a method in slice 004 |
| F-10 | Import order details | `std` first, then segment-wise byte order, stable. Header comments stay above the block | Duplicates belong to the checker |
| F-11 | Comments | Text unchanged except trailing spaces. A trailing comment moves only past `,` or `;`; otherwise the line breaks after it, +2 | "Kept in place, never reflowed" |
| F-12 | Lines over 100 columns | Allowed where no break exists (a long literal, name or comment, a range). Unions break before `|`, chains before `.`. Width counts scalar values | Not an error |
| F-13 | Interpolations | Flat, with normal spacing; a forced break prints as a space, or nothing before `.` | E0003 forbids a break |
| F-14 | Spec examples | Formatted with their manifest root. Not fixed points: 001 (a fragment, P-21), 005 (a match-arm block on one line, F-23), 006 (a statement `if` on one line, F-22), 008 and 010 (adjacent items with no blank line), 008, 011 and 012 (comments aligned by hand). Listed in `conformance/spec-examples/fmt-defects.json`, not `known-defects.json`, which means "does not parse" | DOC-SPEC 14 wins over the examples (W-2) |
| F-15 | E0010 position and fix | First differing byte. One minimal safe edit | One diagnostic per file |
| F-16 | Files with syntax errors | Not formatted, no E0010. `agl fmt` prints the diagnostics and exits 1 | One root cause |
| F-17 | Broken `fn` header | FnDecl and lambda, measured through `{`: break before `->` first, `{` on its own line. FnSig, foreign fn and fn type: break inside `( )` only | P-1: a newline before `->` is legal only inside the header region (spec-reviewer probe) |
| F-18 | `;` separator when broken | Ends the last positional line, with no `,` before it | P-6 accepts `,;`; this keeps one spelling |
| F-19 | Trailing comment spacing | One space before `//`, no alignment | Spec 008, 011 and 012 align by hand at no consistent column |
| F-20 | **Spec defect; ruled by the user: the lambda stays on the call line.** Trailing lambda | The last-argument lambda stays on the call line, and its body breaks | Spec 004 and 006 do this. DOC-SPEC 14's "otherwise one element per line" would break every argument. |
| F-21 | Width of a trailing comment | Not counted. `f(a, b) // long` keeps the list flat | A comment never changes code layout |
| F-22 | `if` layout | A statement `if` (an `ExprStmt`, through dropped parens) always breaks; a value `if` may be one line | User ruling: comprehension over compactness |
| F-23 | Match-arm blocks | An arm written with braces always breaks its block | User ruling: comprehension over compactness |

## Conformance plan

**Layout.** Cases live in `conformance/fmt/XNNN-name/`, following DOC-SPEC 15, each with `input.agl` and `expected.agl`. A `0NNN` case is already canonical: `expected == input`, with no E0010. A `1NNN` case is not, and also has a `diagnostics.json` holding the single E0010.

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
| 004-blocks-and-if, 005-match | accepts | F-3, F-4, F-23 |
| 006-chains, 007-sums, 008-binary-break | accepts | F-5, F-6, F-7 |
| 009-comments, 010-long-lines | accepts | F-11, F-12, F-21 (a long literal, a long comment, a trailing comment past column 100) |
| 011-fn-header-broken, 012-semicolon-params-broken, 013-sig-and-foreign-broken | accepts | F-17, F-18 |
| 014-comments-between-items, 015-trailing-lambda | accepts | comment blocks, F-20 (including a long binary chain in the body and a labelled last argument) |
| 016-width-100-exactly | accepts | exactly 100 columns, with non-ASCII scalars in a text literal |
| 017-parens-kept | accepts | each kept form (F-9), including every paren that blocks a generic reading, and `(r.f)(a)` |
| 018-interpolation-flat, 019-clauses-atom-body | accepts | F-13 (a lambda chain, a trailing lambda and a match inside interpolations), F-3 |
| 101-indent-and-spacing | rejects | indent, spacing |
| 102-unsorted-imports, 103-std-not-first, 104-import-comments | rejects | F-10, comments that travel, header comment, trailing import comment |
| 105-blank-lines-between-items, 106-blank-lines-in-block | rejects | item separation, comment groups merging into one block, F-1 |
| 107-list-too-long, 108-list-trailing-comma-flat, 109-width-101 | rejects | list rule both ways, boundary |
| 110-one-line-body, 111-one-line-match, 112-long-sum, 113-long-binary, 114-long-fn-header | rejects | F-3, F-4, F-6, F-7, F-17 |
| 115-redundant-parens | rejects | F-9, including `(if …) + 1`, `(match …).f()`, `(fn() { 1 })()`, `Result<T, (A | B)>` |
| 116-literal-spelling | rejects | F-8, including `0x1E` next to `+1` |
| 117-comment-forces-break, 118-trailing-comma-before-comment | rejects | comments, the separator before a trailing comment (list and match) |
| 119-interpolation-spacing | rejects | F-13: `"{a+b}"`, `"{a}{b}"`, `"{a} {b}"`, a nested text |
| 120-syntax-error-not-formatted | rejects (parse error only) | F-16 |
| 121-chain-with-lambda, 122-comma-before-semicolon, 123-comment-alignment | rejects | F-5, F-18, F-19 |
| 124-e0010-utf8, 125-e0010-overlap, 126-e0010-final-lf | rejects | F-15 edge cases: a differing byte inside a scalar, a shrinking run of blank lines, a missing final LF |
| 127-trailing-comment-stays | rejects | F-11: a trailing comment never moves past `=`, `\|`, `=>`, `else` or an operand |
| 128-long-union-and-chain | rejects | F-12, F-5: a long union, a long field chain, a long call chain with `?`, an unbroken range |
| 129-long-atom-body | rejects | F-3, F-17: a long atom body breaks the body, not the header |
| 130-paren-with-comment | rejects | F-11: a paren kept for a comment is broken |
| 131-trailing-lambda-collapses, 132-trailing-comment-width | rejects | F-20, F-21 |
| spec examples | fixed points, except those listed in `fmt-defects.json` | F-3, F-5, F-17, F-20, the layout table |

Unit tests: measure at element ends of 99, 100 and 101 columns; the stress tests above; the self-check rejecting mutated output (a dropped comment, a changed token, unparseable text, a changed literal) and accepting each normalisation; the paren rules. `crates/agl/tests/cli.rs` runs `agl fmt` and `agl check` as a process.

## Review

- spec-reviewer (design round 2, 61ed5fd): ship. 6 MINOR fixed in this revision: F-20 measure, interpolation spacing, interpolated atom, `-(-a)` reason, comment placement left to cases, `else if` chains.
- rust-reviewer (design round 2, 61ed5fd): fix-then-ship. 2 MAJOR fixed in this revision: `LineSuffix` placement in measure, the F-20 head group with `Reset`. 3 MINOR adopted: parser-derived chain kinds with prefix counts, public `Root`, grouping not caught by the cooked-value comparison (accepted under F-8).
- spec-reviewer (design, 86402e8): fix-then-ship. 1 BLOCKER (parens kept around an if, match or lambda operand) and 7 MAJOR. All are addressed in this revision: F-9 (re-parse rule), F-17 (P-1 header forms), F-20 (spec defect), F-14 (adjacent items, manifest roots), F-8 (flagged for the user), and the missing cases. MINORs: F-2 wording, `noalloc` clauses, import comments. All fixed.
- rust-reviewer (design, 86402e8): fix-then-ship. 7 MAJOR, all addressed: trivia pass, transparent chains with linear-size tests, `FmtError`, E0010 diff clamping with 3 cases, `fmt-defects.json`, self-check normalisation (cooked values, doc comments kept, comment multiset), measure accumulators and F-21. MINORs adopted: stable import sort, interpolation cases, prefix sweep, `apply_edits` in `diag.rs`, the F-16 message, module split.
- spec-reviewer (code review, 052d02e): 3 BLOCKER, 3 MAJOR, 3 MINOR. rust-reviewer (code review, 052d02e): 3 MAJOR, 8 MINOR. All fixed in the fix pass below.

### Code-review findings (fix pass)

| ID | Finding | Fix | Case |
| --- | --- | --- | --- |
| S1 BLOCKER | `lt_after_name` missed shapes: `(-a) <`, `(!a) <`, `(x + a) <`, `x + (a) <`, `-(a) <`, `a < B, (C > (d, e))` gave Internal | General guard: every comparison `<` whose left operand would end in a name or field is run through the recogniser; one dropped paren is restored per generic reading, to a fixpoint | `fmt/0017`, `fmt/1015`, unit `kept_before_a_generic_reading` |
| S2 BLOCKER | Every literal receiver kept its parens (INV-8) | None is needed: `1.f`, `1.5.floor()` and `800ms.times(2)` re-parse the same | `fmt/1015` |
| S3 BLOCKER | Exponent leading zeros and `\u{…}` escapes had two spellings | `1.5e3`, `\u{41}`, `\u{FF}`; the self-check compares the exponent as a number and text by its cooked value. `0x00FF`, `1.50` and escape versus character left for the user (F-8) | `fmt/1016`, unit tests in `fmt::normalize` |
| S4 MAJOR | Long unions and field chains stayed over 100 columns | Union: a break before each `\|`, +2. Chains: every `.name` is a segment for the fit rule; the lambda rule is unchanged. Ranges never break (F-12) | `fmt/1028` |
| S5 MAJOR | Trailing comments drifted past `\|`, `=`, `=>`, `else` | A trailing comment moves only past `,` or `;`; otherwise `CommentBreak` (newline, +2) | `fmt/1027` |
| S6 MAJOR | No rejecting cases for F-20, F-21 | Added | `fmt/1031`, `fmt/1032` |
| S7 MINOR | A paren holding a comment was laid out as generic tokens | Broken: content +2, `)` on its own line | `fmt/1030` |
| S8 MINOR | F-10 header comments, scalar width, merged comment blocks, atom body after clauses not recorded | Recorded in F-3, F-10, F-11, F-12 | `fmt/0019`, `fmt/1004`, `fmt/0016`, `fmt/1005` |
| S9 MINOR | `(r.f)(x)` became the method call `r.f(x)` | Kept (F-9) | `fmt/0017` |
| R1 MAJOR | A lambda chain or a match inside an interpolation broke the line (Internal) | Interpolation depth in the builder: hard lines print as `Line`, chain breaks as nothing, no trailing-lambda reset | `fmt/0018` |
| R2 MAJOR | `normalize.rs` untested | Unit tests: four kinds of mutated output rejected, each normalisation accepted | unit |
| R3 MAJOR | CLI untested | `crates/agl/tests/cli.rs`: rewrite, canonical, syntax error, check E0010 and clean, no files | `cli.rs` |
| R4 MINOR | Trailing-lambda test quadratic | Scans forward from the frames' positions, stopping at the first node | unit `many_lambda_arguments_format_in_linear_size` |
| R5 MINOR | No mutation sweep | Five fixed mutations of every sweep source | `fmt_sweep::sweep_mutants` |
| R6 MINOR | Stress test slow | 20,000 terms | unit |
| R7 MINOR | A long atom body broke a header that fits | The `FnDecl` header group is measured through `{` | `fmt/1029` |
| R8 MINOR | `agl fmt` named the unbuilt `agl fix`; `check_file`'s unreachable `Syntax`; non-atomic write | Sentence dropped; `check_file` returns `Result<_, String>`; temp file and rename | `cli.rs` |
| R9 MINOR | `Frame.a/b/c` | `header`, `arrow`, `clauses`, `pipe` | — |
| R10 MINOR | Trivia filter duplicated | `normalize.rs` uses `significant` | — |
| R11 MINOR | `first_diff` duplicated | `tests/common/mod.rs` | — |

### Rulings round (F-1, F-22; base c0f3387, head 2e8ba90)

- spec-reviewer (review, 2e8ba90): fix-then-ship. BLOCKER (statement `if` in dropped parens not idempotent) fixed, `fmt/1037`. MAJOR blank lines between comments in a comment-only block, before imports and at end of file fixed, `fmt/1037`, `fmt/0020`. MAJOR coverage: `fmt/0020` (accepting), `fmt/1038` (blank between imports; broken value `if` collapses), `fmt::tests::statement_roots_keep_one_blank_line`. MINORs fixed: F-22 exceptions, F-1 scope (arms, fields, elements), stale "for the user" notes, F-14 lists 006, design F-22 row, INV-8 wording, open-items rows.
- rust-reviewer (review, 2e8ba90): fix-then-ship. MAJOR 1 = the BLOCKER above (`logical_parent` skips dropped parens). MAJOR 2 = the comment blank lines above. MINOR `blanks` invariant documented on the field. MINOR coverage as above.

### Rulings round 2 (F-6, F-1 arms and lists, F-22 `?`, F-23; base 2e8ba90, head 559734d)

- spec-reviewer (review, 559734d): fix-then-ship. Round 1 closed. MAJOR spec text writes field-carrying sums flat (§4, §11, §13): recorded in F-6 and open-items as a DOC-SPEC 16 item. MAJOR accepting coverage for blank arms and broken lists and records: `fmt/0021`. MINORs fixed: F-1 says variant lines drop blanks and cites the stmts unit test; F-3, F-14 and the case map name F-23 and spec 005.
- rust-reviewer (review, 559734d): fix-then-ship. MAJOR quadratic `sum_has_fields` per variant: computed once per sum on the frame (20,000 variants: 29.2s to 0.16s, debug); `chains_format_in_linear_size` gains a sum with fields. MINOR variant blank lines: recorded in F-1.
