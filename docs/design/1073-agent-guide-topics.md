# 1073: A short agent guide, and topics

**Implements:** DOC-SPEC 14 (`agl guide`, `agl explain`), DOC-SPEC 16 gap "The contents of `agl
guide`". **Spec rev:** 934. **Status:** built

## Scope

`agl guide` printed 40,000 bytes, and a model carries them in every request: about 21,800 tokens a
request in the gate 3 trial, against a budget that needs 6,000 (Opus) to 16,000 (Sonnet) fewer. This
note splits it. The core stays in `agl guide`; the rest moves to *topics*, which `agl explain <topic>`
prints. No rule of the language changes and no text is lost but duplicates.

## Design

**Two sources, one format.** `crates/agl/src/guide.md` is the core and `crates/agl/src/topics.md` the
topics: one `# ` title, `## ` sections, hidden blocks, as in design 587. A topic is a section of
`topics.md`; its heading is its name, one lower-case word. `guide::topics()` returns them. A diagnostic
name has at least three words joined by `-` (DOC-SPEC 14), so a topic never hides one.

**What goes where.** The core holds what a writer needs before the first compile, and what no
diagnostic would teach: the shape of a program, declarations, control flow, the rules that differ, the
names of the common library calls, how to look up the rest. A wrong form that the checker names with a
fix (the foreign-idiom table) is a topic: the diagnostic arrives with the answer. Library signatures
are `agl query members`, which prints them from the checked library.

**Topics:** `strings`, `lists`, `maps`, `options`, `sequences`, `methods`, `refinements`, `files`,
`time`, `tasks`, `channels`, `testing`, `habits`, `commands`. The core's last section
lists each with what it holds, and a test compares that list with `topics.md`.

**Budget.** The core prints at most 12,000 bytes and a topic at most 5,000, by test. A topic is read
into the conversation and stays there, so it must be cheap too. The trial gave 40,000 bytes ≈ 21,800
tokens, 1.8 bytes a token and not the 3.5 that GD-2 assumed; 12,000 bytes is about 6,500 tokens.

**Commands.** `agl explain <topic>` prints the body under the line `# <topic>`; with `--json`, one
object `{"topic", "body"}`. An unknown name keeps exit 2 and its message, and a second line lists the
topics. `agl guide` still takes no argument, and its `--json` shape is unchanged.

## Errors and recovery

No new diagnostic. `agl explain` with an unknown name: exit 2, nothing on standard output.

## Spec gaps

- **GD-12** The guide is a core plus topics, and which command prints a topic. `agl explain`, since the
  gate plan names it and both harnesses already give it to a model.
- **GD-13** The budgets above. Supersedes GD-9.
- **GD-14** The outlines of the core and the topics. Supersedes GD-8.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `guide.rs` over `guide.md` and over `topics.md` | accepts | every block, name and command; section order; both budgets |
| `guide.rs`: the core's list against `topics.md` | accepts | no topic unlisted, none listed that is missing |
| `guide.rs` fixtures | rejects | as in design 587 |
| `cli.rs` `agl explain strings`, and with `--json` | accepts | GD-12 |
| `cli.rs` `agl explain string` | rejects | exit 2, the topics on standard error |

## Review

- spec-reviewer (review, 3f29b937): fix-then-ship: 4 MAJOR (a block's value against a body's, function types, taking a tuple apart, the empty map) and 3 MINOR, all fixed
- rust-reviewer (review, 3f29b937): ship: 2 MINOR (wrong file in a failure, a topic borrowing the package before it), both fixed
