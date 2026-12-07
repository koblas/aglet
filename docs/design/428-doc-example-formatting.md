# 428: Formatting doc-comment examples, and checking a huge one in linear time

**Implements:** DOC-SPEC (rev 510) 2 (doc comment row: "fenced examples in it run as tests"),
12 ("A fenced example in a `///` comment is compiled as the body of a test function"), 14
(`agl fmt`, E0010; "Formatter": "The canonical form is a function of the token stream, and
formatting twice changes nothing"; "Comments are kept in place and are never reflowed", F-28; ruling #444, in
DOC-SPEC 14 at rev 515). **Issues:** #428 (TS-O3b), #432 (TS-O3c). **Pitfalls:** INV-8.
**Status:** built

Follows `037-doc-examples-and-forall.md` (fence rule TS-18, synthetic units).

## Scope

1. **#428.** `agl fmt` puts every example (TS-18) in canonical form: its body formatted as the
   body of its test function and re-indented under `/// `, its fences spelled `/// ```` ``` ````,
   an unclosed one closed. `agl check` reports a non-canonical example as E0010 like any file,
   with the same safe fix. The typed canonical-form rewrites the checker finds inside an example
   (a literal conversion, `let x = Int32(3)`) are applied by `agl fmt` too.
2. **#432.** Checking a file whose one example is *n* lines long costs O(*n*). Profiling a 40 000
   line example (7.7 s, ~4x per doubling) found two quadratic spots, neither in `add`/`fold` as
   the issue guessed:
   - the parser's `bump_docs` bumps each doc line with `bump_raw`, which re-resolves the cursor
     by scanning every remaining doc line: O(docs²) per documented item, paid twice (the parse
     and the formatter's self-check re-parse);
   - the documented `FnDecl` holds its doc tokens as leading children, so `Env::sig` (via
     `Ast::nodes`/`node_of`, once per call of the function) scans all of them: O(calls × docs).
   It ships with #428 because the coordinator batched both; the parts touch disjoint code.

Out of scope: prose in doc comments, tagged fences (prose, TS-18).

## Design

### Doc examples, one definition (`agl-syntax/src/doc_examples.rs`, new)

Moved from `agl-check/src/doc_examples.rs`, made `pub`, and used by both checker and formatter,
so they cannot disagree on what an example is:

- `fence(rest)`: TS-18, with one change (F-30): trailing whitespace after the backticks is
  ignored, so `/// ``` ` is a bare fence. The formatter trims it (F-11), so before this the
  E0010 fix turned prose into a running example.
- `fences(lines)`: unchanged.
- `doc_groups(parsed) -> Vec<(node, Vec<token>)>`: the `DocComment` tokens of each documented
  node, in preorder (today's first loop of `examples_of`). Grouping is by node, so a `//` line
  between doc lines does not split a comment.
- `example_parses(body) -> bool`: the checker's test that a body stands alone: `parse_stmts`
  has no error, and the body inside the wrapper parses to exactly one wrapper `fn` from its
  opening line to its closing one (today's `shaped`). `agl-check` keeps its own error mapping.

### Formatter (`agl-syntax/src/fmt/examples.rs`, new; `print.rs`, `mod.rs`)

- `print::print` takes the line width; `format_parsed` passes `WIDTH`.
- `format_parsed`, at roots `File` and `Items` only (no nesting), after the whole file's
  self-check passes, re-parses `out` (the self-check's parse is reused) and rewrites each
  example. The outer self-check thus sees doc tokens as printed; each body has its own.
- Per example, from `doc_groups` + `fences`, with `indent` the doc comment's column:
  - **A plain `//` line inside the run** (ruling #444) becomes a body line `/// //…`, so the
    comment is part of the body and is formatted with it.
  - **Left as written** (no E0010): an example whose body fails `example_parses` (the checker
    reports its parse error; one diagnostic per root cause), closed or not (F-28 beats F-29).
  - **Body** = the body lines' text after `///` and one optional space, joined by `\n`.
    The text is read from the source's doc line, paired one for one with the output's, since
    F-11 trims the output's trailing spaces and a block-string line's are part of its value.
  - A blank line inside the run is an empty body line; a `//` line's text starts at its first
    non-space character. One rule (`example_body`) gives the body to checker and formatter alike.
  - **Canonical body** = `fn test_example(t: Test) {\n<body>\n}` after a `module m` line,
    formatted as a `File` at width `WIDTH − (indent + 4) + 2`; the wrapper's header and `}`
    dropped and each line de-indented by 2. A wrapper printed on one line (`fn … { x }`) gives
    the one line `x`. So an example's canonical form is the same lines in a test function
    (a final `return` goes, RT-6), and leading and trailing blank lines go. A body of only
    blank lines is empty.
  - **Re-emit**: `<indent>/// ```` ``` ```` for both fences (an unclosed example gets its
    closing fence after its last body line, F-29), each body line as `<indent>/// <line>`, a
    blank one as `<indent>///`. Prose lines are unchanged. Block-string lines keep F-24's
    layout shifted under `/// `; they and unbreakable atoms may exceed 100 columns.
- `check_file` is unchanged: a non-canonical example gives the file's one E0010 whose safe fix
  is the minimal edit.
- Idempotent: the output's examples are canonical at the same width and indent.

### Typed rewrites (`agl-check/src/doc_examples.rs` `fold`)

`fold` maps a synthetic unit's `rewrites` onto its original with `Lines::span` and appends them,
under the same `faulty` test as its diagnostics: an example of a declaration with errors gives
neither.

### Linear checking (#432)

- **Parser** (`parser/mod.rs` `bump_docs`, `parser/cursor.rs`): `Cursor::skip_raw(i, cont)` sets
  `pos`, `last_continues` and `stuck` without resolving; `bump_docs` uses it for every doc line
  but the last, which uses `bump_raw`. Same end state (resolution depends only on the final
  `pos`, `last_continues` and the regions).
- **Tree** (`tree.rs`): `NodeData` gets a private `lead: u32`, the number of leading children
  that are trivia tokens (`Newline`, `Comment`, `DocComment`), set in `close`; new
  `Tree::children_past_lead(n)`. `agl-check/src/syntax.rs` `Ast::nodes` and `Ast::tokens` read
  from it (they drop those tokens anyway, so nothing they return changes).

## Errors and recovery

No new codes. One E0010 per file for formatting, as today; a typed E0010 per rewrite, as today.
A body that fails to parse keeps only its parse error. A self-check failure inside a body is
`FmtError::Internal`, as for any file. No unchecked indexing.

## Spec gaps

- **F-28** Example bodies are code, not comment text: formatted as the body of the example's
  test function, re-indented under `/// `, at the width left after the indent and `/// `. A `//`
  line inside an example's run becomes `/// //`. Prose, tagged fences and bodies that do not
  parse are left as written. Ruled in #444 (DOC-SPEC 14, rev 515).
- **F-29** One spelling of an example: fences `/// ```` ``` ````, an unclosed example closed.
  `agl fmt` applies the checker's typed rewrites inside examples.
- **F-30** (amends TS-18) A fence's trailing whitespace is ignored when deciding bare vs tagged.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `fmt/0032-doc-example-bodies` | accepts | canonical bodies on a fn and an `impl` member (deeper indent) with a line at 100 columns; a blank `///` inside a body; an empty example; two examples in one comment; a one-atom body; a `/// // comment` body line; a block string in a body; a `text` fence and an unparseable body as written; an example with a `//` line inside, as written |
| `fmt/1057-doc-example-bodies` | rejects (E0010) | bad spacing; extra indent dedented; `///code` gets its space; blank lines at the body's edges dropped; a body of blank lines emptied; a call broken at an `impl` member's width; a final `return` dropped; an unclosed fence closed and formatted; `///```` spelled `/// ```` ``` ````; `/// ``` ` (trailing space) is a bare fence; a tagged fence alone |
| `check/0085-doc-example-canonical` | accepts | canonical examples check clean; a `let x: Int32 = 3` example has no E0010 |
| `check/1268-doc-example-not-canonical` | rejects | one E0010 for a non-canonical body; a typed E0010 (`Int32(3)`) with its fix on the doc line; an unparseable body reports only its parse error; an example of a declaration with errors gives no rewrite |
| `crates/agl/tests/cli.rs` | `agl fmt` on a package | the `Int32(3)` example is rewritten to `let x: Int32 = 3`; a canonical package is unchanged |
| `check/1221-doc-example-type-error` | unchanged | a stray `}` example is left as written (no new E0010) |
| unit tests | work count | resolve steps of parsing 2n doc lines ≤ 2.2 × those of n; `children_past_lead` of a fn with n doc lines has constant length |

## Review

- spec-reviewer (design, 212e4834): fix-then-ship — 1 BLOCKER (unclosed fence) and 7 MAJOR folded
  into this revision; MINOR "split #432" declined (batched by the coordinator, disjoint code);
  ruling #444 opened.
- spec-reviewer (review, f1307a86): fix-then-ship — 2 MAJOR (TS-18/F-29 record; F-28 vs F-29
  precedence) and 1 MINOR (F-30 closing side) fixed in 55683144 and this record; MINOR on
  E0010's insertion span left as `check_file`'s general behaviour.
- rust-reviewer (review, f1307a86): fix-then-ship — 2 MAJOR (block-string trailing spaces; no
  test of the check-side #432 fix) and 2 MINOR (one shape rule; dead branch) fixed in 55683144.
- Ruling #444 (DOC-SPEC 14, rev 515) applied in 55683144: a `//` line inside an example's run
  joins its body as `/// //`.
- Round 2 (55683144): spec-reviewer 1 BLOCKER (a `//` line in an example read differently by
  checker and formatter, so fmt changed a block string's value); rust-reviewer 1 MAJOR (a blank
  line inside an example made fmt non-idempotent). Both fixed in 00f4cce7 by one shared
  body-line rule (`agl_syntax::doc_examples::example_body`), verified on the failing inputs.
