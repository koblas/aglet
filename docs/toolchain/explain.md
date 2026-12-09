# `agl explain`

`agl explain` prints the rule behind one diagnostic: its summary, the rule, an
example and the fix. It takes the name that [`agl check`](check.md) prints in
brackets and on each `docs:` line. It reads no file, so it works anywhere.

## Synopsis

```text
agl explain [--json] <CODE>
```

## A name

<!-- agl: new -->
<!-- agl: exit 0 -->
```text title="agl explain import-name-unused"
import-name-unused: unused import

An import whose module is never used is an error.

Example: `import std.math` in a file that never writes `math.`.

Fix: remove the import (safe).
```

The first line is the name and a summary. The text under it is the same text
as the diagnostic's entry on its [area page](diagnostics.md#areas), which is
generated from it. A name that the specification has not assigned yet ends
with a line that says it is provisional.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `CODE` | The diagnostic's name, such as `import-name-unused`. One name per run |
| `--json` | Prints the entry as one JSON object: [JSON output](json.md#explanation) |

## Exit status

| Status | When |
| --- | --- |
| 0 | The name is defined |
| 2 | The name is not defined, or no name was given |

`agl explain` never exits with status 1. A name aglet does not define:

<!-- agl: exit 2 -->
```text title="agl explain match-arm-missing"
agl: no diagnostic match-arm-missing is defined yet
```

Diagnostics had numeric codes before they had names. A code of that form gets
a second line:

<!-- agl: exit 2 -->
```text title="agl explain E0240"
agl: no diagnostic E0240 is defined yet
agl: diagnostics are named now, such as `type-value-mismatch`; see docs/toolchain/diagnostics.md
```

The map from each old code to its names is
[diagnostic-names.md](https://github.com/koblas/aglet/blob/main/docs/diagnostic-names.md).

## With `--json`

<!-- agl: exit 0 -->
```text title="agl --json explain import-name-unused"
{"code":"import-name-unused","explain":"An import whose module is never used is an error.\n\nExample: `import std.math` in a file that never writes `math.`.\n\nFix: remove the import (safe).","provisional":false,"summary":"unused import"}
```

`code` is the name, `summary` the first line of the text form, `explain` the
rest, and `provisional` says whether aglet assigned the name ahead of the
specification.

## See also

- [Diagnostics](diagnostics.md): how names are built, and every name by area.
- [`agl check`](check.md) prints the names.
- [`agl guide`](guide.md) prints the language reference in one piece.
