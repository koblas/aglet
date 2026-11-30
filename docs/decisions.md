# Implementation decisions

Choices the bootstrap compiler made where DOC-SPEC (the "Language
specification" tab of the design brief) is silent or ambiguous. Each one is
pinned by a conformance case. Each is a candidate for DOC-SPEC section 16
("Open items"), and none is agreed until a human accepts it there.

| ID | Topic | Choice | Pinned by |
| --- | --- | --- | --- |
| B-1 | Bootstrap language | Rust, pinned in `devenv.nix` (1.100.1). This settles P-1 / D-12 for the bootstrap | — |
| L-1 | Newlines | The lexer emits every LF as a `newline` token. Section 1 makes a newline whitespace inside `< >`, but the lexer cannot tell a type bracket from a comparison (IMP-2). The parser decides which newlines end a statement | `lex/012-newlines` |
| L-2 | Lexical error codes | Section 14 assigns only E0001, E0002 and E0010 in E0001–E0019. Provisional codes: E0003 unterminated text or interpolation, E0004 bad escape or bare brace in text, E0005 malformed number, E0006 unknown literal suffix, E0007 unexpected characters, E0008 source not UTF-8, E0009 source over 4 GiB. In the foreign-idiom range: E0042 block comment. E0009 has no conformance case, because one would need a 4 GiB input; the unit test `oversized_source_is_refused` covers it | `lex/107`–`lex/140` |
| L-3 | Bare `}` in text | Rejected (E0004), with a safe fix to `\}`. Section 1 defines `\}`, and INV-8 allows one way to write each construct | `lex/110-bare-close-brace` |
| L-4 | `1e9` | Rejected (E0005). Section 1 requires digits on both sides of the dot. A safe fix rewrites it as `1.0e9` | `lex/114-exponent-without-dot`; with a suffix (`1e9ms`) only E0006 is reported: `lex/142` |
| L-5 | Exponent spelling | `E` and a `+` sign are accepted by the lexer. Canonical spelling is left to the formatter (E0010) | `lex/005-floats` |
| L-6 | `++` and `--` | E0022. `--` is flagged only when no operand follows it, looking past spaces, so `a -- b` and `a--b` lex as `a - -b`. Each message names the operator it replaces | `lex/120-increment`, `lex/015-double-minus-operand` |
| L-7 | `////` | A comment, not a doc comment. Only exactly three slashes start a doc comment | `lex/011-comments` |
| L-8 | Unterminated text | A newline ends every open text literal and interpolation: one E0003 at the innermost open `"` or `{`. Its review fix closes each one, innermost first (`}` per brace depth, then `"`). Known limitation: a stray `}` or `"` on the next line can still open a second literal | `lex/107`, `lex/108`, `lex/138` |
| L-9 | Non-ASCII identifiers | E0002 with no fix. Section 1's identifier classes are ASCII. Combining marks continue an identifier, so a decomposed `é` gives the same single E0002 as a precomposed one | `lex/106`, `lex/126-decomposed-identifier` |
| L-10 | E0001 granularity | One diagnostic per cause and file: all tabs together, and all carriage returns together. Its span is the first occurrence, and one safe fix carries every edit. A CRLF file therefore gives one diagnostic, not one per line (spec 14: one per root cause) | `lex/102-crlf`, `lex/123-many-format-issues` |
| L-11 | Carriage returns | Lines end only at LF, everywhere: in the lexer, in `SourceFile` line numbers, and in comments. A CR before LF gets a safe fix that drops it, and a CR inside text gets a safe fix to `\r`; both share one E0001. A lone CR in code or a comment gets its own E0001 with a review fix to LF, because reading it as an old line ending is a guess: after the fix, text that was inside a comment becomes code | `lex/102`, `lex/103`, `lex/139`, `lex/141` |
| L-12 | Hex and binary durations | `0x10ms` is rejected (E0006). Section 1 says a Duration is "an Int literal" plus a unit; this reads that as a decimal Int, so a duration has one spelling | `lex/133-hex-duration` |
| L-13 | Digit grouping and hex case | `10_00`, `0xff` and `0xFF` are accepted. E0005 covers only `_` that leads, trails or doubles. Group size and hex-digit case are layout, owned by the formatter (E0010) | `lex/014-digit-grouping` |
| L-14 | Lone `&` | E0037 wherever it appears, `a & b` included. There are no bitwise operators, so a lone `&` is always a foreign idiom | `lex/121-reference`, `lex/137-ampersand-bitwise` |
| L-15 | Radix prefixes | `0X`, `0B`, `0o` and `0O` are E0005, not suffixes. `0X`/`0B` get a review fix to lowercase; octal gets none | `lex/132-radix-prefix` |
| L-16 | Leading zeros | E0005 with a review fix, not a safe one: dropping the zero from `0755` guesses whether octal was meant | `lex/112`, `lex/134-octal-looking`, `lex/140-leading-zero-underscore` |
| L-17 | Encoding and odd characters | Not UTF-8: E0008 at the first bad byte, and the file is not lexed. A byte order mark: E0007, with a safe fix to remove it. `'…'` on one line: one E0007 with a review fix to a text literal. Any other run of characters that cannot start a token: one E0007 for the run | `lex/124`, `lex/125`, `lex/128`, `lex/129` |
| L-18 | Block comments | `/* … */` (to `*/` or end of file) is one E0042 error token, with no fix | `lex/127-block-comment` |
| L-19 | Foreign idioms still to come | E0020, E0021, E0023–E0036 and E0038–E0041 need the parser. They are scheduled for the parser slice, whose design note must list them; none is lexical | — |
| L-20 | Lossless tokens | The bytes between tokens are only spaces, tabs and CRs (tabs and CRs are reported). The conformance harness checks this on every input | every `lex/*` case |
| C-1 | `tokens.json` format | An array with one object per token: `kind`, `text` (the source slice), `at` (`line:col`, 1-based, columns in scalar values), and `value` only when the cooked value differs from `text` | every `lex/*` case |
| C-2 | Case kinds | A case whose name starts with `0` accepts: no diagnostics allowed. One starting with `1` rejects: at least one diagnostic, recorded in `diagnostics.json` as the full section 14 JSON, sorted by position. `UPDATE_EXPECT` never flips a case from one kind to the other | every `lex/*` case |
