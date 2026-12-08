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

## Amendment for #600: the surface G1 needs

Writing the G1 task set (#588) showed the guide lacks what band 3 needs (simulated `Io`, tasks,
channels) and some std used in bands 1 and 2. #600 lists each item. This amendment adds them,
from DOC-SPEC rev 541 (sections 7, 8, 11, 13; rev 545 changes only section 15), each checked
against the implementation by the guide's own blocks. No G1 task, solution or hidden test is
copied or paraphrased (#585): examples use other domains and other control flow. Domains used:
asking a name, describing a file by `stat`, listing subdirectories after making one, two timed
pauses in a group, greeting names through `task.each`, a deadline that fires, counting letters of
words sent to a spawned receiver, bookings sorted by day then room. Shapes avoided: numbering lines as they are read, a missing file read
as defaults, a doubling delay, a throttle window, copying a listed directory, N workers over
ids, a multi-stage pipeline.

**Outline, now nine sections.** A new section 6, *Effects: files, time, tasks and channels*
[5 KB], goes between the standard library and the tests:

- capabilities as parameters: `Console` (`print`, `read_line`), `Fs` (`read_string`,
  `write_string`, `list` with `fs.Entry`, `make_dir`, `stat`), `fs.Error` variants matched as
  `Err(fs.NotFound(_))`; `Clock` (`now`, `sleep`), `time.Instant.since`, `std.time` durations
  (`ns`/`ms`/`seconds`, `times`, `+`, `-`, comparison); `io.within` and `Finished`/`TimedOut`;
  `io.elapsed()`;
- tasks: `io.group(fn(g) { … })`, `g.spawn(fn(t) { … })`, `join`, `g.io`; tasks are second-class
  (`capability-storage-forbidden` on a list of them), so a run-time fan-out is
  `task.each(io, items, f, limit:)`; a spawned task must be bound
  (`call-value-unused`, `call-discard-forbidden`), and tasks not joined when the group body
  returns are cancelled (DOC-SPEC 11, Groups rule 4);
- channels: `task.channel<T>(io, capacity:)`, `send`/`recv`/`close` taking an `Io`,
  `task.Closed`, the `while let Some(x) = rx.recv(io)?` loop; a channel closes on `close` or when
  the last `Sender` is released, so a `Sender` still bound keeps it open; a test where no task
  is ready and no timer is pending fails with a deadlock report (DOC-SPEC 11, Scheduling);
- a sentence that these work under `agl test` on the simulated `t.io`, while `agl run` does not
  yet build real `Fs` or `read_line` (AR-6, AR-8).

*Standard library at a glance* grows by one test function per gap: `String.scalars`, `slice`
(a one-character string), `lines`; `List.any`/`all`/`find`/`contains`/`sort`/`reverse`/`last`/
`pop`/`replace`/`remove`/`zip`; `Set.from`/`insert`/`has`/`to_list`; `Map.keys`/`values`;
`Option.is_some`; `Int.checked_div`; `Natural.of`; `std.list.repeat`; `Seq.filter_map`. Prose:
`Map` and `Set` iterate and list in key order (DOC-SPEC 4); `Int.parse` takes an optional `-`
and digits only. *Tests* gains `std.testing`: `stdin`, `printed`, `file`, `advance`,
`log_lines` (test files only). *Declarations and types* gains string-literal patterns, and
*Rules that differ* gains a short list of small rules, each pinned by a hidden `reject=` block:
no or-patterns; an assignment as a match arm needs braces; `let _ =` cannot discard a `Result`
(`call-discard-forbidden`); prelude names cannot be redefined
(`name-prelude-redefinition-forbidden`); a whole lambda parameter is a name, never `_`, and an
unused one keeps its name (N-5), while an unused element of a tuple parameter is `_`; a
multi-field variant is built with labels.

**Pending rulings.** The guide says only what holds today under either answer:

- #601 (range index): `List.get` takes a `Natural`; `for (i, x) in xs.enumerate()` gives a
  `Natural` index. The guide does not claim a range variable can or cannot index; a hidden
  `reject=contract-refinement-not-proved` block pins today's behaviour so a ruling that changes it
  turns the guide test red.
- #602 (`sort_by` stability): `sort` is stable (DOC-SPEC 13); the guide does not say `sort_by`
  is. Tuples have no `Ord` (decision T-23; hidden `reject=type-bound-not-satisfied`, which goes
  red if #602 gives tuples `Ord`), so the multi-key idiom shown is `impl Ord` on the item type
  and `sort`, which is correct whichever way #602 rules. A key record through `sort_by` is not
  shown: equal keys would make its output depend on stability.

**Budget.** The cap rises from 28,000 to 40,000 printed bytes (≈11,400 tokens at 3.5 a token);
measured 33,959 printed bytes after #600 (24,059 before). G-1 and G-2 above, and GD-1, GD-2
and GD-5, are superseded by GD-8 to GD-10. Completeness for G1 wins over the old
budget: little of the guide is per-diagnostic detail that `agl explain` could carry instead.
GD-5's "left out: concurrency beyond a sentence … the full library" is narrowed: tasks,
channels, time and files are in; `select`, `Locked`, `shielded`, `isolate`, streams, net, http
and proc stay out.

**Coverage check (#600 "Done when").** Names only: every method name and `module.function`
used under `g1/tasks/*/agl` was compared with the printed guide; after this amendment none is
missing. The solutions' structure was not read.

**Rust touched.** `crates/agl/tests/guide.rs`: the section id list and the byte cap. Nothing else.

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

- DOC-SPEC 13 says every operation that can block returns `Cancelled` in its error set, while
  DOC-SPEC 11 has `join` block and never fail (and `group`, `task.each`, `within` return their
  body's value). The implementation follows section 11; the guide states the signatures, not the
  section 13 rule. Below the #591 bar: no false reject or unsound accept.

## Review

- spec-reviewer (design, note v1): fix-then-ship — 7 MAJOR (idiom rows unchecked, `text` fences
  unchecked, value-kind wording, missing return/`mut`/`Bool` rules, `run` not built, no decisions
  rows, thin red cases) and 3 MINOR (byte ratio, name scan, subdirectories) all fixed in v2.
- spec-reviewer (review, 1354b1d3): fix-then-ship — 2 MAJOR (no `while let`/`read_line`; decisions rows not yet in the diff) and 3 MINOR (unit `return`, plain-string braces, names and flags not tied to blocks) fixed in 87e285a3; decisions rows in b2c25e53
- spec-reviewer (design, 0c54bce7, #600 amendment): fix-then-ship — 5 MAJOR (`sort_by` key idiom depends on stability; domains unnamed; task finish and group-end cancel rules missing; lambda `_` wording; no coverage check) and 3 MINOR (GD rows not marked superseded; deadlock timer condition; #601 pin shape, already `0..xs.len()`) fixed in the next commit
- spec-reviewer (review, f893d183): fix-then-ship — 4 MAJOR (blocking-call sentence too broad; "a task must be joined" not a rule; channel example close to a hidden task; two-key example close to a hidden task) and 2 MINOR (labels in declaration order; `times(2)` echo) fixed in the fix pass
- rust-reviewer (review, f893d183): ship — 1 MINOR (stale 28,000 in `docs/toolchain/index.md`) fixed
- rust-reviewer (review, 1354b1d3): fix-then-ship — 1 MAJOR (unclosed comment truncates printed guide unseen) and 3 MINOR (`#[path]` include, temp dirs, fence scanners) fixed in 87e285a3
