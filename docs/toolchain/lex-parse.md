# `agl lex` and `agl parse`

`agl lex` prints the token stream of one file, and `agl parse` prints its
syntax tree. Both are debugging aids of aglet, the bootstrap compiler: they
are not in the specification, they read one file and no package, and they
write nothing. They show how a line was read when a diagnostic of the `lex`
or `syntax` area is not clear.

## Synopsis

```text
agl lex [--json] <FILE>
agl parse [--json] <FILE>
```

## `agl lex`

One token per line: its position as `line:col`, its kind, its source text in
quotes, and after `=` the cooked value when that differs from the text.

<!-- agl: new -->
<!-- agl: file src/label.agl -->
```rust title="AGL"
module app

fn label(n: Int) -> String {
  f"n:\t{n}"
}
```

<!-- agl: exit 0 -->
```text title="agl lex src/label.agl"
    1:1 keyword      "module"
    1:8 lower        "app"
   1:11 newline      "\n"
    2:1 newline      "\n"
    3:1 keyword      "fn"
    3:4 lower        "label"
    3:9 punct        "("
   3:10 lower        "n"
   3:11 punct        ":"
   3:13 upper        "Int"
   3:16 punct        ")"
   3:18 punct        "->"
   3:21 upper        "String"
   3:28 punct        "{"
   3:29 newline      "\n"
    4:3 fstring_start "f\""
    4:5 string_part  "n:\\t"  = "n:\t"
    4:9 interp_open  "{"
   4:10 lower        "n"
   4:11 interp_close "}"
   4:12 string_end   "\""
   4:13 newline      "\n"
    5:1 punct        "}"
    5:2 newline      "\n"
    6:1 eof          ""
```

An `f` literal is several tokens: its start, each run of text, each
placeholder's braces with the tokens between them, and its end. The `\t` is
two characters of source and one tab in the value. A line break is a token,
because a line break ends a statement, and the last token is always `eof`.
Comments are tokens too; spaces are not, and the positions account for them.

## `agl parse`

The tree, indented two spaces per level. A node is its kind and the position
where it starts; a token is its kind and its text. The tree is lossless: every
token of the file is in it, in order.

<!-- agl: exit 0 -->
```text title="agl parse src/label.agl"
File @1:1
  ModuleDecl @1:1
    keyword "module"
    ModPath @1:8
      lower "app"
  newline "\n"
  newline "\n"
  FnDecl @3:1
    keyword "fn"
    lower "label"
    ParamList @3:9
      punct "("
      Param @3:10
        lower "n"
        punct ":"
        PathType @3:13
          upper "Int"
      punct ")"
    punct "->"
    PathType @3:21
      upper "String"
    Block @3:28
      punct "{"
      newline "\n"
      ExprStmt @4:3
        StringLit @4:3
          fstring_start "f\""
          string_part "n:\\t"
          Interp @4:9
            interp_open "{"
            NameExpr @4:10
              lower "n"
            interp_close "}"
          string_end "\""
      newline "\n"
      punct "}"
  newline "\n"
```

[Grammar](../language/grammar.md) gives the rules the nodes follow.

## A file with errors

Both commands print what they could read, then the diagnostics. The token
stream or the tree is on standard output and the diagnostics are on standard
error, so the two can be separated. A span the lexer cannot read is one
`error` token, and the parser wraps what it cannot place in an error node and
goes on.

<!-- agl: file src/quote.agl -->
```rust title="AGL, rejected"
module app

fn initial() -> String {
  'ab'
}
```

<!-- agl: exit 1 -->
```text title="agl lex src/quote.agl"
    1:1 keyword      "module"
    1:8 lower        "app"
   1:11 newline      "\n"
    2:1 newline      "\n"
    3:1 keyword      "fn"
    3:4 lower        "initial"
   3:11 punct        "("
   3:12 punct        ")"
   3:14 punct        "->"
   3:17 upper        "String"
   3:24 punct        "{"
   3:25 newline      "\n"
    4:3 error        "'ab'"
    4:7 newline      "\n"
    5:1 punct        "}"
    5:2 newline      "\n"
    6:1 eof          ""
src/quote.agl:4:3-4:7: error[lex-single-quote-forbidden] single quotes hold exactly one character; text is a string, written with `"`
  fix (safe): write `"ab"`
    4:3-4:7 -> "\"ab\""
  docs: agl explain lex-single-quote-forbidden
```

Neither command runs the checks of [`agl check`](check.md) beyond its own
stage: `agl lex` reports `lex` diagnostics only, and `agl parse` reports the
lexer's and the parser's.

## Arguments and flags

| Argument or flag | Of | Does |
| --- | --- | --- |
| `FILE` | Both | The file to read. Required, and one file only: a directory is an error |
| `--json` | Both | Prints the tokens, or the tree, as JSON: [JSON output](json.md#tokens-and-trees) |

## Exit status

| Status | When |
| --- | --- |
| 0 | The file was read with no diagnostic |
| 1 | The file has a diagnostic; the tokens or the tree are still printed |
| 2 | The file could not be read, or the arguments are not valid |

<!-- agl: exit 2 -->
```text title="agl lex src/missing.agl"
agl: src/missing.agl: No such file or directory (os error 2)
```

## With `--json`

`agl --json lex` prints one array on one line. Each token is an object with
`at`, `kind` and `text`, and `value` when the cooked value differs. It is the
array that the lexer's conformance cases record in `tokens.json`.

<!-- agl: file src/one.agl
let n = 1
-->
<!-- agl: exit 0 -->
```text title="agl --json lex src/one.agl"
[{"at":"1:1","kind":"keyword","text":"let"},{"at":"1:5","kind":"lower","text":"n"},{"at":"1:7","kind":"punct","text":"="},{"at":"1:9","kind":"int","text":"1"},{"at":"1:10","kind":"newline","text":"\n"},{"at":"2:1","kind":"eof","text":""}]
```

`agl --json parse` prints the tree as nested arrays over several lines: a node
is an array of its kind and its children, and a token is a string of its kind
and its text.

<!-- agl: exit 1 -->
```text title="agl --json parse src/one.agl"
["File",
  ["ConstDecl",
    "keyword let",
    "lower n",
    "punct =",
    ["Literal", "int 1"]
  ],
  "newline \n"
]
{"code":"syntax-module-line-missing","docs":"agl explain syntax-module-line-missing","fixes":[],"message":"a file starts with its `module` line, before any import or item","related":[],"severity":"error","span":{"end":{"col":4,"line":1},"file":"src/one.agl","start":{"col":1,"line":1}}}
{"code":"syntax-token-unexpected","docs":"agl explain syntax-token-unexpected","fixes":[],"message":"expected `:`, found `=`","related":[],"severity":"error","span":{"end":{"col":8,"line":1},"file":"src/one.agl","start":{"col":7,"line":1}}}
```

`let n = 1` is no whole file, so the tree is followed by diagnostic objects,
one per line, on standard error.

## See also

- [Grammar](../language/grammar.md): the lexical and syntactic rules.
- [`lex` diagnostics](diagnostics/lex.md) and
  [`syntax` diagnostics](diagnostics/syntax.md).
- [Conformance suite](../contributing/conformance.md): the cases that record
  tokens and trees.
