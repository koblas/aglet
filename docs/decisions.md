# Implementation decisions

Choices the bootstrap compiler made where DOC-SPEC (the "Language
specification" tab of the design brief) is silent or ambiguous. Each one is
pinned by a conformance case. Each is a candidate for DOC-SPEC section 16
("Open items"), and none is agreed until a human accepts it there.

| ID | Topic | Choice | Pinned by |
| --- | --- | --- | --- |
| B-1 | Bootstrap language | Rust, pinned in `devenv.nix` (1.100.1). This settles P-1 / D-12 for the bootstrap | — |
| L-1 | Newlines | The lexer emits every LF as a `newline` token. Section 1 makes a newline whitespace inside `< >`, but the lexer cannot tell a type bracket from a comparison (IMP-2). The parser decides which newlines end a statement | `lex/012-newlines` |
| L-2 | Lexical error codes | Section 14 assigns only E0001, E0002 and E0010 in E0001–E0019. Provisional codes: E0003 unterminated text, E0004 bad escape or bare brace in text, E0005 malformed number, E0006 unknown literal suffix, E0007 unexpected character | `lex/107`–`lex/118` |
| L-3 | Bare `}` in text | Rejected (E0004), with a safe fix to `\}`. Section 1 defines `\}`, and INV-8 allows one way to write each construct | `lex/110-bare-close-brace` |
| L-4 | `1e9` | Rejected (E0005). Section 1 requires digits on both sides of the dot. A safe fix rewrites it as `1.0e9` | `lex/114-exponent-without-dot` |
| L-5 | Exponent spelling | `E` and a `+` sign are accepted by the lexer. Canonical spelling is left to the formatter (E0010) | `lex/005-floats` |
| L-6 | `++` and `--` | E0022. `--` is flagged only when no operand follows, so `a--b` still lexes as `a - -b` | `lex/120-increment`, `lex/013-unary-minus` |
| L-7 | `////` | A comment, not a doc comment. Only exactly three slashes start a doc comment | `lex/011-comments` |
| L-8 | Unterminated text | A newline ends every open text literal, including one inside an interpolation, and the diagnostic is reported once. Known limitation: if the next line starts with a stray `}` or `"`, it can open a second literal and produce a second E0003. The suite does not pin that cascade | `lex/107-unterminated-text`, `lex/108-newline-in-interpolation` |
| L-9 | Non-ASCII identifiers | E0002 with no fix. Section 1's identifier classes are ASCII | `lex/106-non-ascii-identifier` |
| L-10 | E0001 granularity | One diagnostic per cause and file: all tabs together, and all carriage returns together. Its span is the first occurrence, and one safe fix carries every edit. A CRLF file therefore gives one diagnostic, not one per line (spec 14: one per root cause) | `lex/102-crlf`, `lex/123-many-format-issues` |
| C-1 | `tokens.json` format | An array with one object per token: `kind`, `text` (the source slice), `at` (`line:col`, 1-based, columns in scalar values), and `value` only when the cooked value differs from `text` | every `lex/*` case |
| C-2 | Rejecting lex cases | A lex case is rejecting when its directory holds `diagnostics.json`: the full section 14 JSON for each diagnostic, sorted by position | `lex/1xx-*` |
