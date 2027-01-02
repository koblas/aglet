# `agl api`

`agl api` writes the interface files of a package: one `api.agli` beside the
sources of each module under `src/`, listing what the module exports. With
`--check` it writes nothing and reports each file that is missing, stale or
misplaced. With `--diff <REV>` it compares the package's interface with the
files committed at a git revision and labels the change `patch`, `minor` or
`major`.

## Synopsis

```text
agl api [--json] [PATH]
agl api [--json] --check [PATH]
agl api [--json] --diff <REV> [PATH]
```

## Writing the files

A package named `app` with a module `app.pricing`. `src/pricing/price.agl`:

<!-- agl: new -->
<!-- agl: file src/pricing/price.agl -->
```rust title="AGL"
module app.pricing

pub type Percent = Int in 0..=100

/// Takes `pct` percent off a price.
pub fn discounted(price: Int, pct: Percent) -> Int {
  halved(price * (100 - pct)) / 50
}

fn halved(n: Int) -> Int {
  n / 2
}
```

`src/main.agl`:

<!-- agl: file src/main.agl -->
```rust title="AGL"
module app

import app.pricing

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  io.console.print(f"{pricing.discounted(1000, 10)} due")
}
```

<!-- agl: exit 0 -->
```text title="agl api"
wrote src/api.agli
wrote src/pricing/api.agli
```

```text title="src/pricing/api.agli"
module app.pricing

pub type Percent = Int in 0..=100

/// Takes `pct` percent off a price.
pub fn discounted(price: Int, pct: Percent) -> Int
```

```text title="src/api.agli"
module app

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled>
  reaches Io
```

An interface file lists every `pub` item as a declaration with no body, with
its doc comment, its contracts and its error set. The private `halved` is not
in it. A function that takes a capability gets a `reaches` line. The files are
committed with the sources, so a change to what a module exports shows in
review as a change to one small file, and editing a body changes none.

`agl api` writes only what differs. Run again, it prints nothing:

<!-- agl: exit 0 -->
```text title="agl api"
```

<!-- agl: save written -->

## `--check`

`agl api --check` compares each committed file with the interface the sources
have now. It writes nothing. After a `pub fn doubled` is added to
`src/pricing/price.agl`:

<!-- agl: insert src/pricing/price.agl:end

pub fn doubled(price: Int) -> Int {
  price * 2
}
-->
<!-- agl: exit 1 -->
```text title="agl api --check"
src/pricing/api.agli:7:1-7:1: error[package-interface-stale] `src/pricing/api.agli` is stale: it no longer matches the module's public interface
  fix (safe): run `agl api`
    1:1-7:1 -> "module app.pricing\n\npub type Percent = Int in 0..=100\n\n/// Takes `pct` percent off a price.\npub fn discounted(price: Int, pct: Percent) -> Int\n\npub fn doubled(price: Int) -> Int\n"
  docs: agl explain package-interface-stale
```

<!-- agl: save stale -->

The fix line carries the whole new file. Running `agl api` is the repair:

<!-- agl: exit 0 -->
```text title="agl api"
wrote src/pricing/api.agli
```

`--check` reports three diagnostics:

| Diagnostic | When |
| --- | --- |
| `package-interface-stale` | A committed `api.agli` no longer matches its module |
| `package-interface-missing` | A module under `src/` has no `api.agli` |
| `package-interface-misplaced` | An `api.agli` sits in a directory with no `.agl` file. `agl api` removes it and prints `removed <file>` |

[`agl check`](check.md) does not report a stale interface file: `--check` is
the step to run before a commit, or in continuous integration.

## `--diff <REV>`

`agl api --diff <REV>` reads the `api.agli` files committed at the git
revision `REV`, with `git`, and compares them with the interface of the
sources in the working tree. The first line is the label, and each line under
it is one change. With the first interface files committed, and `doubled`
added since:

<!-- agl: restore stale -->
<!-- agl: skip needs a git repository holding the package with a commit to compare with; the page's package is not one -->
```text title="agl api --diff HEAD"
minor
  added app.pricing.doubled
```

| Change | Label |
| --- | --- |
| An item removed, or its declaration changed | `major` |
| An item added, or a `@deprecated` attribute added to one | `minor` |
| Nothing in the interface changed | `patch` |

The label of a run is the largest label among its changes. The working tree's
`api.agli` files are not read: the comparison is with what the sources export
now, so `--diff` needs no `agl api` run before it. `--diff` and `--check`
cannot be combined.

## A package that does not check

All three forms check the package first. A package with any diagnostic prints
its diagnostics and writes, verifies and compares nothing:

<!-- agl: restore written -->
<!-- agl: replace src/main.agl:6 `1000, 10` with `1000` -->
<!-- agl: exit 1 -->
```text title="agl api"
src/main.agl:6:41-6:47: error[call-arguments-mismatch] this call does not match `discounted(Int, pricing.Percent)`
  docs: agl explain call-arguments-mismatch
```

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `PATH` | The package directory. Default `.` |
| `--check` | Writes nothing. Reports each interface file that is stale, missing or misplaced |
| `--diff <REV>` | Writes nothing. Labels the change since the git revision `REV`. Not allowed with `--check` |
| `--json` | Prints one object per file written or removed, one per diagnostic, or one for a diff: [JSON output](json.md) |

## Exit status

| Status | When |
| --- | --- |
| 0 | The files were written or were already current; `--check` found nothing; `--diff` printed a label, whichever label it is |
| 1 | The package has a diagnostic, or `--check` reported a file |
| 2 | `PATH` is not a package, a file could not be read or written, the arguments are not valid, `REV` is not a revision, or `REV` has no `api.agli` under `src/` |

A `major` label is not a failure: `agl api --diff` exits with status 0 and
leaves the decision to the reader of the label.

## With `--json`

A file written or removed is one object with `file` and `action`, where
`action` is `wrote` or `removed`:

<!-- agl: restore stale -->
<!-- agl: exit 0 -->
```text title="agl --json api"
{"action":"wrote","file":"src/pricing/api.agli"}
```

`--check` prints [diagnostic objects](json.md#diagnostic). `--diff` prints one
object with the `label` and the `changes`, each with its `module`, its `item`
and the `change` (`added`, `removed`, `changed` or `deprecated`). For the diff
above:

<!-- agl: skip needs a git repository holding the package with a commit to compare with; the page's package is not one -->
```text title="agl --json api --diff HEAD"
{"changes":[{"change":"added","item":"doubled","module":"app.pricing"}],"label":"minor"}
```

## See also

- [Modules and packages](../language/modules.md): what `pub` exports and how
  modules are laid out.
- [`package` diagnostics](diagnostics/package.md).
- [`agl query`](query.md) answers questions about the same interface.
- The specification, sections [3](../spec/03-modules-and-packages.md) and [14](../spec/14-toolchain.md),
  "Interface files".
