# `agl guide`

`agl guide` prints the core of the language on standard output: one Markdown
document, at most 12,000 bytes, sized to stay in a model's context while it
writes AGL. It reads no file, so it works anywhere. Every code block in it is
checked by aglet's own tests: each example passes the checker, the formatter
and its tests as written.

The core leaves out what a program needs only sometimes, such as channels or
the full list of string calls. That is in topics:
[`agl explain <topic>`](explain.md#a-topic) prints one, and the last section of
the core lists them. A model pays for the core in every request and for a topic
only once it has read it. The cost is a second command for whoever wants the
whole reference.

## Synopsis

```text
agl guide [--json]
```

<!-- agl: new -->
<!-- agl: run guide -->

The output is too long to show here. It starts with `# AGL guide`, and each
`##` heading is one section. There are six:

| `id` with `--json` | Section |
| --- | --- |
| `working-in-agl` | Working in AGL |
| `a-whole-program-and-its-test` | A whole program and its test |
| `declarations-and-types` | Declarations and types |
| `rules-that-differ-from-go-rust-and-typescript` | Rules that differ from Go, Rust and TypeScript |
| `standard-library` | Standard library |
| `topics` | Topics |

`agl guide` states the rules. These pages explain, with one feature per page;
[llms.txt](https://koblas.github.io/aglet/llms.txt) is the short list of
mistakes to avoid.

## Arguments and flags

| Argument or flag | Does |
| --- | --- |
| `--json` | Prints the guide as one JSON object with its sections: [JSON output](json.md#guide) |

`agl guide` takes no topic argument: a topic is an argument of `agl explain`.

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

- [`agl explain`](explain.md) prints the rule behind one diagnostic, or one topic.
- [`agl query`](query.md) answers questions about a package and the standard
  library.
- [A tour of AGL](../tour/index.md): the same ground, one lesson at a time.
