# `agl fmt`

`agl fmt` rewrites `.agl` files into the canonical layout, in place. It works
on files and directories, not on a package: no `agl.toml` is needed. It
changes spacing, line breaks, indentation and the order of imports and
attributes, and drops syntax that says nothing, such as redundant parentheses.
It never changes what the code means, and it prints nothing for a file it
formats.

## Synopsis

```text
agl fmt [--json] [PATHS]...
```

## Formatting a file

The canonical form is a function of the token stream: there are no options, no
configuration file and no line the writer can mark to be left alone. Go's
`gofmt` works the same way, and Rust's `rustfmt` reads a `rustfmt.toml`; AGL
has no such file, so two writers never differ on layout.

```rust title="AGL"
module app

import std.time
import std.string


fn shout(word: String) -> String {
    let parts = [word,
      "!"]
  return string.join(parts, separator: "")
}
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.clock.sleep(time.ms( 0 ))?
  return io.console.print((shout("ready")))
}
```

[`agl check`](check.md) reports the layout as one diagnostic, whose fix is the
whole rewrite:

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:3:12-3:16: error[format-file-not-canonical] not in canonical form; `agl fmt` rewrites the file
  fix (safe): format the file
    3:12-14:42 -> "string\nimport std.time\n\nfn shout(word: String) -> String {\n  let parts = [word, \"!\"]\n  return string.join(parts, separator: \"\")\n}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {\n  io.clock.sleep(time.ms(0))?\n  return io.console.print(shout(\"ready\""
  docs: agl explain format-file-not-canonical
```

`agl fmt` rewrites the file and prints nothing:

<!-- agl: exit 0 -->
```text title="agl fmt"
```

```text title="src/main.agl"
module app

import std.string
import std.time

fn shout(word: String) -> String {
  let parts = [word, "!"]
  return string.join(parts, separator: "")
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.clock.sleep(time.ms(0))?
  return io.console.print(shout("ready"))
}
```

The imports are sorted, the list that fits on one line is on one line, the
indent is two spaces, items are one blank line apart and the doubled
parentheses are gone. A file already in canonical form is not written.
Formatting twice changes nothing.

## Modes

`agl fmt` has one mode: it writes. It has no `--check` flag, no flag that
prints a diff and no reading from standard input.

| To | Run |
| --- | --- |
| Rewrite files | `agl fmt`, or `agl fmt <paths>` |
| Learn whether files are canonical, without writing | [`agl check`](check.md): `format-file-not-canonical`, exit status 1 |
| Rewrite layout and apply the `safe` fixes in one run | [`agl fix`](fix.md): the layout diagnostic carries a `safe` fix |

Only `agl check` reports layout. [`agl test`](test.md) and
[`agl run`](run.md) read a file in any layout and never print a `format`
diagnostic, so a file is expected to be canonical when it is committed, not
while it is being written.

## What it does not change

Six rewrites change the code and not only its layout, so they are fixes:
`format-return-redundant`, `format-conversion-redundant`,
`format-literal-conversion-redundant`, `format-loop-condition-redundant`,
`format-negated-test-redundant` and `format-element-copy-redundant`.
`agl check` reports each, [`agl fix`](fix.md) applies its `safe` fix, and
`agl fmt` leaves the code as written. The last one has a `review` fix where the
rewrite could change what the program does:
[`format-element-copy-redundant`](diagnostics/format.md#format-element-copy-redundant)
says when.
Comments are kept in place and never reflowed.

## A file with syntax errors

A file that does not parse is left as it is. Its diagnostics are printed on
standard error, then a line that says it was not formatted:

<!-- agl: file src/broken.agl -->
```rust title="AGL, rejected"
module app

fn half(n: Int -> Int {
  n / 2
}
```

<!-- agl: exit 1 -->
```text title="agl fmt src/broken.agl"
src/broken.agl:3:16-3:18: error[syntax-token-unexpected] expected `)`, found `->`
  docs: agl explain syntax-token-unexpected
agl: src/broken.agl: not formatted because it has syntax errors
```

The other files named in the same run are still formatted.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `PATHS` | Files and directories to format. Default `.`. A directory stands for every `.agl` file under it; hidden directories and `target` are skipped. A symbolic link to a file is written through to its target |
| `--json` | Prints the diagnostics of a file that does not parse as JSON objects, on standard error. It adds no line for a file that was formatted |

Each file is replaced by writing a temporary file beside it and renaming it,
so an interrupted run does not leave a file cut short.

## Exit status

| Status | When |
| --- | --- |
| 0 | Every file is in canonical form now, rewritten or not |
| 1 | A file has syntax errors, or is not UTF-8, and was left as it was |
| 2 | A path holds no `.agl` file, a file could not be read or written, or the formatter failed |

When several files differ, the highest status wins.

<!-- agl: exit 2 -->
```text title="agl fmt docs"
agl: no .agl files under docs
```

## With `--json`

The diagnostics of the file that does not parse, one object per line, followed
by the same last line as in text:

<!-- agl: exit 1 -->
```text title="agl --json fmt src/broken.agl"
{"code":"syntax-token-unexpected","docs":"agl explain syntax-token-unexpected","fixes":[],"message":"expected `)`, found `->`","related":[],"severity":"error","span":{"end":{"col":18,"line":3},"file":"src/broken.agl","start":{"col":16,"line":3}}}
agl: src/broken.agl: not formatted because it has syntax errors
```

The objects are [diagnostic objects](json.md#diagnostic). `agl fmt` prints no
object for a file it rewrote.

## See also

- [`agl check`](check.md) reports a file that `agl fmt` would change.
- [`agl fix`](fix.md) applies the rewrites that change the code.
- [`format` diagnostics](diagnostics/format.md).
- [The specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76),
  "Formatter" and "Layout and rewrites".
