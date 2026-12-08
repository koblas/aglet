# 587: `agl guide` and its contents

**Implements:** DOC-SPEC 14 (`agl guide` row; `--json` for every command), DOC-SPEC 16 gap "The
contents of `agl guide`". **Spec rev:** 541 (rev 545 changes only DOC-SPEC 15, the LLVM backend).
**Status:** built

## Scope

`agl guide` prints a compact language reference. In gate G1 it is the only description of AGL a
model sees, so a wrong sentence or an example the checker rejects costs task success and says
nothing about the language. Accuracy wins over coverage.

Delivers: the guide text, the command (text and `--json`), and a test that holds every code block
in the guide to the parser, the formatter, the checker and `agl test`, every wrong form it names
to the diagnostic it names, and every diagnostic name and command to the toolchain. Leaves to
later slices: the G1 harness (#589), what the task set (#588) shows is missing, and the line on
`agl run`, which #586 adds with the command.

## Design

**Source.** One file, `crates/agl/src/guide.md`, embedded with `include_str!`. Markdown: one `# `
title line, then `## ` sections. *Hidden blocks* are HTML comments holding a fenced block
(`<!-- ```agl reject=… … ``` -->`): the harness checks them like any block, and `agl guide` strips
every `<!-- … -->` before printing. They pin a claim in prose or a table without spending budget.

`agl guide` prints the stripped file. `agl --json guide` prints one line, one object:
`{"title": "...", "sections": [{"id": "<slug of heading>", "title": "...", "body": "..."}]}`,
split at `## ` lines of the stripped text; `body` is the markdown under the heading, `###`
subsections included, trimmed. Text before the first `## ` other than the title is an error of the
source (the splitter test rejects it). `agl guide x` is a usage error, exit 2.

**Outline**, in the order a writer needs it (target bytes of printed text):

1. *Working in AGL* [1 KB]. A package; the loop: write, `agl check`, `agl fix`, `agl test`.
2. *A whole program and its test* [3 KB]. `agl.toml`; `src/main.agl` with `module app` (the module
   is the package name) and `pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled>`;
   `src/main_test.agl` with `fn test_…(t: Test)` (there is no `test` keyword). The pair passes
   `agl test`.
3. *Declarations and types* [6 KB]. `let`/`var`, functions, records, sums, `match`, `if` as a value,
   loops and ranges, f-strings, `Option`, `Result`, `List`, `Map`, `String`, generics, interfaces,
   `impl` and `self`, modules under `src/` and `import`.
4. *Rules that differ from Go, Rust and TypeScript* [6 KB]. Each rule with an accepting block and a
   `reject=` block (hidden where the prose says enough):
   - a body with statements ends in `return`; only a single-expression body is its value
     (`call-return-missing`);
   - labelled arguments; no two positional parameters of one type; a `Bool` parameter is labelled
     (`call-bool-label-missing`);
   - `mut` written at the parameter and at the call;
   - kinds of value, per DOC-SPEC 10's table: plain values copy on assignment; handles copy the
     name of one object; resources are linear and passing one lends it;
   - capabilities (`Io` and its fields) are passed as parameters, never stored or captured
     (`closure-capability-capture-forbidden`); a function with no capability or resource parameter
     is pure;
   - `Result`, `?` and error unions; no exceptions, no `null`;
   - refinements and what the checker proves, and the diagnostic when it cannot.

   Then the foreign-idiom table (DOC-SPEC 14 catalog): written, write instead, diagnostic name.
   Every row's name has a `reject=` block (hidden) whose program contains the written form.
5. *Standard library at a glance* [4 KB]. As one checked program that calls the methods a small
   program uses on `String`, `List`, `Map`, `Option`, `Result`, `Seq` and `io.console`, with a
   comment per call. No signatures in unchecked fences.
6. *Tests* [3 KB]. Test files, `t.equal(x, want: y)`, `t.check(that:, reason:)`, `t.forall<T>`,
   filters, `--seed`, `--explore`, what a failure prints.
7. *Commands* [2 KB]. `check`, `fix` (`--review`), `fmt`, `test`, `explain`, `guide`; exit codes
   0/1/2; `--json`. Nothing else: no `run` until #586 lands, no `build`, `api`, `query`, `lex`,
   `parse`, `test --all`, `test --copies`.
8. *Reading a diagnostic* [2 KB]. One `reject=` block, the exact `agl check` output in a
   `text output` block, what each line means (name, span, fix kind `safe`/`review`, `docs:`), then
   `agl explain <name>`.

Seeded from `conformance/examples`, with the Origin/Adaptation headers and E-numbers dropped.

**Budget.** 6,000–8,000 tokens. With no tokenizer in the build the proxy is bytes, at about 3.5
per token for markdown dense with code and tables: printed text at most 28,000 bytes, enforced by
a test. Target 21–27 KB. The ratio is recorded with the row, to re-measure when a tokenizer is to
hand.

**Left to `agl explain <name>`:** the full rule, example and fix of each diagnostic. **Left out**
(outside a G1 program or too large): concurrency beyond one sentence, foreign functions, packages
and dependencies, `api`, benches, `query`, contracts beyond refinements, the full library.

**Block rules.** The guide's code blocks are its conformance cases. The fence info string decides:

| Fence | Meaning | Asserted |
| --- | --- | --- |
| `agl` | Opens a new package `app`; the block is `src/main.agl` | parses with no diagnostic; formats to itself; `agl check` exits 0 and prints nothing |
| `agl file=src/<path>.agl` | Adds a file (subdirectories allowed) to the package the last `agl` block opened; an error when none is open | same per file; when a `*_test.agl` file is present, `agl test` exits 0 |
| `agl reject=<name>` | Opens a new package that is wrong on purpose | `agl check` reports exactly one diagnostic, and it is `<name>`; formats to itself |
| `agl reject=<name> unformatted` | As above, for a program the formatter cannot take (a lex or syntax error) | the format step is skipped |
| `text output` | Directly after a `reject=` block | equals that package's `agl check` output byte for byte |
| `toml` | The `agl.toml` of the next `agl` package | equals the manifest the harness writes |
| `sh` | Commands | every line starts with `agl ` and a command from the allowed list |
| anything else, or no info string | — | the harness fails: wrong forms from other languages go in inline code |

**Names and commands, over all text** (prose, tables, inline code, comments): every token of the
shape `<area>-<word>(-<word>)*`, `<area>` from the closed list in DOC-SPEC 14, must resolve through
`codes::lookup`; every `agl <word>` must name a command in the allowed list
(`check fix fmt test explain guide`). The list lives in `guide.rs`; #586 adds `run`.

**Where it goes.** `crates/agl/src/guide.md` (text); a `guide` module of the `agl` crate (`src/lib.rs`; strip,
split, JSON); the `Command::Guide` arm in `main.rs`; `crates/agl/tests/guide.rs`, whose checker is
a function `check_guide(text, expected_ids, max_bytes) -> Vec<Failure>` driving the built binary in
temp packages and formatting in-process through `agl-syntax`; fixtures under
`crates/agl/tests/fixtures/guide/`. `docs/toolchain/index.md` row moves from "Not yet" to built.

## Errors and recovery

No new diagnostic. `agl guide` with an argument is a clap usage error (exit 2). `check_guide`
collects every failure, each with its line in the source, rather than stopping at the first.

## Spec gaps

Rows for `docs/decisions.md`, section "`agl guide` (design 587)":

- **G-1 Outline and order**: the eight sections above, in that order. Pinned by `guide.rs`.
- **G-2 Budget**: at most 28,000 printed bytes, taken as ≈8,000 tokens at 3.5 bytes a token.
- **G-3 Blocks are cases**: the fence table above; wrong forms only in inline code; every name and
  command the guide mentions exists; hidden blocks pin claims without printing.
- **G-4 JSON**: one line, `{title, sections: [{id, title, body}]}`, ids in outline order.
- **G-5 Left to `agl explain`**: per-diagnostic rule, example and fix; the guide carries only the
  name and the one-line form.

## Conformance plan

The guide's blocks live in `guide.md` (one source, as #587 asks), not under `conformance/`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `guide.rs` over `src/guide.md` | accepts | G-1, G-2, G-3: every block, name and command; size; section order |
| `guide.rs` fixtures, one per rule, each expected to give its failure: block does not check; block does not format to itself; `file=` with no package open; failing test pair; `reject=` with the wrong name; `reject=` with two diagnostics; `text output` mismatch; `toml` mismatch; ` ```go ` fence; unknown name; unknown `agl` command; `sh` line not starting with `agl`; over the byte cap; sections out of order | rejects | the harness goes red on each, naming the line |
| `guide` module unit tests: strip comments; split; text before the first `##` | both | G-4 splitter |
| `cli.rs` `agl guide` | accepts | exit 0, output equals the stripped source |
| `cli.rs` `agl --json guide` | accepts | G-4: one line, shape, ids in order |
| `cli.rs` `agl guide extra` | rejects | exit 2 |

## Seen, not filed

- `crates/agl-syntax/tests/examples.rs` says fifty examples; #587 says 52 Go and 38 Rust. There
  are 50 (30 Go, 20 Rust).
- `crates/agl-check/tests/examples.rs` asserts only "no name diagnostics". Run through `agl check`
  and `agl test` as package `app`, 49 of 50 pass clean; 020 fails at run time, filed as #595 (`g1`).
- A wrong-arity lambda passed to `t.forall` gives four `type-value-mismatch` and a capture error
  (one root cause).
- `class` inside a function body gives `syntax-token-unexpected`, not `foreign-class-inheritance`.
- `"${s}"` gives `name-plain-placeholder-forbidden` (decision L-26), so the guide's `${x}` row uses
  that name.

## Review

- spec-reviewer (design, note v1): fix-then-ship — 7 MAJOR (idiom rows unchecked, `text` fences
  unchecked, value-kind wording, missing return/`mut`/`Bool` rules, `run` not built, no decisions
  rows, thin red cases) and 3 MINOR (byte ratio, name scan, subdirectories) all fixed in v2.
- spec-reviewer (review, 1354b1d3): fix-then-ship — 2 MAJOR (no `while let`/`read_line`; decisions rows not yet in the diff) and 3 MINOR (unit `return`, plain-string braces, names and flags not tied to blocks) fixed in 87e285a3; decisions rows in b2c25e53
- rust-reviewer (review, 1354b1d3): fix-then-ship — 1 MAJOR (unclosed comment truncates printed guide unseen) and 3 MINOR (`#[path]` include, temp dirs, fence scanners) fixed in 87e285a3
