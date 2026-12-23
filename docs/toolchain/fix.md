# `agl fix`

`agl fix` applies the fixes that [`agl check`](check.md) prints. It works on
the package in the current directory, rewrites its `.agl` files under `src/`
and `spec/` in place, and then prints the diagnostics that remain. By default
it applies `safe` fixes only. With `--review` it also applies `review` fixes.

## Synopsis

```text
agl fix [--json] [--review]
```

`agl fix` takes no path. It exits with status 2 outside a package.

## Safe fixes

A `safe` fix removes its diagnostic and cannot change the meaning of code that
already compiled. This package has three diagnostics with a `safe` fix and one
with two `review` fixes:

```rust title="AGL, rejected"
module app

import std.string

fn line_total(price: Int; count: Int) -> Int {
  return price * count
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let total = line_total(120, count: 2)
  let label = "total"
  return io.console.print("total: {total}")
}
```

```text title="agl check"
src/main.agl:3:1-3:18: error[import-name-unused] `import std.string` is never used
  fix (safe): remove the import
    3:1-5:1 -> ""
  docs: agl explain import-name-unused
src/main.agl:6:3-6:9: error[format-return-redundant] a body that is only `return e` is written `{ e }`
  fix (safe): remove `return`
    6:3-6:10 -> ""
  docs: agl explain format-return-redundant
src/main.agl:11:7-11:12: error[name-binding-unused] `label` is never used
  fix (safe): replace with `_`
    11:7-11:12 -> "_"
  docs: agl explain name-binding-unused
src/main.agl:12:35-12:42: error[name-plain-placeholder-forbidden] `{total}` in a plain literal is two braces and a word, not the value of `total`; a plain literal is a constant
  fix (review): embed the values with an `f` literal
    12:27-12:27 -> "f"
  fix (review): keep the braces as text
    12:35-12:35 -> "\\"
  docs: agl explain name-plain-placeholder-forbidden
```

<!-- agl: save before -->

`agl fix` prints `fixed <file>` for each file it rewrote, then what is left:

<!-- agl: exit 1 -->
```text title="agl fix"
fixed src/main.agl
src/main.agl:10:35-10:42: error[name-plain-placeholder-forbidden] `{total}` in a plain literal is two braces and a word, not the value of `total`; a plain literal is a constant
  fix (review): embed the values with an `f` literal
    10:27-10:27 -> "f"
  fix (review): keep the braces as text
    10:35-10:35 -> "\\"
  docs: agl explain name-plain-placeholder-forbidden
```

The file now reads:

```text title="src/main.agl"
module app

fn line_total(price: Int; count: Int) -> Int {
  price * count
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let total = line_total(120, count: 2)
  let _ = "total"
  return io.console.print("total: {total}")
}
```

The import, the `return` and the unused name are gone. The string is as it
was: both of its fixes guess what the writer meant, so neither is `safe`.

## Review fixes

A `review` fix changes behaviour or guesses intent. `agl fix --review` applies
them as well. A diagnostic's fixes are alternatives, so one is applied per
diagnostic: its first `safe` fix, or with `--review` and no `safe` fix, its
first `review` fix.

```text title="agl fix --review"
fixed src/main.agl
```

```text title="agl run"
total: 240
```

The first fix listed was taken, the `f` prefix. To take the other one, a
writer makes the edit by hand. `agl fix --review` is for a diff that is read
before it is committed: the edits are the tool's guess, not a proof.

## Rewriting `impl` blocks

A file written for an older `agl` holds its methods in `impl` blocks. Each
block is `syntax-impl-block-forbidden`, and its `safe` fix writes the members
as top-level items that name their type, then the `impl` line. This package has
three blocks:

<!-- agl: new -->
<!-- agl: file src/main.agl -->
```rust title="AGL, rejected"
module app

pub type Money = { cents: Int }

impl Money {
  /// The sum of both.
  pub fn plus(self, other: Money) -> Money {
    Money(self.cents + other.cents)
  }
}

impl Show for Money {
  fn show(self) -> String { f"{self.cents}c" }
}

impl Int {
  fn doubled(self) -> Int {
    self * 2
  }
}
```

<!-- agl: exit 1 -->
```text title="agl fix"
fixed src/main.agl
src/main.agl:14:1-14:9: error[syntax-impl-block-forbidden] there is no `impl` block: a method is a top-level item that names its type, as in `fn Type.name(self)`; `agl fix` leaves this block: `Int` is not a type of this module, so it takes no method here: wrap it in a newtype, `type Name = new Int`
  docs: agl explain syntax-impl-block-forbidden
```

The first two blocks are gone, and the third is as it was:

```text title="src/main.agl"
module app

pub type Money = { cents: Int }

/// The sum of both.
pub fn Money.plus(self, other: Money) -> Money {
  Money(self.cents + other.cents)
}

pub fn Money.show(self) -> String { f"{self.cents}c" }

impl Show for Money

impl Int {
  fn doubled(self) -> Int {
    self * 2
  }
}
```

`show` is now `pub`, because `Show` and `Money` both are. Comments, doc
comments and attributes stay with their item. A block is left when its members
have no top-level form that means the same, and the message says why:

| Left as it was | What the writer does |
| --- | --- |
| A block for a type of another module, a built-in type, a tuple or a function type | Declares a newtype and gives it the methods |
| A block for one instance of a generic type, such as `impl Pair<Int>` | Writes a function that takes a `Pair<Int>` |
| Blocks that give one type two items of one name, or a refinement a method that its base has | Renames one, or moves it to a newtype |
| An `impl Interface for Type` block with a member that the interface does not declare | Removes the member, or gives it a place outside the block |
| A block with a member that is or must become `pub` and would show a private type or bound | Makes that type `pub`, or the interface or the type private |

Another syntax error in the package holds every block back until it is
corrected.

## What it applies and what it leaves

| Diagnostic has | `agl fix` | `agl fix --review` |
| --- | --- | --- |
| A `safe` fix | Applies it | Applies it |
| Only `review` fixes | Leaves it, and prints the diagnostic | Applies the first one |
| No fix | Leaves it, and prints the diagnostic | Leaves it, and prints the diagnostic |

- `agl fix` repeats until a pass changes nothing, so a fix that uncovers
  another diagnostic with a fix is followed in the same run. It stops with
  status 2 after 100 passes, or when a fix brings a file back to a text it
  already had.
- A file's fixes are applied whole or not at all. A fix that overlaps one
  taken before it waits for the next pass.
- Layout is fixed too: `format-file-not-canonical` carries a `safe` fix, so a
  package that `agl fix` leaves clean needs no [`agl fmt`](fmt.md). The five
  `format` rewrites that change the code, such as `format-return-redundant`
  above, are applied by `agl fix` and never by `agl fmt`.
- `agl.toml` is never rewritten, and a diagnostic about a dependency is not
  printed: no edit of the package's own files repairs it.
- A package with a lexical or syntax diagnostic gets those fixed first, as
  [`agl check`](check.md#order-of-checks) reports them first.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `--review` | Also applies `review` fixes, the first one of each diagnostic that has no `safe` fix |
| `--json` | Prints one object per rewritten file, then one per remaining diagnostic: [JSON output](json.md#file-action) |

## Exit status

| Status | When |
| --- | --- |
| 0 | No diagnostic remains, whether or not a file was rewritten |
| 1 | At least one diagnostic remains |
| 2 | The current directory is not a package, a file could not be read or written, or the fixes did not settle |

In a directory with no `agl.toml` it prints
`agl: .: not a package (no agl.toml)` on standard error.

## With `--json`

Each rewritten file is one object with `file` and `action`, and each
remaining diagnostic is one diagnostic object. The first package again:

<!-- agl: restore before -->
<!-- agl: exit 1 -->
```text title="agl --json fix"
{"action":"fixed","file":"src/main.agl"}
{"code":"name-plain-placeholder-forbidden","docs":"agl explain name-plain-placeholder-forbidden","fixes":[{"applicability":"review","edits":[{"replace":"f","span":{"end":{"col":27,"line":10},"file":"src/main.agl","start":{"col":27,"line":10}}}],"title":"embed the values with an `f` literal"},{"applicability":"review","edits":[{"replace":"\\","span":{"end":{"col":35,"line":10},"file":"src/main.agl","start":{"col":35,"line":10}}}],"title":"keep the braces as text"}],"message":"`{total}` in a plain literal is two braces and a word, not the value of `total`; a plain literal is a constant","related":[],"severity":"error","span":{"end":{"col":42,"line":10},"file":"src/main.agl","start":{"col":35,"line":10}}}
```

A tool that applies fixes itself reads `fixes[].edits` from
[`agl --json check`](check.md#with-json) and replaces each `span` with its
`replace` text.

## See also

- [`agl check`](check.md) prints the fixes without applying them.
- [`agl fmt`](fmt.md) changes layout only.
- [Diagnostics](diagnostics.md): each area page says which names carry a fix.
- [The specification, section 14](https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76).
