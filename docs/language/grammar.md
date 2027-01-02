# Grammar

This page gives the lexical rules and the grammar of AGL as
[the specification, sections 1 and 2](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
states them, with lines that `agl` accepts and rejects. It is a reference: the
reason for each form is on the feature page that the section links.

## Notation

A production has the form `Name = expression .` and ends at the full stop.

| Notation | Meaning |
| --- | --- |
| `"fn"` | The token written between the quotes |
| `A B` | `A` followed by `B` |
| `A | B` | `A` or `B` |
| `( A )` | Grouping |
| `[ A ]` | `A` or nothing |
| `{ A }` | `A` zero or more times |
| `Name` | Another production, or one of the token names in [Token names](#token-names). Each use links to its definition |

The grammar is LL with bounded lookahead and has no context-sensitive lexing.

The specification states the lexical rules as tables and prose, not as
productions. This page keeps that form. The syntactic rules are the
specification's productions, unchanged. Where `agl` parses something else
today, a line headed "aglet differs" follows the production.

Each example line ends in `// ok` or `// rejected:` and the name of the
diagnostic. Every line was run through `agl check <file>` on a single file,
which runs the lexer and the parser only:

- `ok` means that neither reports a diagnostic. The checker's rules on names
  and types are not applied, so an `ok` line can use a name that nothing
  declares.
- Layout is not judged. A body is written on one line here, and `agl fmt`
  lays it out over several.
- An example of an item follows a `module app` line. An example of a
  statement, an expression or a pattern sits in a function body.

## Lexical rules

### Source text

Source is UTF-8 with LF line endings and no tabs.

| Form | Written | Meaning |
| --- | --- | --- |
| Line comment | `//` to the end of the line | Ignored |
| Doc comment | `///` to the end of the line | Attaches to the next item. Fenced examples in it run as tests |

<!-- examples: item -->
```text
let limit: Int = 10 // largest batch                 // ok
let limit: Int = 10 /* largest batch */              // rejected: foreign-block-comment
```

Constraints:

- A carriage return or a tab is [`lex-whitespace-forbidden`](../toolchain/diagnostics/lex.md#lex-whitespace-forbidden), with a `safe`
  fix.
- There are no block comments. `agl` reports `/* */` as
  [`foreign-block-comment`](../toolchain/diagnostics/foreign.md#foreign-block-comment).

### Identifiers

| Token class | Form | Used for |
| --- | --- | --- |
| `lower` | `[a-z_][a-z0-9_]*` | Values, functions, fields, labels, modules |
| `Upper` | `[A-Z][A-Za-z0-9]*` | Types, variants, interfaces, type parameters |
| Wildcard | `_` | A pattern that binds nothing |

Reserved words:

```text
module import as pub opaque resource type new interface impl for fn let var
mut take if else match is in while return break continue assert todo
bench requires ensures law
foreign guard select defer true false self Self
```

`result`, `old`, `len`, `matching` and `capability` are keywords only in their
own positions: the first two inside an `ensures` clause, the next two after
the base type of a refinement, the last before `type`. Elsewhere they are ordinary names, so a call to a
`len` method is always legal.

The names after `@` in an [`Attribute`](#g-Attribute) are not reserved:
`budget`, `noalloc` and `deprecated` are ordinary names everywhere else.

<!-- examples: item -->
```text
let order_total: Int = 1                             // ok
let _spare: Int = 1                                  // ok
let orderTotal: Int = 1                              // rejected: lex-identifier-invalid
type Http_Server = { port: Int }                     // rejected: lex-identifier-invalid
let len: Int = 1                                     // ok
let result: Int = 1                                  // ok
let budget: Int = 1                                  // ok
let deprecated: Int = 1                              // ok
let match: Int = 1                                   // rejected: syntax-token-unexpected
```

Constraints:

- An identifier of any other shape is [`lex-identifier-invalid`](../toolchain/diagnostics/lex.md#lex-identifier-invalid).
- A reserved word where a name is expected is [`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected).

### Operators and punctuation

```text
+  -  *  /  %        arithmetic
== != <  <= >  >=    comparison (does not chain)
&& || !              logic
?                    propagate an error or an absent value
=                    binding and assignment (no compound assignment)
..< ..= ..           ranges: end excluded, end included, no upper bound
@                    starts an attribute
-> =>  |  .  ,  :  ;  ( )  [ ]  { }  < >
```

### Newlines

A newline is whitespace in these places:

- between `fn` and the opening brace of its body, in a function declaration
  or a closure. This region also ends at a line that starts with an item or
  statement keyword;
- anywhere inside `( )`, `[ ]` or `< >`.

Anywhere else a newline ends a statement or an item, with two exceptions:

- the last token on the line is an operator, `,`, `=`, `:`, `->`, `=>` or an
  opening bracket;
- the next line starts with `.`, `|` or `else`.

A newline that ends a statement or an item is the token
[`NL`](#token-names) in the grammar. A line that starts with a binary
operator such as `+` does not continue the line before it: `agl` reports
[`syntax-token-unexpected`](../toolchain/diagnostics/syntax.md#syntax-token-unexpected) there. A `;` between two statements on one line
is [`foreign-statement-semicolon`](../toolchain/diagnostics/foreign.md#foreign-statement-semicolon).

### Literals

| Literal | Examples | Rule |
| --- | --- | --- |
| Int | `0`, `42`, `1_000`, `0xFF`, `0b1010` | No leading zeros and no octal. The type comes from context and defaults to `Int` |
| Float | `3.14`, `1.0e9` | Digits on both sides of the dot. `Float32` from context, otherwise `Float` |
| Char | `'a'`, `'\n'`, `'\u{E9}'` | One character or one escape between single quotes: a Unicode scalar value. The type is always `Char` |
| String | `"total"`, `f"total: {n}"` | Plain or interpolated, on one line or as a block |
| Bool | `true`, `false` | |
| Unit | `()` | The one value of the unit type |

There are no unit suffixes and no literal forms beyond this table.

A string literal has four forms:

| | One line | Block |
| --- | --- | --- |
| Constant | `"total"` | `"""` ... `"""` |
| Embeds values | `f"total: {n}"` | `f"""` ... `"""` |

- In a plain literal, braces are ordinary characters.
- In an `f` literal, `{expr}` inserts the value of `expr`. A placeholder is an
  expression on one line that contains no string or character literal and no
  brace. There are no format options inside a placeholder.
- `f` touches the opening quote, and it is the only literal prefix.
- The escapes are the same in every form of string: `\n`, `\t`, `\r`, `\\`,
  `\"`, `\{`, `\}` and `\u{HEX}`. A character literal takes `\n`, `\t`, `\r`,
  `\\`, `\'` and `\u{HEX}`: `"`, `{` and `}` stand for themselves there.
- A one-line literal ends on the line where it starts.

A block is the only way to write a string over several lines:

```rust title="AGL"
let help: String = """
    usage: quotes <sku>
      --json    print JSON"""
```

- The opening `"""` or `f"""` ends its line. The content starts on the next
  line.
- The closing `"""` follows the last character of the content, on the same
  line.
- The indentation that the content lines share is removed from every content
  line. Blank lines do not count.
- Lines are joined with `\n`. A string that ends in a line break writes `\n`
  before the closing delimiter.
- A `"` inside a block needs no escape, except right before the closing
  delimiter, where it is written `\"`. In an `f` block a literal brace is
  still written `\{`.

<!-- examples: item -->
```text
let total: Int = 1_000                               // ok
let mask: Int = 0xFF                                 // ok
let bits: Int = 0b1010                               // ok
let total: Int = 007                                 // rejected: lex-number-not-canonical
let mode: Int = 0o17                                 // rejected: lex-number-suffix-invalid
let wait: Int = 800ms                                // rejected: lex-number-suffix-invalid
let ratio: Float = 1.0e9                             // ok
let ratio: Float = 1e9                               // rejected: lex-number-invalid
let nothing: () = ()                                 // ok
let quote: Char = '"'                                // ok
let letter: Char = '\u{E9}'                          // ok
let comma: Char = ', '                               // rejected: lex-single-quote-forbidden
let letter: Char = 'a                                // rejected: lex-char-not-closed
let brace: Char = '\{'                               // rejected: lex-escape-invalid
let pattern: String = "[A-Z]-[0-9]{3}"               // ok
let label: String = f"total: {count}"                // ok
let label: String = f"total"                         // rejected: lex-placeholder-missing
let label: String = f"total: { "n" }"                // rejected: lex-placeholder-invalid
let label: String = "a\qb"                           // rejected: lex-escape-invalid
let label: String = "total                           // rejected: lex-string-not-closed
let label: String = r"total"                         // rejected: lex-literal-prefix-invalid
let help: String = """usage"""                       // rejected: lex-opening-delimiter-misplaced
```

Constraints:

- An Int literal with a leading zero is [`lex-number-not-canonical`](../toolchain/diagnostics/lex.md#lex-number-not-canonical).
- A Float literal without digits on both sides of the dot is
  [`lex-number-invalid`](../toolchain/diagnostics/lex.md#lex-number-invalid).
- A number followed at once by a letter that is not part of its own spelling
  (the `x` or `b` of a prefix, a hex digit, or the `e` of an exponent) is
  [`lex-number-suffix-invalid`](../toolchain/diagnostics/lex.md#lex-number-suffix-invalid).
- A literal outside the range of its type is
  [`type-literal-unrepresentable`](../toolchain/diagnostics/type.md#type-literal-unrepresentable).
- An `f` literal with no placeholder is [`lex-placeholder-missing`](../toolchain/diagnostics/lex.md#lex-placeholder-missing). The
  `safe` fix removes the `f`.
- Single quotes around no character, or more than one, are
  [`lex-single-quote-forbidden`](../toolchain/diagnostics/lex.md#lex-single-quote-forbidden). A `'` with no closing `'` after its
  character is [`lex-char-not-closed`](../toolchain/diagnostics/lex.md#lex-char-not-closed), reported at the opening quote.
- A placeholder that holds a string or character literal, a brace or a line
  break is [`lex-placeholder-invalid`](../toolchain/diagnostics/lex.md#lex-placeholder-invalid).
- A plain literal that contains `{name}`, where `name` is a binding in scope,
  is [`name-plain-placeholder-forbidden`](../toolchain/diagnostics/name.md#name-plain-placeholder-forbidden). The `review` fixes add `f`, or
  escape the brace as `\{`.
- Any other escape is [`lex-escape-invalid`](../toolchain/diagnostics/lex.md#lex-escape-invalid).
- A line break inside a one-line literal is [`lex-string-not-closed`](../toolchain/diagnostics/lex.md#lex-string-not-closed),
  reported at the opening quote.
- Any other letter before a quote is [`lex-literal-prefix-invalid`](../toolchain/diagnostics/lex.md#lex-literal-prefix-invalid).
- Content on the line of an opening `"""` is
  [`lex-opening-delimiter-misplaced`](../toolchain/diagnostics/lex.md#lex-opening-delimiter-misplaced). A closing `"""` on a line of its own
  is [`lex-closing-delimiter-misplaced`](../toolchain/diagnostics/lex.md#lex-closing-delimiter-misplaced).
- Where a rule asks for a plain literal (a `matching` pattern, a foreign
  symbol name, a bench name), an `f` literal is [`syntax-literal-not-plain`](../toolchain/diagnostics/syntax.md#syntax-literal-not-plain).

[Strings](strings.md) and [Numbers](numbers.md) explain these forms.

### Token names

The grammar names these tokens without giving them productions. Each is one
of the lexical forms above.

| Name | Token |
| --- | --- |
| <span id="g-lower">`lower`</span> | An identifier of the `lower` class that is not a reserved word |
| <span id="g-Upper">`Upper`</span> | An identifier of the `Upper` class |
| <span id="g-IntLit">`IntLit`</span> | An Int literal |
| <span id="g-FloatLit">`FloatLit`</span> | A Float literal |
| <span id="g-CharLit">`CharLit`</span> | A character literal |
| <span id="g-StringLit">`StringLit`</span> | A plain string literal, on one line or as a block |
| <span id="g-FStringLit">`FStringLit`</span> | An `f` string literal, on one line or as a block |
| <span id="g-NL">`NL`</span> | A newline that ends a statement or an item, as [Newlines](#newlines) defines |
| <span id="g-DocLine">`DocLine`</span> | One doc comment line, `///` to the end of the line |

## Syntactic rules

Every comma-separated list in the grammar also accepts one trailing comma,
before its closing bracket or before `;`. The formatter writes one on every
list that it breaks over lines.

### Files and items

<pre class="grammar"><code><span id="g-File">File</span>          = <a href="#g-ModuleDecl">ModuleDecl</a> <a href="#g-NL">NL</a> { <a href="#g-ImportDecl">ImportDecl</a> <a href="#g-NL">NL</a> } { <a href="#g-Item">Item</a> <a href="#g-NL">NL</a> } .
<span id="g-ModuleDecl">ModuleDecl</span>    = "module" <a href="#g-ModPath">ModPath</a> .
<span id="g-ImportDecl">ImportDecl</span>    = "import" <a href="#g-ModPath">ModPath</a> [ "as" <a href="#g-lower">lower</a> ] .
<span id="g-ModPath">ModPath</span>       = <a href="#g-lower">lower</a> { "." <a href="#g-lower">lower</a> } .
<span id="g-Item">Item</span>          = { <a href="#g-DocLine">DocLine</a> } ( <a href="#g-TypeDecl">TypeDecl</a> | <a href="#g-InterfaceDecl">InterfaceDecl</a> | <a href="#g-ImplDecl">ImplDecl</a> | <a href="#g-FnDecl">FnDecl</a>
                | <a href="#g-ConstDecl">ConstDecl</a> | <a href="#g-ForeignDecl">ForeignDecl</a> | <a href="#g-CapabilityDecl">CapabilityDecl</a> )
              | <a href="#g-BenchDecl">BenchDecl</a> .
<span id="g-ConstDecl">ConstDecl</span>     = [ "pub" ] "let" [ <a href="#g-Upper">Upper</a> "." ] <a href="#g-lower">lower</a> ":" <a href="#g-Type">Type</a> "=" <a href="#g-Expr">Expr</a> .
<span id="g-ForeignDecl">ForeignDecl</span>   = { <a href="#g-Attribute">Attribute</a> <a href="#g-NL">NL</a> } [ "pub" ] "foreign" "fn" <a href="#g-lower">lower</a> "(" [ <a href="#g-Params">Params</a> ] ")" [ "-&gt;" <a href="#g-Type">Type</a> ] "=" <a href="#g-StringLit">StringLit</a>
              | [ "pub" ] "foreign" "resource" "type" <a href="#g-Upper">Upper</a> "=" <a href="#g-StringLit">StringLit</a> .
<span id="g-BenchDecl">BenchDecl</span>     = { <a href="#g-Attribute">Attribute</a> <a href="#g-NL">NL</a> } "bench" <a href="#g-StringLit">StringLit</a> <a href="#g-Block">Block</a> .
<span id="g-Attribute">Attribute</span>     = "@" <a href="#g-lower">lower</a> [ "(" <a href="#g-AttrArg">AttrArg</a> { "," <a href="#g-AttrArg">AttrArg</a> } [ "," ] ")" ] .
<span id="g-AttrArg">AttrArg</span>       = [ <a href="#g-lower">lower</a> ":" ] <a href="#g-Expr">Expr</a> .</code></pre>

aglet differs: `agl` also parses an attribute written on the line of its
declaration, as the examples below do to stay on one line. `agl fmt` moves
each attribute to a line of its own.

<!-- examples: file -->
```text
module app.billing                                   // ok
module App                                           // rejected: syntax-token-unexpected
let limit: Int = 10                                  // rejected: syntax-module-line-missing
```

<!-- examples: item -->
```text
import std.string                                    // ok
import std.string as text                            // ok
import std.String                                    // rejected: syntax-token-unexpected
let limit: Int = 10                                  // ok
pub let limit: Int = 10                              // ok
let Point.origin: Point = Point(x: 0, y: 0)          // ok
let limit = 10                                       // rejected: syntax-token-unexpected
foreign fn c_abs(native: Foreign, n: Int32) -> Int32 = "abs"   // ok
@trusted_pure foreign fn c_abs(n: Int32) -> Int32 = "abs"   // ok
foreign resource type Handle = "FILE"                // ok
foreign fn c_abs(n: Int32) -> Int32 = f"abs{n}"      // rejected: syntax-literal-not-plain
@budget(allocs: 0) bench "double" { }                // ok
@budget(time: time.ms(5), allocs: 0) bench "double" { }   // ok
bench "double" { }                                   // rejected: call-attribute-arguments-mismatch
bench "double" budget(allocs: 0) { }                 // rejected: syntax-attribute-spelling-stale
@noalloc fn double(n: Int) -> Int { n * 2 }          // ok
@notrap fn half(n: Int) -> Int { n / 2 }             // ok
@deprecated("use twice") fn double(n: Int) -> Int { n * 2 }   // ok
@deprecated("use Money") type Cents = { amount: Int }   // ok
@inline fn double(n: Int) -> Int { n * 2 }           // rejected: name-attribute-unknown
@noalloc type Cents = { amount: Int }                // rejected: syntax-attribute-forbidden
@trusted_pure fn half(n: Int) -> Int { n / 2 }       // rejected: syntax-attribute-forbidden
@deprecated let limit: Int = 10                      // rejected: syntax-attribute-forbidden
@deprecated() fn double(n: Int) -> Int { n * 2 }     // rejected: call-attribute-arguments-mismatch
```

Constraints:

- A file whose first line is not its `module` line is
  [`syntax-module-line-missing`](../toolchain/diagnostics/syntax.md#syntax-module-line-missing).
- A constant with a type's name before the dot, `let Money.zero: Money`, belongs
  to that type. The name takes no type parameters.
- A module constant states its type: `ConstDecl` has no optional `: Type`,
  unlike a `let` statement.
- A `ModPath` segment is a `lower` name, so a module is never named in
  `Upper` form.
- The attributes are a closed list: `@deprecated`, `@noalloc`, `@budget`,
  `@notrap` and `@trusted_pure`. Any other name is
  [`name-attribute-unknown`](../toolchain/diagnostics/name.md#name-attribute-unknown).
- `@deprecated` sits on a function, a method or a type, `@noalloc` and
  `@notrap` on a function or a method, `@budget` on a bench, and
  `@trusted_pure` on a `foreign fn`. Anywhere
  else, or twice on one declaration, an attribute is
  [`syntax-attribute-forbidden`](../toolchain/diagnostics/syntax.md#syntax-attribute-forbidden).
- `@deprecated` takes no arguments or one plain string literal. `@noalloc`,
  `@notrap` and `@trusted_pure` take none. `@budget` takes one or more of `time:`, `allocs:`, `bytes:` and
  `copied:`, and a bench must have one. Empty parentheses, a wrong argument
  and a bench with no `@budget` are
  [`call-attribute-arguments-mismatch`](../toolchain/diagnostics/call.md#call-attribute-arguments-mismatch).
- The earlier spellings, `bench "name" budget(...)` and the `noalloc` and
  `deprecated use path` clauses of a function, are
  [`syntax-attribute-spelling-stale`](../toolchain/diagnostics/syntax.md#syntax-attribute-spelling-stale),
  with a `safe` fix.

[Modules and packages](modules.md) covers files, imports and visibility.
[Functions](functions.md#retiring-a-function) covers attributes, and
[Tests](tests.md#benches) covers benches.

### Type declarations

<pre class="grammar"><code><span id="g-TypeDecl">TypeDecl</span>      = { <a href="#g-Attribute">Attribute</a> <a href="#g-NL">NL</a> } [ "pub" [ "opaque" ] ] [ "resource" ] "type" <a href="#g-Upper">Upper</a> [ <a href="#g-TypeParams">TypeParams</a> ] [ <a href="#g-Requires">Requires</a> ] "=" <a href="#g-TypeDef">TypeDef</a> [ <a href="#g-Invariant">Invariant</a> ] .
<span id="g-CapabilityDecl">CapabilityDecl</span> = { <a href="#g-Attribute">Attribute</a> <a href="#g-NL">NL</a> } [ "pub" ] "capability" "type" <a href="#g-Upper">Upper</a> "=" <a href="#g-RecordDef">RecordDef</a> .
<span id="g-Invariant">Invariant</span>     = "ensures" <a href="#g-Expr">Expr</a> .
<span id="g-Requires">Requires</span>      = "requires" <a href="#g-lower">lower</a> { "|" <a href="#g-lower">lower</a> } .
<span id="g-TypeDef">TypeDef</span>       = <a href="#g-RecordDef">RecordDef</a> | <a href="#g-SumDef">SumDef</a> | "new" <a href="#g-Type">Type</a> | <a href="#g-Type">Type</a> <a href="#g-Refine">Refine</a> .
<span id="g-RecordDef">RecordDef</span>     = "{" <a href="#g-Fields">Fields</a> "}" .
<span id="g-SumDef">SumDef</span>        = [ "|" ] <a href="#g-Variant">Variant</a> "|" <a href="#g-Variant">Variant</a> { "|" <a href="#g-Variant">Variant</a> }
              | "|" <a href="#g-Variant">Variant</a> .
<span id="g-Variant">Variant</span>       = <a href="#g-Upper">Upper</a> [ "(" <a href="#g-Fields">Fields</a> ")" ] .
<span id="g-Fields">Fields</span>        = <a href="#g-Field">Field</a> { "," <a href="#g-Field">Field</a> } [ "," ] .
<span id="g-Field">Field</span>         = <a href="#g-lower">lower</a> ":" <a href="#g-Type">Type</a> .
<span id="g-Refine">Refine</span>        = "in" <a href="#g-Range">Range</a> | "len" <a href="#g-Range">Range</a> | "matching" <a href="#g-StringLit">StringLit</a> .
<span id="g-Range">Range</span>         = [ <a href="#g-Expr">Expr</a> ] ( "..&lt;" | "..=" ) <a href="#g-Expr">Expr</a> | <a href="#g-Expr">Expr</a> ".." .
<span id="g-TypeParams">TypeParams</span>    = "&lt;" <a href="#g-TypeParam">TypeParam</a> { "," <a href="#g-TypeParam">TypeParam</a> } "&gt;" .
<span id="g-TypeParam">TypeParam</span>     = <a href="#g-Upper">Upper</a> [ ":" <a href="#g-Bound">Bound</a> { "+" <a href="#g-Bound">Bound</a> } ] .
<span id="g-Bound">Bound</span>         = <a href="#g-TypePath">TypePath</a> [ <a href="#g-TypeArgs">TypeArgs</a> ] .</code></pre>

<!-- examples: item -->
```text
type Point = { x: Int, y: Int }                      // ok
type Point = {}                                      // rejected: syntax-token-unexpected
type Span = { low: Int, high: Int } ensures low <= high   // ok
type Shape = Circle(radius: Int) | Dot               // ok
type Shape = Circle(Int) | Dot                       // rejected: syntax-token-unexpected
type Marker = | Marker                               // ok
type Marker = Marker                                 // rejected: syntax-type-alias-forbidden
type OrderId = new Int                               // ok
type Percent = Int in 0..=100                        // ok
type Percent = Int in 0..100                         // rejected: syntax-range-end-ambiguous
type Count = Int in 0..                              // ok
type Name = String len 1..=40                        // ok
type Sku = String matching "[A-Z]{3}-[0-9]{4}"       // ok
type Sku = String matching f"[A-Z]{n}"               // rejected: syntax-literal-not-plain
type Pair<A, B> = { first: A, second: B }            // ok
type Sorted<T: Ord + Show> = { items: List<T> }      // ok
pub opaque type Percent = Int in 0..=100             // ok
opaque type Percent = Int in 0..=100                 // rejected: syntax-token-unexpected
resource type Upload requires finish | abort = { id: Int }   // ok
pub capability type JobIo = { files: FsRead, log: Log }      // ok
capability type Empty = {}                           // rejected: syntax-token-unexpected
```

Constraints:

- A record has one field or more, and a variant's fields are named.
- Only a record takes an `ensures` clause, and at most one. It names the
  fields, never `result` or `old(expr)`.
- A sum with one variant is written with its leading `|`. Without it the
  declaration reads as an alias, and there are no aliases:
  [`syntax-type-alias-forbidden`](../toolchain/diagnostics/syntax.md#syntax-type-alias-forbidden).
- A range between two bounds states its end with `..<` or `..=`. A bare `..`
  takes a start and no end; between two bounds it is
  [`syntax-range-end-ambiguous`](../toolchain/diagnostics/syntax.md#syntax-range-end-ambiguous).
- `opaque` follows `pub` only.
- A capability type takes no type parameters and no clause. Its one attribute
  is `@deprecated`, as for any type.

[Types](types.md) covers records, sums, newtypes and refinements.
[Contracts and refinements](contracts.md#a-records-ensures) covers a record's `ensures`.
[Capabilities](capabilities.md#capability-types) covers capability types.
[Ranges](ranges.md) covers the range forms. [Values and resources](resources.md) covers
`resource` and `requires`.

### Types

<pre class="grammar"><code><span id="g-Type">Type</span>          = <a href="#g-FnType">FnType</a> | <a href="#g-UnionType">UnionType</a> .
<span id="g-UnionType">UnionType</span>     = <a href="#g-AtomType">AtomType</a> { "|" <a href="#g-AtomType">AtomType</a> } .
<span id="g-AtomType">AtomType</span>      = <a href="#g-TypePath">TypePath</a> [ <a href="#g-TypeArgs">TypeArgs</a> ] | "(" [ <a href="#g-Type">Type</a> { "," <a href="#g-Type">Type</a> } ] ")" .
<span id="g-TypePath">TypePath</span>      = [ <a href="#g-lower">lower</a> "." ] <a href="#g-Upper">Upper</a> | "Self" .
<span id="g-TypeArgs">TypeArgs</span>      = "&lt;" <a href="#g-Type">Type</a> { "," <a href="#g-Type">Type</a> } "&gt;" .
<span id="g-FnType">FnType</span>        = "fn" "(" [ [ <a href="#g-Mode">Mode</a> ] <a href="#g-Type">Type</a> { "," [ <a href="#g-Mode">Mode</a> ] <a href="#g-Type">Type</a> } ] ")" "-&gt;" <a href="#g-Type">Type</a> .</code></pre>

<!-- examples: item -->
```text
let names: List<String> = []                         // ok
let pair: (Int, String) = (1, "one")                 // ok
let nothing: () = ()                                 // ok
let width: text.Width = todo                         // ok
let parsed: Result<Int, ParseError | Cancelled> = todo   // ok
let step: fn(Int, mut Int) -> Int = todo             // ok
let single: (Int,) = todo                            // rejected: syntax-tuple-element-missing
let names: []String = []                             // rejected: syntax-token-unexpected
```

Constraints:

- A parenthesised type with one element and a trailing comma, such as
  `(Int,)`, is [`syntax-tuple-element-missing`](../toolchain/diagnostics/syntax.md#syntax-tuple-element-missing): a tuple has two or more
  elements. `()` is the unit type.
- `Self` names a type, never a value.
- A `TypePath` has at most one module qualifier, and the qualifier is one
  `lower` name.

[Types](types.md) covers what each type form means.

### Interfaces and implementations

<pre class="grammar"><code><span id="g-InterfaceDecl">InterfaceDecl</span> = [ "pub" ] "interface" <a href="#g-Upper">Upper</a> [ <a href="#g-TypeParams">TypeParams</a> ]
                "{" { ( <a href="#g-FnSig">FnSig</a> | <a href="#g-LawDecl">LawDecl</a> ) <a href="#g-NL">NL</a> } "}" .
<span id="g-FnSig">FnSig</span>         = "fn" <a href="#g-lower">lower</a> "(" [ <a href="#g-Params">Params</a> ] ")" [ "-&gt;" <a href="#g-Type">Type</a> ] .
<span id="g-LawDecl">LawDecl</span>       = "law" <a href="#g-lower">lower</a> "(" <a href="#g-Params">Params</a> ")" <a href="#g-Block">Block</a> .
<span id="g-ImplDecl">ImplDecl</span>      = "impl" [ <a href="#g-TypeParams">TypeParams</a> ] <a href="#g-TypePath">TypePath</a> [ <a href="#g-TypeArgs">TypeArgs</a> ] "for" <a href="#g-Type">Type</a> .</code></pre>

<!-- examples: item -->
```text
interface Area { fn area(self) -> Int }              // ok
interface area { fn area(self) -> Int }              // rejected: syntax-token-unexpected
impl Show for Point                                  // ok
impl<T: Show> Show for Pair<T>                       // ok
impl Convert<Int> for Point                          // ok
impl Point                                           // rejected: syntax-impl-block-forbidden
impl Show for Point { fn show(self) -> String { "point" } }   // rejected: syntax-impl-block-forbidden
```

Constraints:

- An interface holds function signatures and laws only. A signature has no
  body, and a law has one.
- An `impl` is one line and names an interface. It holds no functions: a method
  is an `FnDecl` with an `Owner`.

[Interfaces and generics](interfaces.md) covers interfaces, implementations and laws.

### Functions

<pre class="grammar"><code><span id="g-FnDecl">FnDecl</span>        = { <a href="#g-Attribute">Attribute</a> <a href="#g-NL">NL</a> } [ "pub" ] "fn" [ <a href="#g-Owner">Owner</a> "." ] <a href="#g-lower">lower</a> [ <a href="#g-TypeParams">TypeParams</a> ] "(" [ <a href="#g-Params">Params</a> ] ")" [ "-&gt;" <a href="#g-Type">Type</a> ]
                { <a href="#g-Clause">Clause</a> } <a href="#g-Block">Block</a> .
<span id="g-Owner">Owner</span>         = <a href="#g-Upper">Upper</a> [ <a href="#g-TypeParams">TypeParams</a> ] .
<span id="g-Params">Params</span>        = <a href="#g-Positional">Positional</a> [ ";" <a href="#g-Labeled">Labeled</a> ] | ";" <a href="#g-Labeled">Labeled</a> .
<span id="g-Positional">Positional</span>    = <a href="#g-Param">Param</a> { "," <a href="#g-Param">Param</a> } .
<span id="g-Labeled">Labeled</span>       = <a href="#g-Param">Param</a> { "," <a href="#g-Param">Param</a> } [ "," ] .
<span id="g-Param">Param</span>         = [ <a href="#g-Mode">Mode</a> ] "self" | <a href="#g-lower">lower</a> ":" [ <a href="#g-Mode">Mode</a> ] <a href="#g-Type">Type</a> .
<span id="g-Mode">Mode</span>          = "mut" | "take" .
<span id="g-Clause">Clause</span>        = "requires" <a href="#g-Expr">Expr</a> | "ensures" <a href="#g-Expr">Expr</a> .</code></pre>

<!-- examples: item -->
```text
fn double(n: Int) -> Int { n * 2 }                   // ok
fn clamp(n: Int; low: Int, high: Int) -> Int { n }   // ok
fn between(; low: Int, high: Int) -> Int { low }     // ok
fn Point.left(self) -> Int { self.x - 1 }            // ok
fn Pair<T: Show>.show(self) -> String { "pair" }     // ok
fn point.left(self) -> Int { 1 }                     // rejected: syntax-token-unexpected
fn bump(count: mut Int) { count = count + 1 }        // ok
fn largest<T: Ord>(a: T, b: T) -> T { a }            // ok
fn half(n: Int) -> Int requires n % 2 == 0 ensures result * 2 == n { n / 2 }   // ok
fn Double(n: Int) -> Int { n * 2 }                   // rejected: syntax-token-unexpected
fn double(n Int) -> Int { n * 2 }                    // rejected: syntax-token-unexpected
fn double(n: Int): Int { n * 2 }                     // rejected: syntax-token-unexpected
fn double(n: Int) -> Int noalloc { n * 2 }           // rejected: syntax-attribute-spelling-stale
fn double(n: Int) -> Int deprecated use twice { n * 2 }   // rejected: syntax-attribute-spelling-stale
```

Constraints:

- Parameters before `;` are positional at a call, and parameters after it are
  labelled.
- An `Owner` is the type that a method or an associated function belongs to. Its
  `TypeParams` are the type's parameters, and those after the function's name
  are its own.
- A `Mode` comes before `self`, and before the type of any other parameter.
- `result` and `old(expr)` are expressions only inside `ensures`.

[Functions](functions.md) covers parameters, labels, modes and methods.
[Contracts and refinements](contracts.md) covers `requires` and `ensures`.

### Statements

<pre class="grammar"><code><span id="g-Block">Block</span>         = "{" { <a href="#g-Stmt">Stmt</a> <a href="#g-NL">NL</a> } [ <a href="#g-Expr">Expr</a> ] "}" .
<span id="g-Stmt">Stmt</span>          = "let" <a href="#g-Pattern">Pattern</a> [ ":" <a href="#g-Type">Type</a> ] "=" <a href="#g-Expr">Expr</a>
              | "var" <a href="#g-lower">lower</a> [ ":" <a href="#g-Type">Type</a> ] "=" <a href="#g-Expr">Expr</a>
              | <a href="#g-Place">Place</a> "=" <a href="#g-Expr">Expr</a>
              | [ <a href="#g-Label">Label</a> ] "for" <a href="#g-Pattern">Pattern</a> "in" <a href="#g-Expr">Expr</a> [ ( "..&lt;" | "..=" ) <a href="#g-Expr">Expr</a> ] <a href="#g-Block">Block</a>
              | [ <a href="#g-Label">Label</a> ] "for" <a href="#g-Block">Block</a>
              | [ <a href="#g-Label">Label</a> ] "while" <a href="#g-Expr">Expr</a> <a href="#g-Block">Block</a>
              | [ <a href="#g-Label">Label</a> ] "while" "let" <a href="#g-Pattern">Pattern</a> "=" <a href="#g-Expr">Expr</a> <a href="#g-Block">Block</a>
              | "guard" "let" <a href="#g-Pattern">Pattern</a> "=" <a href="#g-Expr">Expr</a> "else" [ <a href="#g-lower">lower</a> | "_" ] <a href="#g-Block">Block</a>
              | "return" [ <a href="#g-Expr">Expr</a> ] | "break" [ <a href="#g-lower">lower</a> ] | "continue" [ <a href="#g-lower">lower</a> ]
              | "assert" <a href="#g-Expr">Expr</a> "," ( <a href="#g-StringLit">StringLit</a> | <a href="#g-FStringLit">FStringLit</a> )
              | "defer" <a href="#g-Expr">Expr</a>
              | <a href="#g-Expr">Expr</a> .
<span id="g-Place">Place</span>         = ( <a href="#g-lower">lower</a> | "self" ) { "." <a href="#g-lower">lower</a> } .
<span id="g-Label">Label</span>         = <a href="#g-lower">lower</a> ":" .</code></pre>

<!-- examples: stmt -->
```text
let total = n + 1                                    // ok
let total: Int = n + 1                               // ok
let (low, high) = pair                               // ok
var count = 0                                        // ok
var (low, high) = pair                               // rejected: syntax-token-unexpected
let mut count = 0                                    // rejected: foreign-let-mut
count = count + 1                                    // ok
point.x = 3                                          // ok
count += 1                                           // rejected: foreign-compound-assignment
xs[0] = 1                                            // rejected: foreign-bracket-index
for x in xs { total = total + x }                    // ok
for i in 0..<n { total = total + i }                 // ok
for i in 0..n { total = total + i }                  // rejected: syntax-range-end-ambiguous
for { break }                                        // ok
loop { break }                                       // rejected: foreign-endless-loop
while count > 0 { count = count - 1 }                // ok
while let Some(word) = inbox.next() { count = count + 1 }   // ok
outer: for x in xs { for y in xs { continue outer } }   // ok
outer: for x in xs { break outer }                   // rejected: syntax-loop-label-unused
for x in xs { break outer }                          // rejected: syntax-jump-label-unknown
break                                                // rejected: syntax-enclosing-loop-missing
guard let Some(text) = name else { return 0 }        // ok
guard let Ok(value) = parsed else problem { return 0 }   // ok
guard let Some(text) = name else problem { return 0 }   // rejected: syntax-guard-error-forbidden
assert n >= 0, "n is not negative"                   // ok
assert n >= 0                                        // rejected: syntax-token-unexpected
defer writer.finish()                                // ok
let total = n + 1; return total                      // rejected: foreign-statement-semicolon
```

Constraints:

- `var` binds one name. Only `let` takes a pattern.
- A `Place` is a name or `self`, followed by field names. There is no index
  assignment and no compound assignment.
- A `for` header takes a range written in place, `a..<b` or `a..=b`, or any
  other expression to iterate.
- A label is written only where a jump needs it. A label that no jump needs
  is [`syntax-loop-label-unused`](../toolchain/diagnostics/syntax.md#syntax-loop-label-unused). A jump to a label that labels no enclosing
  loop is [`syntax-jump-label-unknown`](../toolchain/diagnostics/syntax.md#syntax-jump-label-unknown). A jump that leaves through a `match`
  or a `select`, or that acts on an outer loop, names its loop:
  [`syntax-loop-label-missing`](../toolchain/diagnostics/syntax.md#syntax-loop-label-missing).
- A `break` or `continue` outside a loop is
  [`syntax-enclosing-loop-missing`](../toolchain/diagnostics/syntax.md#syntax-enclosing-loop-missing).
- The name after `else` in a `guard let` binds the error of an `Ok` pattern.
  After a `Some` pattern it is [`syntax-guard-error-forbidden`](../toolchain/diagnostics/syntax.md#syntax-guard-error-forbidden).
- `assert` takes a condition and a message.

[Bindings](bindings.md) covers `let`, `var` and assignment.
[Control flow](control-flow.md) covers loops, labels and `guard let`.
[Values and resources](resources.md) covers `defer`.

### Expressions

<pre class="grammar"><code><span id="g-Expr">Expr</span>          = <a href="#g-Or">Or</a> .
<span id="g-Or">Or</span>            = <a href="#g-And">And</a> { "||" <a href="#g-And">And</a> } .
<span id="g-And">And</span>           = <a href="#g-Cmp">Cmp</a> { "&amp;&amp;" <a href="#g-Cmp">Cmp</a> } .
<span id="g-Cmp">Cmp</span>           = <a href="#g-Add">Add</a> [ ( "==" | "!=" | "&lt;" | "&lt;=" | "&gt;" | "&gt;=" ) <a href="#g-Add">Add</a> ] .
<span id="g-Add">Add</span>           = <a href="#g-Mul">Mul</a> { ( "+" | "-" ) <a href="#g-Mul">Mul</a> } .
<span id="g-Mul">Mul</span>           = <a href="#g-Unary">Unary</a> { ( "*" | "/" | "%" ) <a href="#g-Unary">Unary</a> } .
<span id="g-Unary">Unary</span>         = [ "-" | "!" ] <a href="#g-Postfix">Postfix</a> .
<span id="g-Postfix">Postfix</span>       = <a href="#g-Primary">Primary</a> { "." ( <a href="#g-lower">lower</a> | <a href="#g-Upper">Upper</a> ) | [ <a href="#g-TypeArgs">TypeArgs</a> ] <a href="#g-Args">Args</a> | "?" } .
<span id="g-Args">Args</span>          = "(" [ <a href="#g-Arg">Arg</a> { "," <a href="#g-Arg">Arg</a> } [ "," ".." <a href="#g-Expr">Expr</a> ] [ "," ] ] ")" .
<span id="g-Arg">Arg</span>           = [ <a href="#g-lower">lower</a> ":" ] [ <a href="#g-Mode">Mode</a> ] <a href="#g-Expr">Expr</a> .
<span id="g-Primary">Primary</span>       = <a href="#g-IntLit">IntLit</a> | <a href="#g-FloatLit">FloatLit</a> | <a href="#g-CharLit">CharLit</a> | <a href="#g-StringLit">StringLit</a> | <a href="#g-FStringLit">FStringLit</a> | "true" | "false"
              | <a href="#g-lower">lower</a> | <a href="#g-Upper">Upper</a> | "self" | "todo"
              | "(" ")" | "(" <a href="#g-Expr">Expr</a> ")"
              | "(" <a href="#g-Expr">Expr</a> "," <a href="#g-Expr">Expr</a> { "," <a href="#g-Expr">Expr</a> } [ "," ] ")"
              | "[" [ <a href="#g-Expr">Expr</a> { "," <a href="#g-Expr">Expr</a> } [ "," ] ] "]"
              | <a href="#g-If">If</a> | <a href="#g-Match">Match</a> | <a href="#g-Select">Select</a> | <a href="#g-Lambda">Lambda</a> .
<span id="g-If">If</span>            = "if" <a href="#g-Expr">Expr</a> <a href="#g-Block">Block</a> [ "else" ( <a href="#g-If">If</a> | <a href="#g-Block">Block</a> ) ] .
<span id="g-Match">Match</span>         = "match" <a href="#g-Expr">Expr</a> "{" { <a href="#g-Pattern">Pattern</a> "=&gt;" ( <a href="#g-Expr">Expr</a> | <a href="#g-Block">Block</a> | <a href="#g-Jump">Jump</a> ) "," } "}" .
<span id="g-Select">Select</span>        = "select" "{" { <a href="#g-SelArm">SelArm</a> "," } "}" .
<span id="g-SelArm">SelArm</span>        = ( <a href="#g-lower">lower</a> | "_" ) "=" <a href="#g-Postfix">Postfix</a> [ "if" <a href="#g-Expr">Expr</a> ] "=&gt;" ( <a href="#g-Expr">Expr</a> | <a href="#g-Block">Block</a> | <a href="#g-Jump">Jump</a> )
              | "else" "=&gt;" ( <a href="#g-Expr">Expr</a> | <a href="#g-Block">Block</a> | <a href="#g-Jump">Jump</a> ) .
<span id="g-Lambda">Lambda</span>        = "fn" "(" [ <a href="#g-LamParam">LamParam</a> { "," <a href="#g-LamParam">LamParam</a> } ] ")" [ "-&gt;" <a href="#g-Type">Type</a> ] <a href="#g-Block">Block</a> .
<span id="g-LamParam">LamParam</span>      = [ <a href="#g-Mode">Mode</a> ] <a href="#g-lower">lower</a> [ ":" <a href="#g-Type">Type</a> ]
              | "(" <a href="#g-Pattern">Pattern</a> "," <a href="#g-Pattern">Pattern</a> { "," <a href="#g-Pattern">Pattern</a> } ")" .
<span id="g-Jump">Jump</span>          = "return" [ <a href="#g-Expr">Expr</a> ] | "break" [ <a href="#g-lower">lower</a> ] | "continue" [ <a href="#g-lower">lower</a> ] .</code></pre>

<!-- examples: stmt -->
```text
let inside = n > 0 && n < 10 || n == 42              // ok
let inside = 0 < n < 10                              // rejected: syntax-comparison-chain-forbidden
let negative = -n                                    // ok
let positive = - -n                                  // rejected: syntax-token-unexpected
let size = if n < 10 { "small" } else { "large" }    // ok
let size = n < 10 ? "small" : "large"                // rejected: foreign-ternary-operator
let point = Point(x: 1, y: 2)                        // ok
let point = Point { x: 1, y: 2 }                     // rejected: syntax-token-unexpected
let moved = Point(y: 5, ..point)                     // ok
let moved = Point(..point, y: 5)                     // rejected: syntax-rest-pattern-misplaced
let both = (n, "n")                                  // ok
let single = (n,)                                    // rejected: syntax-tuple-element-missing
let items = [1, 2, 3,]                               // ok
let first = xs[0]                                    // rejected: foreign-bracket-index
let doubled = xs.map(fn(x) { x * 2 })                // ok
let doubled = xs.map(|x| x * 2)                      // rejected: foreign-arrow-lambda
let add = fn(a: Int, b: Int) -> Int { a + b }        // ok
let parsed = Int.parse("12")?                        // ok
let decoded = json.decode<Order>(body)?              // ok
let area = match shape { Circle(r) => 3 * r * r, Dot => 0, }   // ok
let area = match shape { Circle(r) => 3 * r * r, Dot => 0 }   // rejected: syntax-arm-comma-missing
let later: Int = todo                                // ok
let copy = Self                                      // rejected: syntax-token-unexpected
```

Constraints:

- The binary levels bind in the order of the productions: `||` loosest, then
  `&&`, comparison, `+ -`, and `* / %` tightest.
- A comparison does not chain: `Cmp` takes one operator.
  `agl` reports a second one as [`syntax-comparison-chain-forbidden`](../toolchain/diagnostics/syntax.md#syntax-comparison-chain-forbidden).
- `Unary` takes one prefix.
- After a path, `<` begins type arguments only when the tokens up to the
  matching `>` parse as types and the next token is `(`. Otherwise it is a
  comparison.
- Every `match` arm ends in a comma, the last included:
  [`syntax-arm-comma-missing`](../toolchain/diagnostics/syntax.md#syntax-arm-comma-missing).
- A parenthesised expression with one element and a trailing comma, such as
  `(x,)`, is [`syntax-tuple-element-missing`](../toolchain/diagnostics/syntax.md#syntax-tuple-element-missing).
- `Self` names a type, never a value.
- A record is built by a call with labels, `Point(x: 1, y: 2)`. There is no
  brace form.
- In `Args`, `..` and its `Expr` are the base of a
  [record update](types.md#record-update). The base comes last, after one
  `Arg` or more, and takes no mode. Anywhere else it is
  [`syntax-rest-pattern-misplaced`](../toolchain/diagnostics/syntax.md#syntax-rest-pattern-misplaced).

[Control flow](control-flow.md) covers `if`. [Match and patterns](match.md) covers
`match`. [Closures and iteration](closures.md) covers closures. [Errors and traps](errors.md) covers
`?`. [Concurrency](concurrency.md) covers `select`.

### Patterns

<pre class="grammar"><code><span id="g-Pattern">Pattern</span>       = "_" | <a href="#g-lower">lower</a> | <a href="#g-Literal">Literal</a>
              | [ "-" ] <a href="#g-IntLit">IntLit</a> ( "..&lt;" | "..=" ) [ "-" ] <a href="#g-IntLit">IntLit</a>
              | <a href="#g-CharLit">CharLit</a> ( "..&lt;" | "..=" ) <a href="#g-CharLit">CharLit</a>
              | <a href="#g-PatPath">PatPath</a> [ "(" <a href="#g-SubPats">SubPats</a> ")" ]
              | "(" ")"
              | "(" <a href="#g-Pattern">Pattern</a> "," <a href="#g-Pattern">Pattern</a> { "," <a href="#g-Pattern">Pattern</a> } [ "," ] ")"
              | <a href="#g-lower">lower</a> "is" <a href="#g-Type">Type</a> .
<span id="g-PatPath">PatPath</span>       = [ <a href="#g-lower">lower</a> "." ] <a href="#g-Upper">Upper</a> .
<span id="g-SubPats">SubPats</span>       = <a href="#g-Pattern">Pattern</a>
              | <a href="#g-FieldPat">FieldPat</a> { "," <a href="#g-FieldPat">FieldPat</a> } [ "," ".." ] [ "," ] .
<span id="g-FieldPat">FieldPat</span>      = <a href="#g-lower">lower</a> [ ":" <a href="#g-Pattern">Pattern</a> ] .
<span id="g-Literal">Literal</span>       = [ "-" ] <a href="#g-IntLit">IntLit</a> | <a href="#g-CharLit">CharLit</a> | <a href="#g-StringLit">StringLit</a> | "true" | "false" .</code></pre>

<!-- examples: stmt -->
```text
let grade = match n { 0..<50 => "fail", 50..=100 => "pass", _ => "invalid", }   // ok
let grade = match n { 0..50 => "fail", _ => "invalid", }   // rejected: syntax-range-end-ambiguous
let kind = match c { 'a'..='z' => "letter", '_' => "underscore", _ => "other", }   // ok
let sign = match n { -1 => "minus one", 0 => "zero", other => "other", }   // ok
let width = match shape { Rect(width: w, ..) => w, _ => 0, }   // ok
let radius = match shape { geometry.Circle(r) => r, _ => 0, }   // ok
let sum = match pair { (0, b) => b, (a, b) => a + b, }   // ok
let sum = match pair { (a,) => a, }                  // rejected: syntax-tuple-element-missing
let role = match name { Some("root") => 1, Some(_) => 2, None => 3, }   // ok
let kind = match problem { e is ParseError => 1, _ => 0, }   // ok
let kind = match shape { Circle(r) | Dot => 0, _ => 1, }   // rejected: syntax-token-unexpected
let kind = match n { x if x > 0 => 1, _ => 0, }      // rejected: syntax-token-unexpected
let kind = match ratio { 1.5 => 1, _ => 0, }         // rejected: syntax-token-unexpected
```

Constraints:

- `SubPats` is one positional pattern when the constructor declares one
  field, and field patterns when it declares two or more. A bare `field`
  binds a variable of that name. A field pattern that binds the field's own
  name is written bare, as `total`: the formatter rewrites `total: total` to
  it.
- A range pattern has both bounds, both Int literals or both Char literals,
  and states its end.
- A literal pattern is an Int, a Char, a plain string or a Bool. There is no
  Float pattern.
- There are no alternative patterns joined by `|` and no guards on an arm.
- The pattern `(a,)` is [`syntax-tuple-element-missing`](../toolchain/diagnostics/syntax.md#syntax-tuple-element-missing).

[Match and patterns](match.md) covers patterns and exhaustiveness.

## Look it up

- [The specification, section 1](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76):
  lexical structure. Section 2: the grammar.
- `agl parse <file>` prints the syntax tree of one file, and `agl lex <file>`
  its tokens: [`agl lex` and `agl parse`](../toolchain/lex-parse.md).
- [Diagnostics](../toolchain/diagnostics.md) lists every name on this page.
