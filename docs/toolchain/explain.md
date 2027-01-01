# `agl explain`

`agl explain` prints the rule behind one diagnostic: its summary, the rule, an
example and the fix. It takes the name that [`agl check`](check.md) prints in
brackets and on each `docs:` line. It also prints one topic of the language,
such as `strings` or `tasks`. It reads no file, so it works anywhere.

## Synopsis

```text
agl explain [--json] <NAME>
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

## A topic

[`agl guide`](guide.md) prints the core of the language and lists the topics it
leaves out. `agl explain` prints one of them: at most 5,000 bytes of Markdown,
under a `#` heading with the topic's name.

<!-- agl: run explain sequences -->

A topic's name is one word and a diagnostic's has at least three, so neither
hides the other. Every example in a topic is checked by aglet's own tests.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `NAME` | A diagnostic's name, such as `import-name-unused`, or a topic, such as `strings`. One name per run |
| `--json` | Prints the entry as one JSON object: [JSON output](json.md#explanation) |

## Exit status

| Status | When |
| --- | --- |
| 0 | The name is a diagnostic or a topic |
| 2 | The name is neither, or no name was given |

`agl explain` never exits with status 1. A name aglet does not define
gets the list of topics:

<!-- agl: exit 2 -->
```text title="agl explain match-arm-missing"
agl: no diagnostic match-arm-missing is defined yet
agl: topics: strings, lists, maps, options, sequences, methods, refinements, files, time, tasks, channels, contracts, testing, habits, commands
```

Diagnostics had numeric codes before they had names. A code of that form gets
this second line instead:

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
specification. A topic is one object with `topic` and `body`.

## See also

- [Diagnostics](diagnostics.md): how names are built, and every name by area.
- [`agl check`](check.md) prints the names.
- [`agl guide`](guide.md) prints the core of the language and the list of topics.
