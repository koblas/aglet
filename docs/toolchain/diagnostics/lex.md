<!-- Generated from the diagnostic registry by crates/agl-syntax/tests/docs_diagnostics.rs. Do not edit: run UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics -->

# `lex` diagnostics

The `lex` area covers tokens: strings, numbers, identifiers, whitespace, encoding. It has 22 diagnostics. Each entry is the text `agl explain` prints. [Diagnostics](../diagnostics.md) explains names and areas.

## `lex-whitespace-forbidden` { #lex-whitespace-forbidden }

tab or carriage return in source

Source is UTF-8 with LF line endings and no tabs.

**Example.** a file saved with CRLF line endings.

**Fix.** remove each carriage return (a lone one becomes LF). Replace each tab with two spaces, or with `\t` inside text.

**Look it up.** `agl explain lex-whitespace-forbidden`

## `lex-identifier-invalid` { #lex-identifier-invalid }

identifier has the wrong shape

Values, functions, fields, labels and modules are `[a-z_][a-z0-9_]*`. Types, variants, interfaces and type parameters are `[A-Z][A-Za-z0-9]*`. Identifiers are ASCII.

**Example.** `userId` is written `user_id`; `Http_Server` is written `HttpServer`.

**Look it up.** `agl explain lex-identifier-invalid`

## `lex-number-suffix-invalid` { #lex-number-suffix-invalid }

letter directly after a number

A number literal ends at its last digit. A letter glued to it is not a unit or a type marker: there are no unit suffixes, and a duration is a library value. The letters of a number's own spelling (`0x`, `0b`, hex digits, the exponent `e`) are not affected.

**Example.** `800ms` is written `time.ms(800)`; `5kg` needs a type of its own.

**Fix.** for a time unit, call the `std.time` constructor (`time.ns`, `time.us`, `time.ms`, `time.seconds`, `time.minutes`, `time.hours`).

**Look it up.** `agl explain lex-number-suffix-invalid`

## `lex-escape-invalid` { #lex-escape-invalid }

unknown or malformed escape in a string or character literal

Escapes are the same in every string form: `\n \t \r \\ \" \{ \} \u{HEX}`. A character literal takes `\n \t \r \\ \' \u{HEX}`: `"`, `{` and `}` are written as themselves there. A backslash followed by any other character is an error, and so is a `\u` that is not `\u{HEX}` with one to six hex digits naming a Unicode scalar value.

**Example.** `"\q"`, `"\u12"`, or `"\u{D800}"`.

**Fix.** write one of the listed escapes, or `\\` for a literal backslash.

**Look it up.** `agl explain lex-escape-invalid`

## `lex-brace-not-escaped` { #lex-brace-not-escaped }

bare `}` in an `f` literal

In an `f` literal `{` opens a placeholder, so a literal brace is written `\{` or `\}`. A `}` that closes no placeholder is an error.

**Example.** `f"set: }"`.

**Fix.** escape the brace, `f"set: \}"`. The safe fix does so.

**Look it up.** `agl explain lex-brace-not-escaped`

## `lex-string-not-closed` { #lex-string-not-closed }

line break in a one-line string literal

A one-line literal ends on the line where it starts. The diagnostic points at the opening quote, so a missing quote is found where it happens.

**Example.** `let s = "total` with no closing quote.

**Fix.** close the literal on its line, or write a `"""` block for text over several lines.

**Look it up.** `agl explain lex-string-not-closed`

## `lex-placeholder-missing` { #lex-placeholder-missing }

`f` literal with no placeholder

Only an `f` literal embeds values, and one that embeds none has a plain spelling. Each string has one valid spelling.

**Example.** `f"total"` is written `"total"`.

**Fix.** remove the `f` (safe).

**Look it up.** `agl explain lex-placeholder-missing`

## `lex-placeholder-invalid` { #lex-placeholder-invalid }

placeholder is not a simple expression

A placeholder `{expr}` holds one expression on one line, with no string or character literal, no brace and no comment inside. It is not empty, and it is not more than one expression. There are no format options.

**Example.** `f"{m.get("k")}"`, `f"{}"`, `f"{if a { b } else { c }}"`.

**Fix.** bind the value to a name first, then embed the name: `let v = m.get("k")` and `f"{v}"`.

**Look it up.** `agl explain lex-placeholder-invalid`

## `lex-placeholder-not-closed` { #lex-placeholder-not-closed }

placeholder is not closed on its line

A placeholder `{expr}` opens and closes on the same line. In a block string it may not run on across more than a few lines either.

**Example.** `f"total: {n"`.

**Fix.** close the placeholder with `}`, or bind the value to a name first and embed the name.

**Look it up.** `agl explain lex-placeholder-not-closed`

## `lex-closing-delimiter-misplaced` { #lex-closing-delimiter-misplaced }

block closing delimiter not on the last content line

A `"""` block's closing delimiter follows the last character of its content, on the same line, so the string visibly ends there. A closing delimiter on a line of its own would make the line break before it read as part of the string. A string that ends in a line break writes `\n` before the delimiter.

**Example.** a block whose last line is `    """`.

**Fix.** join the delimiter onto the last content line (safe).

**Look it up.** `agl explain lex-closing-delimiter-misplaced`

## `lex-source-oversized` { #lex-source-oversized }

source file is too large

A source file holds at most 4 GiB (2^32 - 1 bytes), so that positions fit in 32 bits.

**Fix.** split the module across several files.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-source-oversized`

## `lex-literal-prefix-invalid` { #lex-literal-prefix-invalid }

unknown string literal prefix

`f` is the only literal prefix, and it must touch the opening quote. There are no raw, byte or other prefixed strings, and no prefixed characters.

**Example.** `r"\d+"`, `b"abc"` or `b'a'`.

**Fix.** write a plain literal and escape what needs escaping (`"\\d+"`), or use `Bytes` functions for bytes. The code point of a character is `Int('a')`.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-literal-prefix-invalid`

## `lex-block-not-closed` { #lex-block-not-closed }

block string is not closed

A `"""` block runs until the next `"""`. The input ended first, so the rest of the file was read as the block.

**Fix.** add the closing `"""` on its own line after the last content line.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-block-not-closed`

## `lex-opening-delimiter-misplaced` { #lex-opening-delimiter-misplaced }

block string's opening delimiter does not end its line

The opening `"""` (or `f"""`) of a block ends its line, and the content starts on the next line. Text after it on the same line is an error.

**Example.** `"""text` followed by more lines.

**Fix.** start the content on the line after the opening delimiter.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-opening-delimiter-misplaced`

## `lex-block-not-multiline` { #lex-block-not-multiline }

block string written on one line

A block always spans lines. A string whose opening and closing `"""` are on the same line is an error; a string on one line is written with single double quotes.

**Example.** `"""one line"""`.

**Fix.** write the string as `"one line"`, or put the content on its own lines between the delimiters.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-block-not-multiline`

## `lex-encoding-invalid` { #lex-encoding-invalid }

source is not valid UTF-8

Source files are UTF-8. The diagnostic points at the first byte that is not.

**Fix.** re-save the file as UTF-8.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-encoding-invalid`

## `lex-character-invalid` { #lex-character-invalid }

characters that do not begin any token

Outside string literals and comments, source uses ASCII identifiers, numbers and the operators of spec section 1. Strings use double quotes. A character that starts none of these is an error, and a run of them is reported once.

**Example.** `let x = 1 @ 2` has `@` where no token can start.

**Fix.** remove the characters, or write them inside a string literal or a comment.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-character-invalid`

## `lex-bom-forbidden` { #lex-bom-forbidden }

byte order mark at the start of the source

A source file is UTF-8 without a byte order mark.

**Example.** a file whose first character is U+FEFF.

**Fix.** remove the mark. The safe fix removes it.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-bom-forbidden`

## `lex-single-quote-forbidden` { #lex-single-quote-forbidden }

single quotes around no character or several

Single quotes hold exactly one character, a `Char`: `'a'`, `'\n'` or `'\u{E9}'`. Text of any other length is a string, and strings use double quotes.

**Example.** `x = 'ab'` is written `x = "ab"`, and `''` is written `""`.

**Fix.** write the text between double quotes. The fix does so, unless the text has an escape that AGL does not have. It is a safe fix, or a review fix when a quote before it on the line is not closed. The character `'` itself is written `'\''`.

**Look it up.** `agl explain lex-single-quote-forbidden`

## `lex-char-not-closed` { #lex-char-not-closed }

character literal is not closed

A `'` starts a character literal: one character or one escape, and then a closing `'` on the same line. The diagnostic points at the opening quote.

**Example.** `let c = 'a`, or `['a, 'b']`, whose second quote starts a literal of its own.

**Fix.** close the literal after its character, as in `'a'`, or write text between double quotes.

**Look it up.** `agl explain lex-char-not-closed`

## `lex-number-invalid` { #lex-number-invalid }

malformed number literal

Int literals have no octal form, and the only radix prefixes are `0x` and `0b`. A prefix is followed by digits of its radix, and a binary literal has only `0` and `1`. Float literals need digits on both sides of the dot, so an exponent follows a fraction.

**Example.** `0x`, `0b12`, or `1e9`.

**Fix.** write digits of the radix after the prefix. `1e9` is written `1.0e9`; the safe fix does so.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-number-invalid`

## `lex-number-not-canonical` { #lex-number-not-canonical }

number literal spelled in a non-canonical way

An Int literal has no leading zeros, and `_` separates digits but cannot lead, trail or double. A literal spelled otherwise is read as written but reported.

**Example.** `0755`, `1__000`, or `1_`.

**Fix.** write the canonical spelling: `755`, `1_000`, `1`. The fix for a stray `_` is safe; dropping a leading zero is a review fix, since `0755` may have been meant as octal, which does not exist.

**Provisional.** The specification has not assigned this name; aglet did. See [Provisional names](../diagnostics.md#provisional-names).

**Look it up.** `agl explain lex-number-not-canonical`
