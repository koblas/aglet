# Strings

A string literal says two things in its first characters: whether it embeds
values, and whether it is a block. `"…"` is a constant, `f"…"` embeds values,
and `"""` or `f"""` opens the same two over several lines. There is no other
string form.

## The problem

Most languages have several ways to build one piece of text. Go has `+`,
`fmt.Sprintf` with `%d` verbs and backtick raw strings. Rust has `format!`,
`+` on a `String`, `r"…"` and `b"…"`. JavaScript has two quote characters,
`+`, and template literals with `${…}`. A reader, or a model, picks one from
habit, and a reviewer cannot tell from a quoted string whether its braces are
text or holes.

The second cost is the forgotten prefix. In Python, `"total: {n}"` without the
`f` prints the braces, and the program still runs.

AGL has one spelling for each string. A literal with no placeholder is plain,
a literal with one carries `f`, and the compiler rejects the other two
combinations.

## The four forms

| | One line | Block |
| --- | --- | --- |
| Constant | `"total"` | `"""` … `"""` |
| Embeds values | `f"total: {n}"` | `f"""` … `"""` |

```rust title="AGL"
module app

pub fn receipt(sku: String; count: Int) -> String {
  f"""
      order
        sku:   {sku}
        count: {count}"""
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let pattern = "[A-Z]-[0-9]{3}"
  let usage = """
      usage: quotes <sku>
        --json    print JSON"""
  let sku = "A-042"
  io.console.print(pattern)?
  io.console.print(usage)?
  io.console.print(f"{sku} has {sku.len()} characters")?
  io.console.print(receipt(sku, count: 3))?
  return Ok(())
}
```

```text title="agl run"
[A-Z]-[0-9]{3}
usage: quotes <sku>
  --json    print JSON
A-042 has 5 characters
order
  sku:   A-042
  count: 3
```

Every form has type `String`. In the plain literal `pattern`, the braces of
`{3}` are ordinary characters. In the two blocks, the indentation that the
content lines share is removed, and the deeper lines keep the rest.

## The rules

### A plain literal

A plain literal is a constant. Braces are ordinary characters, so a regular
expression or a line of JSON is written as it reads. The one exception is a
brace pair around a name that is in scope, which the compiler takes for a
forgotten `f`: see `name-plain-placeholder-forbidden` below.

### An `f` literal

`{expr}` inserts the value of `expr`. The rules for a placeholder are narrow
on purpose: a reader sees the whole expression at a glance.

- The type of `expr` implements `Show`. `Int`, `Float`, `Bool`, `Char` and
  `String` do. A `List`, an `Option` or a type declared in the program does not: embed
  `string.debug(value)` from `std.string`, or write a `show` method and an
  `impl Show` line, as [Interfaces and generics](interfaces.md) describes.
- A placeholder is one expression on one line, with no string literal, no
  character literal and no brace inside it. Anything larger is bound to a name
  first.
- A placeholder has no format options. `{count:>5}` is
  `lex-placeholder-invalid`: formatting is a method call on the value.
- `f` touches the opening quote, and it is the only prefix. AGL has no raw
  strings and no byte strings: `r"\d+"` and `b"abc"` are
  `lex-literal-prefix-invalid`.
- A literal brace is written `\{` or `\}`.

### A block

A block is the only way to write a string over several lines. A one-line
literal that reaches the end of its line is `lex-string-not-closed`.

- The opening `"""` or `f"""` ends its line. The content starts on the next
  line.
- The closing `"""` follows the last character of the content, on the same
  line: the string ends where the reader sees it end.
- The indentation that the content lines share is removed from each of them.
  Blank lines do not count towards it.
- Lines are joined with `\n`. A string that ends in a line break writes `\n`
  before the closing delimiter.
- A `"` inside a block needs no escape, except right before the closing
  delimiter. In an `f` block a literal brace is still `\{`.

`agl fmt` sets the content four columns in from the statement that opens the
block, as in the program above.

### Escapes

The escapes are the same in every form of string.

| Escape | Character |
| --- | --- |
| `\n` | Line feed |
| `\t` | Tab |
| `\r` | Carriage return |
| `\\` | Backslash |
| `\"` | Double quote |
| `\{`, `\}` | Brace |
| `\u{HEX}` | The Unicode scalar value with that number, one to six hex digits |

Any other escape is `lex-escape-invalid`. With no raw form, a Windows path or
a regular expression doubles each backslash: `"\\d+"`. That is the cost of
having one string form. A [character literal](#one-character-char) takes
`\n`, `\t`, `\r`, `\\`, `\'` and `\u{HEX}`.

## Working with a `String`

A `String` is immutable Unicode text. It has no `+` and no indexing: text is
built with an `f` literal or `std.string`, and taken apart with methods.

```rust title="AGL"
module app

import std.string

pub fn slug(title: String) -> String {
  let words = title.trim().lower().split(" ")
  return string.join(words, separator: "-")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let title = "  Caf\u{E9} au Lait  "
  let name = slug(title)
  io.console.print(name)?
  io.console.print(f"\{\"slug\": \"{name}\"\}")?
  io.console.print(f"{name.len()} scalar values, {name.to_bytes().len()} bytes")?
  io.console.print(string.debug(name.find("au")))?
  io.console.print(name.slice(from: 0, to: 4))?
  io.console.print(name.replace(from: "-", to: " ").upper())?
  io.console.print(string.debug("a\tb \"c\""))?
  return Ok(())
}
```

```text title="agl run"
café-au-lait
{"slug": "café-au-lait"}
12 scalar values, 13 bytes
Some(5)
café
CAFÉ AU LAIT
"a\tb \"c\""
```

`len()` counts Unicode scalar values, not bytes: `é` is one of the 12 and two
of the 13. `find` and `slice` use the same positions. `string.debug` prints a
value as a literal would write it, which is how an `Option` or a `List` gets
into text.

| Method | Result |
| --- | --- |
| `len()` | The number of scalar values, a `Natural` |
| `is_empty()` | `Bool` |
| `contains(part)`, `starts_with(prefix)`, `ends_with(suffix)` | `Bool` |
| `find(part)` | `Option<Natural>`: the position of the first match |
| `slice(from: a, to: b)` | The text from position `a` up to, not including, `b`. Positions outside the text are clamped |
| `split(separator)`, `lines()` | `List<String>` |
| `trim()`, `upper()`, `lower()` | `String` |
| `replace(from: a, to: b)` | `String` |
| `chars()` | `List<Char>`: the characters |
| `scalars()` | `List<Int>`: the code points, for arithmetic |
| `to_bytes()` | `Bytes`: the UTF-8 encoding |
| `string.join(parts, separator: s)`, `string.concat(parts)` | `String`, from `std.string` |
| `string.from_chars(chars)` | `String` from a `List<Char>`, from `std.string` |
| `string.debug(value)` | `String`: the value in literal syntax, from `std.string` |
| `Int.parse(text)`, `Float.parse(text)` | `Option<Int>`, `Option<Float>` |

`==` compares two strings by their content, and `<` orders them.

## One character: `Char`

A `Char` is one Unicode scalar value, written between single quotes: `'a'`,
`'"'`, `'\n'`, `'\u{E9}'`. It is a type of its own, not a number and not a
short string.

```rust title="AGL"
module app

import std.string

fn kind(c: Char) -> String {
  match c {
    'a'..='z' => "letter",
    '0'..='9' => "digit",
    ' ' => "space",
    _ => "other",
  }
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  for c in ['g', '7', ' ', '\u{E9}'] {
    io.console.print(f"{c} {Int(c)} {kind(c)} {c.is_alphabetic()} {c.upper()}")?
  }
  io.console.print(string.debug(Char.of(233)))?
  io.console.print(string.debug(Char.of(0xD800)))?
  io.console.print(string.debug('7'.to_digit(radix: 10)))?
  return Ok(())
}
```

```text title="agl run"
g 103 letter true G
7 55 digit false 7
  32 space false  
é 233 other true É
Some('é')
None
Some(7)
```

| Form | Result |
| --- | --- |
| `==`, `<`, `'a'..='z'` in a pattern | Compared by code point. There is no arithmetic |
| `Int(c)` | The code point |
| `Char.of(n)` | `Option<Char>`: `None` for a surrogate or a number out of range |
| `is_alphabetic()`, `is_numeric()`, `is_alphanumeric()`, `is_whitespace()`, `is_uppercase()`, `is_lowercase()` | `Bool`, by the Unicode classes |
| `is_ascii_digit()`, `is_ascii_alphabetic()`, `is_ascii_alphanumeric()` | `Bool`, true for ASCII only |
| `to_digit(radix: 10)` | `Option<Natural>`: the value of a digit. `None` also for a radix outside 2 to 36 |
| `upper()`, `lower()` | `String`, because one character can become several |

## Walking text

`for c in text.chars()` visits each character. The other forms fit other
questions:

| Form | Gives | Fits |
| --- | --- | --- |
| `text.chars()` | Each `Char` | Comparing, classifying or matching characters |
| `text.chars().enumerate()` | Each position with its `Char` | The same, where the position is needed for `slice` |
| `text.scalars()` | Each code point, an `Int` | Arithmetic: a hash, a checksum, a cipher |
| `text.slice(from: a, to: b)` | A `String` | A piece whose two positions are known |

```rust title="AGL"
module app

import std.string

// The first letter of each word.
fn initials(name: String) -> String {
  var found: List<Char> = []
  var starts = true
  for c in name.chars() {
    if starts && c.is_alphabetic() {
      found.push(c)
    }
    starts = c.is_whitespace()
  }
  return string.from_chars(found)
}

// The text before the first digit.
fn before_digit(text: String) -> String {
  for (i, c) in text.chars().enumerate() {
    if c.is_ascii_digit() {
      return text.slice(from: 0, to: i)
    }
  }
  return text
}

// A rolling hash: arithmetic on code points.
fn checksum(text: String) -> Int {
  var sum = 0
  for code in text.scalars() {
    sum = (sum * 31 + code) % 1_000_003
  }
  return sum
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let name = "Ada Élodie Lovelace"
  io.console.print(initials(name))?
  io.console.print(before_digit("café42"))?
  io.console.print(f"{checksum(name)}")?
  return Ok(())
}
```

```text title="agl run"
AÉL
café
939529
```

In a program compiled by [`agl build`](../toolchain/build.md),
`for c in text.chars()` and `for (i, c) in text.chars().enumerate()` make no
list: the loop decodes the text as it goes. That holds only for the call
written directly in the `for`. Bound to a name first, as in
`let all = text.chars()`, the call makes the whole list. `@noalloc` refuses
`chars()` in both places, with `contract-allocation-forbidden`.

## What the compiler rejects

### A placeholder in a plain literal

```rust title="AGL, rejected"
module app

pub fn greeting(name: String) -> String { "hello, {name}" }
```

```text title="agl check"
src/main.agl:3:51-3:57: error[name-plain-placeholder-forbidden] `{name}` in a plain literal is two braces and a word, not the value of `name`; a plain literal is a constant
  fix (review): embed the values with an `f` literal
    3:43-3:43 -> "f"
  fix (review): keep the braces as text
    3:51-3:51 -> "\\"
  docs: agl explain name-plain-placeholder-forbidden
```

Both fixes are `review` fixes, because only the author knows which was meant:
add the `f`, or escape the brace to keep it as text. A brace pair around a
word that names nothing in scope, as in `"[0-9]{3}"`, is accepted.

### An `f` literal with no placeholder

```rust title="AGL, rejected"
module app

pub fn greeting() -> String {
  f"hello"
}
```

```text title="agl check"
src/main.agl:4:3-4:11: error[lex-placeholder-missing] `f` literal with no placeholder; a constant is written without the `f`
  fix (safe): remove the `f`
    4:3-4:4 -> ""
  docs: agl explain lex-placeholder-missing
```

`agl fix` removes the `f`.

### A placeholder that holds a string literal

```rust title="AGL, rejected"
module app

pub fn first_name(names: List<String>) -> String {
  f"first: {names.first().or("nobody")}"
}
```

```text title="agl check"
src/main.agl:4:12-4:40: error[lex-placeholder-invalid] a placeholder cannot hold a string literal; bind the value to a name first, and embed the name
  docs: agl explain lex-placeholder-invalid
```

Bind the value to a name on the line before, and embed the name.

### Joining with `+`

```rust title="AGL, rejected"
module app

pub fn greeting(name: String) -> String {
  "hello, " + name
}
```

```text title="agl check"
src/main.agl:4:13-4:14: error[foreign-string-plus] `String` has no `+`: embed values with an `f` literal, as in `f"{a}{b}"`
  docs: agl explain foreign-string-plus
```

Write `f"hello, {name}"`. To join a list of strings, call `string.concat` or
`string.join`.

### A character compared with a number

```rust title="AGL, rejected"
module app

pub fn is_open(c: Char) -> Bool {
  c == 40
}
```

```text title="agl check"
src/main.agl:4:8-4:10: error[type-value-mismatch] expected `Char`, found an integer literal
  fix (review): convert the character with `Int(…)`
    4:3-4:3 -> "Int("
    4:4-4:4 -> ")"
  docs: agl explain type-value-mismatch
```

Write the character, `c == '('`. The `review` fix keeps the number and
compares it with the code point.

### Single quotes around text

```rust title="AGL, rejected"
module app

pub fn greeting() -> String {
  'hello'
}
```

```text title="agl check"
src/main.agl:4:3-4:10: error[lex-single-quote-forbidden] single quotes hold exactly one character; text is a string, written with `"`
  fix (safe): write `"hello"`
    4:3-4:10 -> "\"hello\""
  docs: agl explain lex-single-quote-forbidden
```

`agl fix` writes the double quotes.

### A closing delimiter on its own line

```rust title="AGL, rejected"
module app

pub fn usage() -> String {
  """
      usage: quotes <sku>
  """
}
```

```text title="agl check"
src/main.agl:6:1-6:6: error[lex-closing-delimiter-misplaced] a block's closing `"""` follows the last character of its content, on the same line; a line break before it would read as part of the string
  fix (safe): join the closing `"""` onto the last line
    5:26-6:3 -> ""
  docs: agl explain lex-closing-delimiter-misplaced
```

`agl fix` joins the delimiter onto the last content line. A string that ends
in a line break writes `\n` there instead.

## Coming from another language

| | AGL | Go | Rust | Python |
| --- | --- | --- | --- | --- |
| Constant | `"total"` | `"total"` | `"total"` | `"total"`, `'total'` |
| Embeds values | `f"total: {n}"` | `fmt.Sprintf("total: %d", n)` | `format!("total: {n}")` | `f"total: {n}"` |
| Format options | A method call on the value | `%5d` | `{n:>5}` | `{n:>5}` |
| Several lines | A `"""` block, indentation removed | A backtick string, indentation kept | A `"…"` literal that spans lines | `"""…"""`, indentation kept |
| Raw | None: write `\\` | `` `\d+` `` | `r"\d+"` | `r"\d+"` |
| Bytes | `text.to_bytes()` | `[]byte("abc")` | `b"abc"` | `b"abc"` |
| Join | `f"{a}{b}"`, `string.concat` | `a + b` | `a + &b` | `a + b` |
| Length | `len()`: scalar values | `len(s)`: bytes | `s.len()`: bytes | `len(s)`: code points |
| One character | `'a'`: a `Char` | `'a'`: a `rune`, an integer | `'a'`: a `char` | `'a'`: a string of length 1 |
| Each character | `for c in s.chars()` | `for _, c := range s` | `for c in s.chars()` | `for c in s` |
| Each with its position | `s.chars().enumerate()`: counts characters | `for i, c := range s`: a byte offset | `s.char_indices()`: a byte offset | `enumerate(s)` |
| Code point | `Int(c)` | The `rune` itself | `c as u32` | `ord(c)` |
| The character at a position | `text.slice(from: i, to: i + 1)`: a `String` | `s[i]`: a byte | `s.chars().nth(i)` | `s[i]` |

Backtick strings, `${x}`,
`format!(…)` and `"%d" % n` are `foreign-interpolation-syntax`, and each
diagnostic names the `f` literal. The other borrowed forms are listed in
[Deliberate omissions](omissions.md).

## Look it up

- `agl explain` prints each rule with an example and its fix:
  [`name-plain-placeholder-forbidden`](../toolchain/diagnostics/name.md#name-plain-placeholder-forbidden), [`lex-placeholder-missing`](../toolchain/diagnostics/lex.md#lex-placeholder-missing),
  [`lex-placeholder-invalid`](../toolchain/diagnostics/lex.md#lex-placeholder-invalid), [`lex-placeholder-not-closed`](../toolchain/diagnostics/lex.md#lex-placeholder-not-closed),
  [`lex-brace-not-escaped`](../toolchain/diagnostics/lex.md#lex-brace-not-escaped), [`lex-escape-invalid`](../toolchain/diagnostics/lex.md#lex-escape-invalid), [`lex-string-not-closed`](../toolchain/diagnostics/lex.md#lex-string-not-closed),
  [`lex-literal-prefix-invalid`](../toolchain/diagnostics/lex.md#lex-literal-prefix-invalid), [`lex-single-quote-forbidden`](../toolchain/diagnostics/lex.md#lex-single-quote-forbidden),
  [`lex-char-not-closed`](../toolchain/diagnostics/lex.md#lex-char-not-closed),
  [`syntax-string-prefix-detached`](../toolchain/diagnostics/syntax.md#syntax-string-prefix-detached), [`syntax-literal-not-plain`](../toolchain/diagnostics/syntax.md#syntax-literal-not-plain),
  [`foreign-string-plus`](../toolchain/diagnostics/foreign.md#foreign-string-plus) and [`foreign-interpolation-syntax`](../toolchain/diagnostics/foreign.md#foreign-interpolation-syntax).
- For blocks: [`lex-closing-delimiter-misplaced`](../toolchain/diagnostics/lex.md#lex-closing-delimiter-misplaced),
  [`lex-opening-delimiter-misplaced`](../toolchain/diagnostics/lex.md#lex-opening-delimiter-misplaced), [`lex-block-not-multiline`](../toolchain/diagnostics/lex.md#lex-block-not-multiline) and
  [`lex-block-not-closed`](../toolchain/diagnostics/lex.md#lex-block-not-closed).
- The [specification](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  section 1, defines the literal forms, and section 13 lists the methods of
  `String` and `std.string`.
- [Interfaces and generics](interfaces.md) covers `Show`, which a placeholder needs.
- [Grammar](grammar.md) gives the lexical rules.
- Tour lesson: [Values](../tour/02-values.md).
