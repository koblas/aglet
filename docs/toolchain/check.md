# `agl check`

`agl check` parses and checks AGL source and prints every diagnostic it finds,
one per root cause. On a package, a directory with an `agl.toml`, it checks
names, imports, types, flow, contracts, layout and the manifest. A single
file gets the same checks: as part of its package, or as a package of its own
when it is in none. It writes nothing: [`agl fix`](fix.md) and
[`agl fmt`](fmt.md) change files.

## Synopsis

```text
agl check [--json] [PATH]
```

## A package

`agl check` with no path checks the package in the current directory: its
`agl.toml` and every `.agl` file under `src/` and `spec/`.

```rust title="AGL"
module app

import std.string

pub fn total(prices: List<Int>) -> Int {
  var sum = 0
  for price in prices {
    sum = sum + price
  }
  return sum
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"total: {total([120, 80, 45])}")
}
```

<!-- agl: exit 1 -->
```text title="agl check"
src/main.agl:3:1-3:18: error[import-name-unused] `import std.string` is never used
  fix (safe): remove the import
    3:1-5:1 -> ""
  docs: agl explain import-name-unused
```

Each diagnostic starts with its file and span, its severity and its name in
brackets, then the message. A `fix` line gives a repair and whether it is
`safe` or `review`, with each edit under it as a span and the text that
replaces it. The `docs` line is the command that prints the rule.
[Diagnostics](diagnostics.md#reading-a-diagnostic) describes every part.

With line 3 and the blank line after it removed, the package is clean.
`agl check` prints nothing and exits with status 0.

<!-- agl: save unused -->
<!-- agl: delete src/main.agl:3 -->
<!-- agl: delete src/main.agl:3 -->
<!-- agl: run check -->

## A single file

Given a source file of a package, `agl check` checks the whole package and
prints the diagnostics of that file only:

<!-- agl: restore unused -->
<!-- agl: exit 1 -->
```text title="agl check src/main.agl"
src/main.agl:3:1-3:18: error[import-name-unused] `import std.string` is never used
  fix (safe): remove the import
    3:1-5:1 -> ""
  docs: agl explain import-name-unused
```

The other files' diagnostics are not printed, but they still fail the check:
a syntax error in another file stops names and types for the whole package,
so this file's own errors may not have been found. One line on standard error
counts them, and the exit status is 1.

A file in no package, or one its package does not read (outside `src/` and
`spec/`, or under a hidden or `target` directory), is checked as a package of
one module against the standard library. Its `module` line
names that package:

<!-- agl: new -->
```rust title="prices.agl"
module app

pub fn total(prices: List<Int>) -> Int {
  let count: Int = "three"
  return prices.len() + count
}
```

<!-- agl: exit 1 -->
```text title="agl check prices.agl"
prices.agl:4:20-4:27: error[type-value-mismatch] expected `Int`, found `String`
  docs: agl explain type-value-mismatch
```

A directory with no `agl.toml` is checked file by file in the same way, for
every `.agl` file under it; each package found under it is checked once, and
in full when the whole package is under the directory. Hidden directories and
`target` are skipped. A file whose `module` line cannot be read gets the
lexer, the parser and the layout check only.

## Order of checks

A package with a lexical or syntax diagnostic reports those alone. Names and
types are checked once every file parses, so a repair can uncover diagnostics
that the run before it did not print. Here a second file has a syntax error,
and the unused import of `src/main.agl` is no longer reported:

<!-- agl: restore unused -->
<!-- agl: file src/grow.agl -->
```rust title="AGL, rejected"
module app

fn grow(n: Int) -> Int {
  var total = n
  total += 1
  return total
}
```

```text title="agl check"
src/grow.agl:5:9-5:11: error[foreign-compound-assignment] there is no `+=`; write `x = x + y`
  docs: agl explain foreign-compound-assignment
```

The loop is: run `agl check`, repair, run it again until it prints nothing.

`agl check` also evaluates every constant's initialiser of a package that has
no other diagnostic, under the [limits](index.md#limits) of the interpreter.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `PATH` | What to check. Default `.`. A directory that holds an `agl.toml` is checked as a package. A file, or any other directory, checks each `.agl` file with its package, or as a package of one module when it has none |
| `--json` | Prints each diagnostic as one JSON object per line: [JSON output](json.md#diagnostic) |

`agl check` has no flag that silences a diagnostic or lowers its severity.

## What is kept between runs

For a package with 64 KiB of source or more, its dependencies included,
`agl check`, `agl test`, `agl run` and `agl build` keep results in one file
outside the package. The next run reuses them for each file whose text and
surroundings are the same. An edit inside one function body checks that file
again; an edit outside function bodies checks the types of every file again.
The kept results change how long a run takes, never what it reports.
`agl build` also [keeps what it compiled](build.md#what-is-kept-between-builds)
in the same directory, for a program of about 1,000 lines or more.

| Setting | Where the file goes |
| --- | --- |
| `AGL_CACHE_DIR` | That directory. Set and empty, nothing is kept |
| `XDG_CACHE_HOME` | Its `agl` directory, when `AGL_CACHE_DIR` is not set |
| Neither | `~/Library/Caches/agl` on macOS, `~/.cache/agl` elsewhere |

A file that is missing, damaged or from another version of `agl` is ignored, so
deleting it is safe. A file not written for 30 days is removed when another is
written.

## Exit status

| Status | When |
| --- | --- |
| 0 | No diagnostic. Nothing is printed |
| 1 | At least one diagnostic was printed |
| 2 | `PATH` holds no `.agl` file, a file could not be read, or the arguments are not valid |

A path with nothing to check:

<!-- agl: exit 2 -->
```text title="agl check docs"
agl: no .agl files under docs
```

## With `--json`

Each diagnostic is one line. The package with the unused import:

<!-- agl: restore unused -->
<!-- agl: exit 1 -->
```text title="agl --json check"
{"code":"import-name-unused","docs":"agl explain import-name-unused","fixes":[{"applicability":"safe","edits":[{"replace":"","span":{"end":{"col":1,"line":5},"file":"src/main.agl","start":{"col":1,"line":3}}}],"title":"remove the import"}],"message":"`import std.string` is never used","related":[],"severity":"error","span":{"end":{"col":18,"line":3},"file":"src/main.agl","start":{"col":1,"line":3}}}
```

`code` is the diagnostic's name, `span` its place, `fixes` its repairs with
their edits, and `related` the other places the message refers to. A clean
check prints no line. The fields are listed under
[JSON output](json.md#diagnostic).

## See also

- [`agl fix`](fix.md) applies the fixes that `agl check` prints.
- [`agl fmt`](fmt.md) repairs `format-file-not-canonical`.
- [`agl explain`](explain.md) prints the rule behind a name.
- [Diagnostics](diagnostics.md): how names are built, and every name by area.
- [The specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76).
