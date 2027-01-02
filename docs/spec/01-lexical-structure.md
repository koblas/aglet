# 1. Lexical structure

!!! note "Draft 0.1, revision 1020, copied 2 January 2027"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.

Source is UTF-8 with LF line endings and no tabs. A carriage return or a tab is error lex-whitespace-forbidden, with a safe fix.

| Token class | Form | Used for |
| --- | --- | --- |
| `lower` | `[a-z_][a-z0-9_]*` | Values, functions, fields, labels, modules |
| `Upper` | `[A-Z][A-Za-z0-9]*` | Types, variants, interfaces, type parameters |
| Wildcard | `_` | A pattern that binds nothing |
| Line comment | `//` to end of line | Ignored |
| Doc comment | `///` to end of line | Attaches to the next item; fenced examples in it run as tests |

Any other identifier shape is error lex-identifier-invalid. There are no block comments.

Reserved words:

```text
module import as pub opaque resource type new interface impl for fn let var
mut take if else match is in while return break continue assert todo
bench requires ensures law
foreign guard select defer true false self Self
```

`result`, `old`, `len` and `matching` are keywords only in their own positions: the first two inside an ensures clause, the last two after the base type of a refinement. Elsewhere they are ordinary names, so a call to a len method is always legal. `capability` is a keyword only before `type`, at the start of a declaration (section 8).

| Literal | Examples | Rule |
| --- | --- | --- |
| Int | `0`, `42`, `1_000`, `0xFF`, `0b1010` | No leading zeros and no octal. The type comes from context and defaults to Int. A literal outside the range of its type is error type-literal-unrepresentable |
| Float | `3.14`, `1.0e9` | Digits on both sides of the dot. Float32 from context, otherwise Float |
| String | `"total"`, `f"total: {n}"` | Plain or interpolated, on one line or as a block. See "String literals" below |
| Char | `'a'`, `'\n'`, `'\u{E9}'` | One character: a Unicode scalar value. The type is always Char |
| Bool | `true`, `false` |  |
| Unit | `()` | The one value of the unit type (section 4) |

There are no unit suffixes and no literal forms beyond this specificationle. A number followed at once by a letter that is not part of its own spelling (the x or b of a prefix, a hex digit, or the e of an exponent), as in `800ms`, is error lex-number-suffix-invalid. A duration is an ordinary library value, written `time.ms(800)` (section 13).

**String literals.** A string literal answers two separate questions: does it embed values, and is it a block. A reader and the compiler can tell both from the first characters.

|  | One line | Block |
| --- | --- | --- |
| Constant | `"total"` | `"""` ... `"""` |
| Embeds values | `f"total: {n}"` | `f"""` ... `"""` |

A plain literal is a constant.

- Braces are ordinary characters, so `"[A-Z]-[0-9]{3}"` and `"{ \"a\": 1 }"` mean what they say.
- It is built at compile time and never allocates, so it is legal in a `function marked @noalloc`.
- Where a rule asks for a plain literal, an `f` literal is rejected. This covers a `matching` pattern, a foreign symbol name, a bench name, and a SQL statement (type-sql-statement-invalid).

An `f` literal embeds values.

- `{expr}` inserts the value of `expr`, whose type must implement `Show`.
- A placeholder is an expression on one line that contains no string or character literal and no brace (lex-placeholder-invalid). Bind anything larger to a name first.
- There are no format options inside a placeholder. Formatting is a method call on the value.
- `f` must touch the opening quote, and it is the only literal prefix. The language has no raw, byte or other prefixed strings.

Two checks keep each string to one valid spelling.

- An `f` literal with no placeholder is error lex-placeholder-missing. The safe fix removes the `f`.
- A plain literal that contains `{name}`, where `name` is a binding in scope, is error name-plain-placeholder-forbidden. The review fixes are to add `f`, or to escape the brace as `\{`.

Escapes are the same in every form of string: `\n`, `\t`, `\r`, `\\`, `\"`, `\{`, `\}` and `\u{HEX}`. Any other escape is error lex-escape-invalid.

A character literal takes `\n`, `\t`, `\r`, `\\`, `\'` and `\u{HEX}`. One that is not closed after its character is error lex-char-not-closed. Single quotes around no character, or more than one, are error lex-single-quote-forbidden: text is a string, `"ab"`.

A one-line literal ends on the line where it starts. A line break inside one is error lex-string-not-closed, reported at the opening quote, so a missing quote is found where it happens.

A block is the only way to write a string over several lines.

```text
let help = """
    usage: quotes <sku>
      --json    print JSON"""

let body = f"""
    \{"sku": "{sku}", "total": {total}\}"""
```

- The opening `"""` or `f"""` ends its line. The content starts on the next line.
- The closing `"""` follows the last character of the content, on the same line, so the string visibly ends there. A closing delimiter on a line of its own is error lex-closing-delimiter-misplaced: the line break before it would read as part of the string.
- The indentation that the content lines share is removed from every content line. Blank lines do not count.
- Lines are joined with `\n`. A string that ends in a line break writes `\n` before the closing delimiter.
- A `"` inside a block needs no escape, except right before the closing delimiter, where it is written `\"`. In an `f` block a literal brace is still written `\{`.

Every form has type `String`.

Operators and punctuation:

```text
+  -  *  /  %        arithmetic
== != <  <= >  >=    comparison (does not chain)
&& || !              logic
?                    propagate an error or an absent value
=                    binding and assignment (no compound assignment)
..< ..= ..           ranges: end excluded, end included, no upper bound
@                    starts an attribute (section 5)
-> =>  |  .  ,  :  ;  ( )  [ ]  { }  < >
```

**Newlines.** Between `fn` and the opening brace of its body, in a function declaration or a lambda (the forms with a body), and anywhere inside `( )`, `[ ]` or `< >`, a newline is whitespace. The region after the fn keyword also ends at a line that starts with an item or statement keyword. Anywhere else a newline ends a statement or an item, with two exceptions. It does not end one when the last token on the line is an operator, `,`, `=`, `:`, `->`, `=>` or an opening bracket. It does not end one when the next line starts with `.`, `|` or `else`. A bare `..` at the end of a line is not such an operator: the range has no upper bound, so `Int in 0..` takes nothing from the next line. `..<` and `..=` need an upper bound and continue the line.
