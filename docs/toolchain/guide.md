# `agl guide`

`agl guide` prints a compact reference to the language on standard output:
one Markdown document, at most 40,000 bytes, sized to be put whole into a
model's context before it writes AGL. It reads no file, so it works anywhere.
Every code block in it is checked by aglet's own tests: each example passes
the checker, the formatter and its tests as written.

## Synopsis

```text
agl guide [--json]
```

<!-- agl: new -->
<!-- agl: run guide -->

The output is too long to show here. It starts with `# AGL guide`, and each
`##` heading is one section. There are nine:

| `id` with `--json` | Section |
| --- | --- |
| `working-in-agl` | Working in AGL |
| `a-whole-program-and-its-test` | A whole program and its test |
| `declarations-and-types` | Declarations and types |
| `rules-that-differ-from-go-rust-and-typescript` | Rules that differ from Go, Rust and TypeScript |
| `standard-library-at-a-glance` | Standard library at a glance |
| `effects-files-time-tasks-and-channels` | Effects: files, time, tasks and channels |
| `tests` | Tests |
| `commands` | Commands |
| `reading-a-diagnostic` | Reading a diagnostic |

`agl guide` is the reference. These pages explain, with one feature per page;
[llms.txt](https://koblas.github.io/aglet/llms.txt) is the short list of
mistakes to avoid.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `--json` | Prints the guide as one JSON object with its sections: [JSON output](json.md#guide) |

`agl guide` takes no topic argument: it prints the whole guide every time.

## Exit status

| Status | When |
| --- | --- |
| 0 | The guide was printed |
| 2 | The arguments are not valid |

## With `--json`

<!-- agl: run --json guide -->

One line holding one object: `title`, the guide's `#` heading, and `sections`,
an array in the order of the text. Each section has an `id` derived from its
heading, its `title`, and its `body`: the Markdown under the heading, `###`
subsections included. A tool that needs one topic reads that section's `body`
and leaves the rest out of its context.

## See also

- [`agl explain`](explain.md) prints the rule behind one diagnostic.
- [`agl query`](query.md) answers questions about a package and the standard
  library.
- [A tour of AGL](../tour/index.md): the same ground, one lesson at a time.
