# 004: String literals and numbers (spec rev 208)

**Implements:** DOC-SPEC 1 ("Literal" table, "String literals"), 2 (`StringLit`, `FStringLit`, `Refine`, `ForeignDecl`, `TestDecl`, `BenchDecl`, `assert`), 14 (E0001–E0019, E0038 and E0042 rows), 16 items 1 and 20; D-30, D-34. **Pitfalls:** IMP-1, IMP-5, IMP-7. **Status:** built

## Scope

This slice brings the lexer, parser and formatter from DOC-SPEC rev 2 to rev 208 for everything that is a literal.

**Duration literals are gone (D-30).**
- A number followed at once by a letter is **E0003**.
- When an Int literal carries a unit (`ns us ms s min h`, or `m`), a review fix rewrites it, for example `800ms` to `time.ms(800)` (IMP-1). The fix is review because `std.time` may not be imported.
- A Float with a unit, as in `1.5s`, gets no fix, because §13's constructors take `Int`.

**There are four string forms:** `"…"`, `f"…"`, a `"""` block and an `f"""` block.
- Braces are ordinary characters in a plain literal.
- In an `f` literal, `{` opens a placeholder, and `\{` and `\}` escape a brace.
- Escapes are the same in every form.

**Codes from DOC-SPEC.**

| Code | Rule |
| --- | --- |
| E0003 | A letter directly after a number |
| E0004 | Unknown escape |
| E0005 | Line break in a one-line literal, reported at the opening quote |
| E0006 | An `f` literal with no placeholder. The safe fix removes the `f` |
| E0007 | A placeholder that is not a simple expression |
| E0008 | A block line indented less than its closing delimiter |
| E0038 | `"a" + b`: a string literal as an operand of `+`. This is new in the parser |
| E0042 | A foreign interpolation form |

E0042 is detected in two places:
- **Lexer:** a backtick string, `\(` inside a literal, and `${` inside an `f` literal.
- **Parser:** `format !` `(`, and a string literal followed by `%`.

**A prefix other than `f`.** An identifier glued to a `"`, as in `r"…"`, `b"…"` or `F"…"`, is one **E0014** (L-27). `f "x"`, with a space, is a name followed by a literal, and the parser's E0050 message says to remove the space.

**Out of scope.**
- `guard` and `deprecated`, the `()` pattern and dropping `-> ()` are slice 005.
- These need names or types, so they go to the checker slice: E0163 (`{name}` in a plain literal, so plain `"${HOME}"` is accepted for now), E0201, E0910, E0021, E0028 and E0040. L-19 is updated to name that slice instead of "slice 004".

## Design

### Tokens (`token.rs`)

`Duration` and `DurationUnit` are removed. The other literal tokens change as follows:

| Old | New | `tokens.json` name |
| --- | --- | --- |
| `TextStart` | `StrStart(StrForm)`, where `StrForm` is `Plain`, `F`, `Block` or `FBlock` | `string_start`, `fstring_start`, `block_start`, `fblock_start` |
| `TextPart` | `StrPart` | `string_part` |
| `InterpOpen` | `InterpOpen` (unchanged) | `interp_open` |
| `InterpClose` | `InterpClose` (unchanged) | `interp_close` |
| `TextEnd` | `StrEnd` | `string_end` |

- The span of a `StrStart` covers its prefix and its quotes.
- `SyntaxKind::TextLit` becomes `StringLit`, which covers every form.

### Lexer (`lexer.rs`)

The `Mode` stack goes away: a placeholder holds no literal (IMP-7), so literals do not nest. `lex_string` emits every token of one literal.

A new `limit` field bounds `rest()`. Placeholder contents are lexed as code up to `limit`.

**One-line literal.**
- A line break or the end of input before the closing `"` gives one E0005. It spans from the opening quote to the end of the line, and no `StrEnd` is emitted.
- The review fix appends `"`, but only when no placeholder is open. With one open, as in `f"{x"`, there is no fix.

**Placeholder.**
1. Find its end by scanning for the `}` that balances the `{`. Nested `{ }` count toward the balance (so `f"{if a { b } else { c }}"` is one placeholder), and so does a `"`.
2. If the contents hold a `"`, a `{`, a `//`, or nothing but spaces, the lexer reports one E0007 over the whole placeholder. It emits one `Error` token and resumes after the balancing `}`.
3. A line break before the balancing `}` has two outcomes:
   - in a one-line literal, it is E0005, because the literal is broken;
   - in a block, it is E0007, and lexing resumes on the next line.
4. A bare `}` in an `f` literal is E0004, with a safe fix to `\}` (L-3, which now applies only to `f` literals).

**Block.**
1. **Opening line.** Anything but spaces after the opening `"""` is **E0016**.
2. **Closing.** The first `"""` closes the block. A bare `"` is ordinary inside a block. `\"` is still an escape, so `\"""` writes three quotes.
3. **Closing line.** Anything but spaces *before* the closing `"""` on its line is also E0016, with one E0016 per block. Code may follow the closing delimiter on its line, as in `""", y)` or `""".lines()` (L-22).
4. **Unclosed.** If the input ends first, the error is **E0015** at the opening delimiter.
5. **Indent and content.**
   - The indent is the column of the closing `"""`.
   - A line with only spaces, of any width, is blank and becomes empty.
   - Other lines lose that many leading spaces. Trailing spaces are content.
6. **Under-indented lines.** All of them together are one **E0008**, spanned at the first one. Its review fix moves the closing delimiter left to the smallest indentation.
7. **Joining.** Lines are joined with `\n`. The line break before the closing delimiter is not part of the string.
8. **Spans.** A `StrPart` span covers the raw bytes, line breaks and indentation included. Its `value` holds the content. So L-20 still holds, and no `Newline` token appears inside a block (L-1).

**Numbers.** These are the letters that belong to a number's own spelling: the radix markers `x` and `b`, hex digits, and the exponent `e` or `E`. They are not "a letter after a number" (L-25 is a spec defect: read literally, the rule would reject `0xFF` and `1.0e9`).

| Input | Diagnostic |
| --- | --- |
| Any other identifier character right after a number, as in `800ms`, `5kg`, `0o17`, `0X1F` or `0xFFz` | One E0003 and one `Error` token. `0X` keeps L-15's review fix |
| `05min` | E0003 only. The suffix makes the whole literal an error, so its leading zero is not reported as well |
| `1e9` | **E0019** (malformed number), with the safe fix to `1.0e9` (L-4) |
| Leading zeros, misplaced `_`, `0x` with no digits, `0b12` | **E0019** |

**Renumbering.** None of these codes was ever assigned by DOC-SPEC (L-2). New provisional codes are allocated from the top of each range, so the spec owner can keep filling it from the bottom.

| Was | Meaning | Now |
| --- | --- | --- |
| E0003 | Unterminated text | E0005 (one-line) / E0015 (block) |
| E0004 | Bad escape or bare `}` | E0004; `\(` moves to E0042 |
| E0005 | Malformed number | E0019, or E0003 when a letter follows |
| E0006 | Unknown literal suffix | E0003 |
| E0007 | Unexpected characters, BOM, `'…'` | E0018 |
| E0008 | Not UTF-8 | E0017 |
| E0009 | Source too large | E0009 |
| E0042 | Block comment | E0049 |
| new | Misplaced block delimiter | E0016 |
| new | Unknown literal prefix | E0014 |

### Parser

- `text_lit` becomes `string_lit` and accepts every opener.
- **Placeholder contents.** A placeholder must parse as exactly one expression. On any parse error inside it, the diagnostics it raised are dropped and replaced by one E0007 over the placeholder.
- **Plain-only positions.** `plain_text` becomes `plain_string`, used for `matching`, a foreign symbol, a test name, a bench name and a literal pattern. An `f` opener there is E0050 when the literal has a placeholder. Without one, E0006 already covers it.
- **Blocks in plain-only positions.** A plain block is a `StringLit`, so the grammar accepts it in every one of these positions (L-28).
- **`assert`** takes either form.
- **E0038.** A string literal as either operand of a binary `+` gives one E0038 per `+` chain.
- **E0042.** `format` `!` `(`, and a `StringLit` followed by `%`.
- **E0051 suppression (P-12).** E0051 is suppressed for an opener on the same line as an E0005. After an E0015, every E0051 is suppressed, because the rest of the file is the block.

### Formatter

- **Literal text.** Printed as written, with `\u{…}` normalised. Spellings such as `"{"` and `"\{"`, or a `"` and `\"` in a block, are kept as written, under F-8's ruling.
- **Blocks.**
  - Shifted as a unit so the closing `"""` sits four columns right of the indentation of the line that holds the opening delimiter, as in DOC-SPEC 1's examples (F-24, which needs a user ruling because it conflicts with two-space indent).
  - Relative indentation is kept.
  - Block lines are exempt from the 100-column limit.
  - A block forces its enclosing group to break.
  - Code after the closing `"""` continues on that line.
  - In the printer this is `Doc::Block(Vec<String>)`, printed at an absolute indent.

## Errors and recovery

- Each literal gets at most one of E0005, E0015 or E0016.
- E0004, E0007, E0001 and E0042 sites are reported independently.
- E0006 is suppressed only by E0005, E0015 or E0016. So `f"a\q"` gives both E0004 and E0006.
- A literal with no `StrEnd` closes its node quietly.
- An `Error` token in a placeholder becomes an `ErrorExpr` (P-11).
- An unknown prefix (E0014) lexes its literal as plain, with no escape diagnostics, because the writer probably meant a raw string.

## Spec gaps

New rows:

| ID | Gap | Choice |
| --- | --- | --- |
| L-21 | What closes a block | The first `"""`. Write `\"""` for three quotes |
| L-22 | Text beside a block delimiter | Before the closing `"""`, or after the opening one: E0016, once per block. After the closing one: allowed |
| L-23 | Line break inside a placeholder | E0005 in a one-line literal, E0007 in a block |
| L-24 | What makes a placeholder not simple | A `"`, `{` or `//` (lexer), blank contents (lexer), or anything that is not exactly one expression (parser). All are one E0007 over the placeholder, which ends at its balancing `}` |
| L-25 | **Spec defect.** "A number followed at once by a letter is E0003" | Read as excluding a number's own letters (`x`, `b`, hex digits, `e`/`E`). `1e9` is E0019. Open-items row, owner user |
| L-26 | E0042 forms the lexer can see | Backticks on one line, `\(` in any literal, `${` in an `f` literal. Plain `"${x}"` waits for E0163 |
| L-27 | A prefix other than `f` | `r"`, `b"`, `F"` and the like are E0014, and the literal is lexed as plain. `f "x"` is E0050 with a hint |
| L-28 | A block where a plain literal is required | Allowed. The grammar's `StringLit` includes blocks |
| L-29 | Blank block lines and trailing spaces | Any line of only spaces is blank. Trailing spaces are content, and the formatter keeps them |
| F-24 | Block layout | Closing `"""` at line indent + 4, as in DOC-SPEC 1. Open-items row for a user ruling |

Revised rows:
- L-1: no `Newline` token inside a block.
- L-2: the renumbering table above.
- L-3: `}` only in `f` literals.
- L-4: E0019.
- L-8: replaced by E0005, E0015 and L-23.
- L-12: moot, since there are no durations.
- L-15 and L-16: E0019, or E0003 when a letter follows.
- L-17: E0017 and E0018.
- L-18: E0049.
- L-19: the checker slice.
- P-7: `Literal` becomes `["-"] IntLit | StringLit | true | false`. `()` moves to slice 005.
- P-12: E0005 and E0015.
- P-23: `f` in a plain position, now including `matching`.
- P-24: E0050 also covers P-23's `f`.
- F-13: placeholders cannot hold braces, so an `if` or `match` inside one is E0007.

P-20 is **closed**, because rev 208 makes plain literals constant.

## Conformance plan

Existing cases are renamed in place. Those that tested durations now test E0003.

**Lexer cases.**

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `lex/0006-string-forms` | accepts | All four forms; braces plain in `"…"`; plain `"${HOME}"`; `let f = 1` and `f(x)` |
| `lex/0007-number-then-method` | accepts | `5.abs()`, ranges |
| `lex/0008-text-escapes` | accepts | Escapes in each form |
| `lex/0009-placeholders` | accepts | `f"{a.b(c)}"`, `\{` in `f`, `{-x}`, `{a + b}` |
| `lex/0016-block-strings` | accepts | Dedent, blank and wide-blank lines, `"`, `\"""`, `""""""`-style empty block, `f` block with `\"""`, code after the closing delimiter |
| `lex/1007`, `108`, `144` | rejects E0005 | Plain, placeholder open, `f`; at end of input |
| `lex/1009`, `lex/1051` | rejects E0004 | One-line, block and `f` block |
| `lex/1010` | rejects E0004 | Bare `}` in `f`; accepted in plain |
| `lex/1015`, `116`, `133`, `142` | rejects E0003 | `800ms` fix, `5m`, `1.5ms` no fix, `0xFFz`, `05min` alone |
| `lex/1038` | rejects E0007 | String, braces, `if` with braces, `{}`, `//` |
| `lex/1045` | rejects E0006 | Safe fix removes `f`; `f"a\q"` gives E0004 + E0006 |
| `lex/1046` | rejects E0008 | Review fix |
| `lex/1047` | rejects E0016 | Text after the opening, before the closing |
| `lex/1048` | rejects E0015 | |
| `lex/1049` | rejects E0042 | Backticks, `\(`, `${` in `f` |
| `lex/1050` | rejects E0007 | Line break in an `f` block placeholder |
| `lex/1052` | rejects E0014 | `r"\d+"`, `b"x"`, `F"x"` |
| `lex/1053` | rejects E0001 then E0008 | A tab indenting block content |
| existing E0005–E0008 and E0042 cases | rejects | Now E0019, E0018, E0017, E0049 |

**Parser and formatter cases.**

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/1048-interpolation-in-fixed-text` | rejects E0050 | `f` with a placeholder in `matching`, test, bench, foreign and pattern positions |
| `parse/0037-interpolated-assert-message` | accepts | `assert x > 0, f"x is {x}"` |
| `parse/1049`, `parse/1060-placeholder-parse-error` | rejects E0007 | `f"{a b}"`, `f"{a +}"` |
| `parse/1061-string-idioms` | rejects E0038, E0042 | `"a" + b`, `format!("{}", x)`, `"%d" % n`, `f "x"` (E0050) |
| `parse/0038-block-strings` | accepts | `g("""…""", y)`, `""".lines()`, a block as a test name |
| `parse/1062-unclosed-block-in-fn` | rejects E0015 only | No E0051 |
| `fmt/0022-block-strings` | accepts | Indent + 4, nested and in a call; `f` kept; trailing spaces kept |
| `fmt/1042-block-shift` | rejects E0010 | Block at the wrong indent |
| `parse/1063-f-prefix-in-plain-position`, `parse/1064-f-without-placeholder` | rejects E0006 | E0006 alone in a plain position; the harness applies the safe fix |

**Corpus.** Every literal for which the pre-change `agl lex` (saved as `$TMPDIR/agl-old`) emits `InterpOpen` gets an `f`, across `examples`, `parse`, `fmt` and `docs`. This happens in the slice's own commit. `spec-examples` is re-extracted from rev 208 instead.

## Review

- spec-reviewer (design): fix-then-ship. 9 MAJORs, all folded into this note before code.
- spec-reviewer (review, ce42fb9): fix-then-ship. 2 MAJORs fixed in the fix pass: reserved words glued to a quote (`if"a"`) are no longer E0014 prefixes, and `""""""` is E0016. 5 MINORs fixed:
  - a backtick string over several lines is one E0042;
  - the E0008 span stays on a char boundary;
  - E0005 gives no fix after a lone `\`;
  - `parse/0042` holds the accepting boundaries of E0038 and E0042;
  - `parse/1064` and `parse/1069` apply the E0006 and E0004 safe fixes.
- rust-reviewer (review, ce42fb9): fix-then-ship. No panic or hang across 4,700 fuzzed inputs. 4 MAJORs fixed:
  - block content is lexed with `limit` set to the closing delimiter, so tokens cannot overlap;
  - the placeholder search is bounded to the line, or to 8 lines in a block, which keeps lexing linear;
  - the formatter finds block runs in one pass;
  - a CR before an LF inside a block is reported as E0001.
  2 MINORs fixed: one place decides where a block's content ends, and the parser drops only E0050 and E0051 from inside a placeholder. Regression tests cover the overlap, CRLF and linear-time cases.

## Ruling after review (2026-12-01)

The user ruled on F-24: a block's closing `"""` follows the last character of its content, so a line break before it never reads as part of the string. DOC-SPEC 1 was updated to match (rev 210), and E0008 now names a closing delimiter on a line of its own.

- **Lexer.**
  - The closing delimiter alone on its line is E0008, with a safe fix that joins it onto the last line.
  - The content is stripped of the indentation its lines share.
  - A `"` right before the closing delimiter is written `\"`.
- **Formatter.** Content is placed at the opening line's indent + 4. The closing delimiter stays on the last content line.
- **Records.** L-21, L-22, L-29 and F-24 are updated. Spec example `001` parses again under rev 210.
- rust-reviewer (F-24, d058e66): fix-then-ship. About 5,000 fuzzed inputs (lexer, and fmt run twice) found no panic, hang or token overlap. 1 MAJOR fixed: the join fix is not offered when the last line ends in `"` or a lone `\`, because joining would change what closes the block. A test applies the fix and re-checks the result, pinned in `lex/1046`. MINORs: two stale doc comments fixed. On CRLF input the join leaves the CR to E0001's own fix, which `agl fix` applies alongside it; left as is.
