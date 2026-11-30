# 003: Formatter

**Implements:** DOC-SPEC 14 (Formatter, `agl fmt`, E0010), 15 step 1 ("test that formatting is idempotent"); INV-8. **Pitfalls:** none in DOC-NOTES 8 name the formatter; P-3 (continuation), P-6 (trailing commas), P-17 (paren nodes), L-5, L-13. **Status:** draft

## Scope

- `agl fmt [path…]`: rewrites `.agl` files into canonical form.
- **E0010** "not in canonical form", reported by `agl check`, with a safe fix, so `agl fix` formats. `agl fmt` has no `--check`: `agl check` already answers that question.
- The five DOC-SPEC 14 rules: two-space indent and 100 columns; imports sorted with `std` first; one blank line between items; a list on one line if it fits, else one element per line with a trailing comma; redundant parentheses removed; comments kept in place and never reflowed.
- The layout of every node kind the parser produces, and the literal spellings that L-5 and L-13 left to the formatter.
- Not in scope: `agl fix` itself (slice 004 or later; the E0010 fix is only produced here), formatting files with syntax errors, `api.agli` printing.

## Design

**Principle.** The output depends only on the significant tokens and the comments, plus one bit per comment: whether a newline precedes it (own-line or trailing). Original spacing, indentation, blank lines and line breaks are discarded. Two files with the same tokens and comments format the same (DOC-SPEC 14: "a function of the token stream").

**Pipeline**, in `crates/agl-syntax/src/fmt/`:

1. **Gate.** `parse_file`. If any diagnostic is an `error`, stop: return the diagnostics, produce no text and no E0010. A broken tree is never printed (F-16).
2. **Build** (`build.rs`). Walk the tree with `preorder` (explicit stack) and emit a flat `Vec<Doc>`:
   `Text(Cow<str>)`, `Space`, `Line` (space when flat, newline when broken), `SoftLine` (nothing / newline), `HardLine`, `BlankLine`, `IfBroken(&str)` (the trailing comma), `Group(Open|Close)`, `Indent(Open|Close)`.
   Nesting is by matched open/close markers, never by `Box`, so the IR is flat and nothing recurses. Per-kind rules need only a node's direct children (`Tree::children`).
   Paren removal (`parens.rs`) and import sorting (`imports.rs`) are decisions taken at `Enter` of the node, from its kind, its parent's kind and its children.
3. **Measure.** One backward pass with a stack computes, for each `Group(Open)`, its flat width plus the flat width of what follows it up to the next `Line`/`SoftLine`/`HardLine` outside it. A group containing a `HardLine` (a comment, a match body, a multi-statement block) has infinite width.
4. **Print** (`print.rs`). Wadler/Oppen: a group is flat if `column + width <= 100`, else broken; an enclosing broken group does not force its children to break. Columns count scalar values. Lines are never right-trimmed except comment text; the file ends with exactly one LF.
5. **Self-check.** Re-**parse** the output; it must have no error diagnostics. Then compare normalised preorder sequences (`Enter(kind)`, token text, `Leave`) of the input tree and the output tree. Normalising, applied to both: drop every `ParenExpr`/`ParenType` node with its own `(` `)`, drop newline tokens, drop a `,` directly before a closer or before `;`, apply the F-8 spellings, and order `ImportDecl` subtrees by the import key. Comments are compared as a sequence (those attached to imports in import order). Re-lexing would not do: a break placed where P-3 does not continue a line keeps the tokens but splits the statement, and only the tree shows it. On mismatch: no output, one internal error (exit 2). This is what makes the E0010 fix `safe`.

**Layout rules** (each is a decision row, F-*):

| Construct | Flat | Broken |
| --- | --- | --- |
| Comma lists: args, params, type args/params, tuples, list literals, record fields, lambda params, patterns | `(a, b)`, `{ a: T, b: T }` | one element per line, indented, trailing `,` |
| Body of a `fn`, `law`, `test` or `bench` | `{ e }` only when the one statement is an atom: a literal, a name or `todo` (spec 001, 003, 004) | `{`, statements, `}` |
| Small block: a lambda body, an `if`/`else` branch or a match-arm block holding exactly one statement that contains no block (`if`, `match`, lambda, `{`) and no comment | `{ e }` (group; spec 004, 005, 006) | `{`, statement, `}` |
| Any other block (`while`, `for`, multi-statement, nested blocks) | — | always broken, one statement per line, **no blank lines** (F-1) |
| `match` body | — | always broken, one arm per line, each with `,` |
| `if c { a } else { b }` | one line if both blocks qualify and fit | blocks broken, `} else {` / `} else if` |
| Binary chain | `a + b * c` | break after each operator of the outermost operator level, continuation +2 |
| Method chain (≥ 2 `.name(…)` segments) | `x.a().b()`, unless an argument of a segment holds a lambda | receiver and first call stay; each later `.name(…)` on its own line, +2. A chain with a lambda argument is always broken (spec 006) |
| `fn` header | one line through the return type, if it fits | break before `->` (+2), then the parameter list if still too long; `{` goes on its own line at the item's indent (spec 001) |
| Contracts (`requires`, `ensures`) | — | one per line, +2; `{` then on its own line |
| `;` parameter separator | `a: A; b: B` | one parameter per line; the line before the labelled group ends in `;` instead of `,` (a `,` before `;` is dropped, P-6) |
| Sum def | `= | A | B` | one `| Variant` per line, +2 |
| Items | — | one blank line between items, including fn and `test`; doc comments directly above. An own-line comment block between items gets the blank line **before** it and none after, so it attaches to the next item; comments after the last item follow one blank line |
| `impl` / `interface` bodies | — | always broken, one blank line between members; comments between members as between items |
| File | — | `module`, blank, sorted imports (no blanks between), blank, items |

Spacing: binary operators, `->`, `=>`, `=` and `|` take a space each side; `,`, `;` and `:` are followed by one space; nothing inside `()`, `[]`, `<>`; one space inside one-line `{ }`; `?`, `!`, `.` and prefix `-`/`!` attach; `..`/`..=` attach.

**Interpolations** are printed flat with the same spacing rules and never break (a text literal is one line, E0003).

**Comments.** A trailing `//` comment stays after its token on the same line, one space before it, and forces a `HardLine` after it. An own-line comment goes on its own line at the current indent before the token that followed it. Breaks inserted this way are legal: the source had a newline at the same token boundary, and the parser accepted it there (P-3). A group containing a comment is broken. A trailing comma or arm comma (`IfBroken`, or the `,` after a match arm) prints **before** a trailing comment on the same element, never after it: `b, // y`, not `b // y,`. Parens that contain a comment are kept. Comment text is unchanged except trailing spaces (F-11).

**Imports** sort by module path, compared segment by segment in byte order; paths whose first segment is `std` come first. Own-line comments directly above an import travel with it.

**Redundant parentheses** (`ParenExpr`, `ParenType`) are removed when the inner node binds at least as tightly as the slot requires, so that re-parsing gives the same tree without the paren node. They are kept for: a comparison operand of a comparison (E0052); a binary operand of a tighter or non-associative operator; a prefix operand of a prefix operator (`-(-a)` would print `--a`, E0022); a postfix receiver that is not itself postfix-able (`(-1).abs()`); an `if`, `match` or lambda as a binary or postfix operand; a union or fn type inside a union, a fn-type return or type arguments where precedence is unclear; any paren containing a comment. The self-check catches a missed case as an internal error, and the conformance cases pin each kept form.

**API.** `fmt::format(src) -> Result<String, Vec<Diagnostic>>` (Err holds the parse errors or the internal error); `check_file(src) -> Vec<Diagnostic>` in `lib.rs` = parse diagnostics, plus E0010 when there are no errors and `format(src) != src`. `agl check` calls `check_file`; `agl fmt` writes `format`'s output when it differs. The binary stays thin. `spec_examples.rs` keeps calling `parse_file`; formatting of the spec examples is checked by the fmt harness (below).

**Depth.** The builder and printer are iterative, so the parser's limits are the only ones: a test formats 255 nested levels of each production and a 100,000-term `a+a+…` chain in a thread with a 2 MB stack.

## Errors and recovery

- **E0010** (registered, not provisional; DOC-SPEC 14 assigns it). One per file. Span: from the first byte where input and output differ to the end of that line. Fix: `safe`, one edit replacing the smallest differing region (common prefix and suffix trimmed) with the formatted text. Applying it yields the canonical file, so the diagnostic clears.
- A file with syntax errors gets its parse diagnostics only. No E0010, so one root cause gives one diagnostic.
- Internal self-check failure: a diagnostic with no code-registry entry is wrong, so it is reported as an internal error by the binary (exit 2), naming the file. A unit test proves no conformance or spec input trips it.

## Spec gaps

| Id | Question | Choice | Why |
| --- | --- | --- | --- |
| F-1 | Blank lines inside blocks | Dropped; only item and member separators produce blank lines | INV-8 (one canonical form). The lexer's LF tokens would allow keeping one blank line, so this is a choice, not forced: **for the user to rule on** |
| F-2 | Who reports E0010 | `agl check` and `agl fmt --check`, only on error-free files, safe fix | D-04 rejected "an optional formatter"; the fix lets `agl fix` format |
| F-3 | One-line blocks | Item bodies only for an atom; small blocks (lambda, branch, arm) for one block-free statement; others never | The one rule under which spec examples 001–007, 009, 010 and 013–016 are fixed points |
| F-4 | `match` layout | Always broken | Spec examples; arms end in `,` |
| F-5 | Method chains | Flat if it fits and no segment takes a lambda; else receiver plus first call, then one segment per line | Spec example 006 (fits in 100 columns, yet broken) |
| F-17 | `fn` header and contracts | Break before `->` first, `{` on its own line when the header spans lines | Spec example 001 |
| F-18 | `;` separator when broken | Ends the last positional parameter's line; no `,` before it | P-6 accepts `,;`; one spelling |
| F-19 | Trailing comment spacing | One space before `//`; no column alignment | Spec 008, 011 and 012 align by hand at no consistent column |
| F-6 | Sum layout | Flat with leading `|` if it fits, else one variant per line | Spec example 010 |
| F-7 | Long binary expressions | Break after operators of the outermost level | P-3 allows a break only after the operator |
| F-8 | Literal spelling (L-5, L-13) | Exponent `e` lowercase, no `+`; hex digits uppercase; `_` grouping kept as written | One spelling per value where it is cosmetic; grouping carries meaning |
| F-9 | Which parens are redundant | The kept list above | Re-parse must give the same tree |
| F-10 | Import order details | Segment-wise byte order, `std` first, duplicates kept | Checker owns duplicates |
| F-11 | Comment text | Unchanged except trailing spaces | "Never reflowed" |
| F-12 | Lines over 100 columns | Allowed when no break point exists (a long text literal, a long name) | No legal break; not an error |
| F-13 | Interpolations | Flat, formatted with the normal spacing | E0003 forbids a break |
| F-14 | Spec examples | Every example is a fixed point except 001 (a fragment, P-21), 008 (a 103-column line, and aligned comments), 011 and 012 (aligned comments, F-19). `known-defects.json` gains a `fmt` entry for each | The rules above were chosen to fit the spec's own layout |
| F-15 | E0010 position and fix | First differing byte; one minimal safe edit | One diagnostic per file (DOC-SPEC 14) |
| F-16 | Files with syntax errors | Not formatted, no E0010 | One root cause |

## Conformance plan

Layout per DOC-SPEC 15: `conformance/fmt/NNN-name/input.agl, expected.agl`. A `0xx` case is canonical (`expected.agl` equals `input.agl`; `check_file` gives no E0010). A `1xx` case is not: the harness also writes `diagnostics.json` with the single E0010. For every case the harness checks `format(input) == expected`, `format(expected) == expected` (idempotence), that applying the E0010 fix by hand yields `expected`, and the self-check. It also runs idempotence and the self-check over every accepting `parse/` case and every spec example.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| 001-canonical-file | accepts | module, imports, items, spacing |
| 002-one-line-lists, 003-broken-lists | accepts | list rule, trailing comma |
| 004-blocks-and-if, 005-match | accepts | F-3, F-4 |
| 006-chains, 007-sums, 008-binary-break | accepts | F-5, F-6, F-7 |
| 009-comments, 010-long-literal | accepts | F-11, F-12 |
| 011-fn-header-broken, 012-semicolon-params-broken | accepts | F-17, F-18 |
| 013-comments-between-items | accepts | comment-block placement |
| 101-indent-and-spacing | rejects | indent, spacing |
| 102-unsorted-imports, 103-blank-lines-between-items, 104-blank-lines-in-block | rejects | import order, item separation, F-1 |
| 105-list-too-long, 106-list-trailing-comma-flat | rejects | list rule both ways |
| 107-redundant-parens, 108-parens-kept | rejects / accepts (0xx twin) | F-9, each kept form |
| 109-literal-spelling | rejects | F-8 |
| 110-comments-move-with-imports, 111-comment-forces-break | rejects | comments |
| 112-interpolation-spacing | rejects | F-13 |
| 113-syntax-error-not-formatted | rejects (parse error only, no E0010) | F-16 |
| 114-trailing-comma-before-comment | rejects | comma before a trailing comment, in a list and a match |
| 115-chain-with-lambda | rejects | F-5 (fits, still broken) |
| 116-comma-before-semicolon | rejects | F-18 |
| 117-comment-alignment | rejects | F-19 |
| spec examples | fixed points, except F-14's list | F-3, F-5, F-17, the layout table |

## Review
