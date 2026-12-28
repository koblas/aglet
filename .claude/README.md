# Why the workflow is the way it is

Skills (`skills/*/SKILL.md`) and agents (`agents/*.md`) are loaded into a session's context, so
they hold rules in the present tense and nothing else. This file holds the history: what was
measured, what went wrong, and where a rule came from. No session loads it. Read it before
you change or remove a rule, and add to it when you add one.

It lives here and not beside each skill because `agents/` cannot hold a README (every `.md`
there is read as an agent), and one file is easier to keep than nine.

## Writing a rule

- State what to do, in the present tense. Add a reason only when it changes how the rule is
  applied in a case the rule does not name, and keep it to a clause.
- No dates, counts, measurements, incidents or "used to". No names of where an idea came from.
- The evidence goes below, under the file the rule is in, with the PR that added it.

## Origins

- The reviewer brief (`agl-slice`, *Running reviews*) and the `handoff` skill are adapted from
  heph's `board` and `handoff` skills. The clippy edit loop in `rust-compiler` is from heph too.
- The pipeline is local on purpose: aglet is a spike and does not use the throughline plugin.

## 2026-12-07: efficiency review (#336 to #345)

Covered 71 sessions and 235 subagent runs from 2026-11-30, 400 CI runs and 247 issues. The
numbers are kept in the user's memory as `aglet-efficiency-baseline`; rerun them with
`scripts/session-stats.py`.

Finding: cost is the context a call carries times the number of calls. Main sessions made
13.5k calls at an average of 227k tokens; 57% ran above 200k. The skills (24 KB in all), CI
(about 100 s) and issue traffic were not the problem.

| Rule | In | Evidence |
| --- | --- | --- |
| `verify.sh` applies `cargo fmt` | `scripts/verify.sh`, `agl-slice` step 7 | 67 of 113 failed gate runs failed on fmt alone (#336) |
| Clippy, not `cargo build`, in the edit loop | `rust-compiler`, `slice-builder` | 40 gate failures were clippy; 1,241 builds against 109 clippy runs (#336) |
| Edit and Read, not shell rewrites | `slice-builder`, `agl-slice` | 18.2k Bash calls against 118 Edit; 3.4k python rewrites, 1.8k `cat >`, 860 `sed -i` (#336) |
| `docs/decisions.md` merges by union; append only | `.gitattributes`, `agl-slice` step 9 | In 3 of 9 merge conflicts (#336). Not split by area: issues link to the file by path |
| README status table edited only on a change of area state | `agl-slice` step 9 | Every slice added a sentence to the same row; 5 of 9 conflicts (#336) |
| Read `decisions.md` by section | `agl-slice`, `slice-scout` | The file is over 300 KB (#336) |
| One issue-list form, one view form, labels written down | `agl-slice`, *Tracking work in issues* | `gh label list` ran 41 times (#336) |
| Unused plugins off, codebase-memory denied | `settings.json` | No calls in 71 sessions. Saved about 2k of an 84k first-call context: most of it is the harness (#337) |
| CI runs nextest; `--locked` everywhere | `rust.yml`, `verify.sh`, `devenv.nix` | The gate and CI ran different commands (#338) |
| Implement in `slice-builder` | `agl-slice` step 5 | Median 162 calls per session at about 250k; the loop needs the note and the cases, not the design conversation. Opus, so quality does not change (#339) |
| Design notes numbered by issue | `agl-slice` step 2, `docs/design/README.md` | Parallel sessions took the same next number; one note was renumbered 033 to 034 to 035 on 2026-12-05. Sessions then reserved numbers with "claimed" files outside the repo. Notes 001 to 069 keep their names (#340) |
| `next-case.sh`; a case number may be shared | `agl-slice` step 4, decision C-6 | 36 claim files; reserved ranges left `check` rejecting cases at 279 used over 1001 to 1582. Ruled by the user 2026-12-07 (#341) |
| Reviewers report no style; three MINORs at most | `rust-reviewer`, `spec-reviewer` | Each MINOR became a fix or a `deferred` issue; 136 deferred issues, 40 open (#343) |
| LSP before `rg` | `rust-compiler`, `agl-slice`, agents | `ENABLE_LSP_TOOL` was set with no Rust server; 11.5k shell reads returned 42.7M characters (#344) |
| Guard hook for merge, PR creation and release files | `scripts/guard.py`, `settings.json` | The three rules had no exceptions and were prose only (#345) |

Repo settings changed the same day: branch protection on `main` (required `fmt`, `clippy`,
`test`, `title`), squash-only merges, merged branches deleted. A broken PR had reached `main`
on 2026-12-06.

## 2026-12-07: the orient step (#357)

Measured on three running workers: orient took the main session from 82k tokens to between
146k and 176k in 26 to 43 calls. Tool results were 104k to 147k characters. Single reads that
stood out: a spilled result read back whole (38k characters), a loop printing case files
(23k), a whole earlier design note (14k).

| Rule | In | Evidence |
| --- | --- | --- |
| Orient through `slice-scout` | `agl-slice` step 1 | The 50k to 95k tokens orient added were carried by every later call |
| Outline then range; cap output; never read a spilled result | `agl-slice`, *Reading without filling the context* | The three reads above |
| The scout's `coverage` line | `slice-scout` | A capped report looked the same as a complete one |
| LSP rule repeated in `agl-slice` | `agl-slice` | Main sessions load `rust-compiler` about once in 71 sessions, so its LSP rule never reached them; no LSP calls in the three workers |

Unproven when written: whether the scout's pointers are enough to design from. Watch
`spec-reviewer` design verdicts for spec sections the design did not consider.

## 2026-12-07: the builder's context, and LSP

Measured on the first twelve slices built after #339 to #357 landed. Main sessions: average
context per call 215k to 154k, calls above 200k from 55% to 13%, sessions peaking over 300k
from 26 of 31 to 1 of 21, context read per PR 36M to 13M. The builder took the growth over:
16 runs, 120 to 190 calls each, context from 16k to between 230k and 330k at about 1.6k a
call with no plateau, 20M tokens read per run.

Where a builder's tool results went: shell reads 66% (766 calls, ranges of 200 to 370 lines
were common), Read 9%, `git diff` 6%, cargo, bless and the gate about 10% together. Half of
all calls were single Edits, 68 a run. A fix pass resumed the same context at over 200k.

| Rule | In | Evidence |
| --- | --- | --- |
| Fix pass in a fresh builder | `agl-slice` step 8, `slice-builder` | The resumed builder carried over 200k into every call of the fix pass; a fresh one starts at 16k |
| `partial` hand-back past about 80 calls | `slice-builder`, `agl-slice` step 5 | Context grew linearly, so the second half of a run cost about three times the first. The builder cannot see its context size; a call count is the proxy it has |
| Reading rules written into `slice-builder` | `slice-builder` | They were a pointer to `agl-slice`; builders read ranges four times the limit |
| Independent Edits in one message | `slice-builder` | 750 Edit calls in 11 runs, one per message |

LSP made no calls in any session or subagent. `enabledPlugins` in `settings.json` turns a
plugin on but does not install it: `rust-analyzer-lsp` was never installed, and the tool
answered "No LSP server available for file type: .rs". Each machine needs
`claude plugin install rust-analyzer-lsp@claude-plugins-official` once, and a `rust-analyzer`
on the PATH of the process that starts Claude Code, which devenv's is not: a wrapper that
runs `direnv exec "$PWD" rust-analyzer "$@"` does it.

Unproven when written: that a builder stops at about 80 calls, that a fresh fix-pass builder
finds its way from the diff, and that LSP is used once it answers.

## 2026-12-07: what LSP is for

With the server installed and answering, the next five slices made no LSP calls and never
mentioned it. The one earlier call was `documentSymbol`, after which the builder read the
whole file anyway. The rule "LSP before `rg`" asked for the tool where it loses.

| Operation | Measured on `types/infer.rs` (5,910 lines) |
| --- | --- |
| `documentSymbol` | About 430 lines: every struct field and enum member. `rg -n 'fn '` gives 151 lines |
| `workspaceSymbol` | One line: file, line, owning impl |
| `incomingCalls` on `Walk::quiet` | Three callers with call sites; `rg 'quiet\('` also hits an unrelated `quiet` in `agl-interp` |
| `findReferences` | Four exact positions, the same four `rg` finds |

Callers and references need a position, so they cost two calls where `rg` chains five
searches in one; each call re-sends the context. Of 306 builder searches, 157 were `fn name`
lookups, where `rg` is as good, and 79 were caller or identifier-use searches, where LSP is
exact.

| Rule | In | Evidence |
| --- | --- | --- |
| `rg` for definitions and outlines; LSP for callers before a signature change | `slice-builder`, `rust-reviewer`, `rust-compiler` | The table above. A missed caller is a bug; an extra call is only tokens |
| No LSP rule for the main session or the scout | `agl-slice`, `slice-scout` | Neither changes signatures; the main session has the tool behind a tool search |
| Retry once on "No symbols found" | same three | The server answers that while it indexes, under a minute on this repo |

A server holds about 730 MB, started by a session's first LSP call. Unproven when written:
that builders and reviewers now call it.

## 2026-12-07: the closing reply

A slice session used to end with a free-form summary: what was built, what the reviewers said,
what was deferred, and somewhere in it whether the user had anything to do. With several slice
sessions running side by side, the user had to read each summary to find the one that needed
them.

The reply that ends a slice or a phase is now three lines: `Status`, `Evidence`, `Next step`
(`agl-slice`, *The closing reply*; `handoff` step 4 uses it).

| Choice | Reason |
| --- | --- |
| Four fixed statuses | An open field gets shades ("mostly done", "green apart from…") that have to be read to be understood |
| Evidence is quoted, and named per status | A paraphrase ("gate passes") cannot be checked; the `rc=` lines, a PR link or the failing line can |
| `Next step` says what and when | The user's action is the one thing the reply exists to deliver |
| Nothing after the three lines | Deferred work and reviewer leftovers already have a home that outlives the session: the PR body and the issues |
| Only the closing reply | A question asked mid-session needs an answer in its own shape |

This is about the user's attention, not tokens: closing replies were already a small share of
output. Not measured yet: whether sessions keep to the four statuses, and whether anything the
old summary carried now goes missing from the PR body.

## 2026-12-07: LSP removed

The rule from "what LSP is for" changed nothing. In the three waves after it merged (15 slice
sessions, 33 builder runs, 30 spec-reviewer runs, 15 rust-reviewer runs, 14 scout runs) no
agent made an LSP call or mentioned the tool, against 4,364 `rg` or grep calls. Builders made
64 edits that included a `pub fn name(` line, so the trigger was there (a loose count: it
includes new functions).

It was not a matter of access. A `slice-builder` and a `rust-reviewer` spawned only to probe
the tool both had `LSP` in their callable tools, got "No symbols found" on the first call
while the server indexed, and got correct answers from `workspaceSymbol`, `incomingCalls` and
`findReferences` on the retry. Agents had the tool and the rule and chose `rg`: one call
answers, and the clippy loop reports a caller it missed. No missed caller got past the gate in
those 15 slices.

| Change | Where |
| --- | --- |
| Caller rule names `rg`, with clippy as the backstop | `slice-builder`, `rust-reviewer`, `rust-compiler` |
| `LSP` out of `tools:` | the four agents |
| `ENABLE_LSP_TOOL` unset, `rust-analyzer-lsp` plugin off | `settings.json` |

`rust-analyzer` stays in `devenv.nix` for editors. Two rewrites of a rule that agents do not
follow is the signal to stop: a rule earns its place when the tool wins in the agent's own
loop, not when it is better in principle.

## 2026-12-08: the issue bar (#591)

Waves 17 and 18 closed 10 planned issues and opened 19. Of the 16 that were not planned
slices, nearly all were marked pre-existing and came from a reviewer or a builder probing next
to the slice, for example an `if` join of `W<W<Int>>` arms under a `W<?T>` expectation. Each
review round could open more issues than the slice closed, so the open count could not
converge before gate G1.

| Change | Where |
| --- | --- |
| A finding inside the slice's rule is fixed in the slice, as before | `agl-slice`, *Tracking work in issues* |
| An out-of-slice finding becomes an issue only if it is an unsound accept, a false reject on code a G1 task would plausibly contain, or a blocker for G1 tooling; `g1` if a task hit it | `agl-slice`, `spec-reviewer`, `rust-reviewer` |
| Anything else is one line under "Seen, not filed" in the design note, with no issue | `agl-slice`, `docs/design/README.md` |
| Reviewers do not probe nesting depth, argument-order permutations or generic refinement towers beyond the slice's rule | `spec-reviewer`, `rust-reviewer` |
| An issue filed below the bar anyway gets `post-g1` | `agl-slice`, `docs/open-items.md` |
| A step of gate G2 (speed), or an issue that counts against its bar, gets `g2`, so a session that did not open the issues can list the gate's work with one search | `agl-slice`, `agl-issue`, `docs/open-items.md` |

The bar is tied to G1 on purpose: the three kinds that pass it are the ones that would make a
G1 task wrong or impossible. Not measured yet: a slice run under this text should open no
issue outside the bar. Compare issues opened per wave against waves 17 and 18 with
`scripts/session-stats.py`; once G1 passes, revisit the bar and the `post-g1` backlog.

## 2026-12-09: the docs skill and voice rule

Before this the site had 13 pages and no rule for writing one. A survey of the documentation
of 13 languages (Rust, Go, Swift, Kotlin, TypeScript, Zig, Gleam, Elm, Odin, Aver, Move, Roc,
Unison), read by four subagents from the live pages, found no site that combines a linked
grammar, compiler errors shown beside the code, a page per diagnostic and a page written for
models. The page shapes in `agl-docs` each copy the site that did that one thing best. The
voice rule is adapted from exemplar's `docs-voice.md` and content_buddy's `ui-voice.md`.

| Rule | In | Evidence |
| --- | --- | --- |
| Feature page: problem, form, rules, rejected code with real output, other languages | `agl-docs` 3 | The Rust Book (wrong code, the full error, the fix), the Move Book's abilities page (one heading per variant), Gleam's tour (failing programs on purpose) |
| Diagnostic page: one rejected program, each fix under a heading | `agl-docs` 2 | Rust's error index is the only per-diagnostic documentation among the 13 |
| Grammar: notation defined once, linked productions, lexical then syntactic | `agl-docs` 2 | The Rust Reference and the Kotlin specification link every production; the Go specification defines its own notation; Swift's grammar is unlinked and Zig's sits in an appendix with no prose |
| `llms.txt`: checklist, absent constructs, numbered mistakes | `agl-docs` 2 | Aver's is the only one of the 13 written to be programmed from; 10 of 13 sites have none |
| Every snippet run as a package, output pasted whole | `agl-docs` 4, `docs-voice` | Writing `docs/language/ranges.md`, the first draft of each program was rejected: `let mut`, a missing `return`, a private type in a `pub` signature, `main` without `args`, a prelude name redefined. Single-file `agl check` reported none of the last four and missed a non-exhaustive `match`. Zig compiles every example in its reference and says so on the page |
| Positions on the page match the snippet on the page | `agl-docs` 4 | The same draft showed a fragment with line numbers from a longer file |
| "Not built yet" stated where the reader meets it | `docs-voice` | Roc's tutorial does this; `docs/status.md` listed exhaustiveness as not started while `agl check` reported `match-arms-not-exhaustive` |
| No exclamation marks, no "we", no marketing adjectives | `docs-voice` | exemplar and content_buddy; the Zig reference and the Go specification are the surveyed sites closest to that register |
| Specification cited by section, no internal ids | `docs-voice` | exemplar's rule. Pages written before this rule still say `DOC-SPEC n` |

Unproven when written: the tour, grammar and diagnostic page shapes, which no page uses yet.
The rejected-snippet fence is not tested; `docs_examples.rs` parses accepted snippets only.

## 2026-12-09: building the site with the docs skill

The site went from 14 pages to 65: a tour of 12, 18 feature pages, a grammar page and 17
generated diagnostic pages. Six writers ran in parallel from the skill, one reviewer re-ran
148 snippets, and one fix pass followed.

| Rule | In | Evidence |
| --- | --- | --- |
| Diagnostic pages are generated per area and checked by a test | `agl-docs` 2 | 254 diagnostics; the registry text is what `agl explain` prints, so a page typed by hand is a second copy. The skill's first shape (a page per diagnostic with a rejected program) was not used |
| Link text is the target's H1; a feature page links its tour lesson and back | `agl-docs` 5 | The reviewer found 35 links with a shortened title, 9 of 10 lessons with no link to their feature page and no feature page linking its lesson |
| Run as a package, not from the specification or `agl guide` | `agl-docs` 1, 4 | Pages written before the checker existed had rotted: all four AGL programs on the compare pages and the landing page's example failed `agl check`, `docs/status.md` listed four built steps as not started, and the compare pages said there is no `select`. The reviewer's 23 findings included 9 claims taken from the specification that `agl` contradicts |

Unproven when written: whether pages stay true as `agl` changes. Only accepted snippets are
parsed by a test; rejected snippets and pasted output are checked by nobody after the page
is written.

## 2026-12-09: pages re-run by a test

`crates/agl/tests/docs_output.rs` runs the programs on every page and compares what `agl`
prints with what the page shows.

| Rule | In | Evidence |
| --- | --- | --- |
| Output fence title is the command; hidden directives say the rest | `agl-docs` 4 | 26 of 38 pages passed with no annotation because the writers had already titled output fences `agl check`, `agl run`, `agl test`. With the edit steps, hidden test files and programs shown without output covered, 22 pages carry 91 directives |
| A page that compares nothing fails unless listed | `agl-docs` 4 | The first version of the test passed nine pages with no steps, two of which showed `$ agl` output in untitled fences |
| No blessing for pages | `agl-docs` 6 | A page is prose around its output: new output usually means a sentence is false too. Attributes landing on `main` changed five pages' prose, not only their output |
| `run check` on programs shown without output | `agl-docs` 4 | The compare pages' four AGL programs had failed `agl check` unnoticed since the checker was built |
| Every keyword has descriptive documentation | `agl-docs` 5 | User ruling, 2026-12-09. `select` had a full reference section but no tour lesson, landing mention or `llms.txt` entry. An audit of 46 words found 5 only mentioned (`todo`, `foreign`, `true`, `false`, `Self`). `docs_keywords.rs` reads the word list from the lexer |
| Every command and flag has a page | `agl-docs` 1, 5 | User report, 2026-12-09: the Toolchain tab was one overview and 18 diagnostics pages. Writing the pages found four flags that do nothing and eleven spec queries absent from the binary. `docs_commands.rs` reads the list from `agl --help` |

The test found two pages wrong on its first full run: `modules.md` never showed the
`billing` manifest its program needs, and `capabilities.md` showed `src/api.agli` with no
command that writes it.

Unproven when written: the cost of keeping 38 pages green as slices change diagnostics, and
whether a builder fixes the prose or only pastes the output. The grammar page's one-line
`// ok` and `// rejected:` examples are still checked by nobody.

## 2026-12-11: the issue shape (`agl-issue`)

Issues were written by the session that found them, for the next session. A title led with a
private id (`RC-8r: lambda leaves of an all-leaf if in a call and of select under ?`), and the
first sentence carried provenance and ids before it said what broke. Reproducers with actual
and expected were already good. Nothing stated when the issue was done, so the agent inferred
it and the user could not check a close. The user asked for issues a person can read that
still cost an agent little.

| Change | Where |
| --- | --- |
| One body, two layers: plain sections on top, `## Pointers` below for ids, paths and links | `agl-issue` |
| Title says what is wrong; the id goes last, in parentheses. The duplicate search by id still finds it | `agl-issue`, `docs/open-items.md` |
| `## Done when` is a checklist on every defect and slice | `agl-issue` |
| A ruling's answer is written into `## Default`, so the body alone is enough to read | `agl-issue` |
| 300 words above Pointers, code and tables not counted; point at the record, never copy it | `agl-issue` |
| A script checks the shape before `gh issue create` | `scripts/issue-lint.py`, tests in `scripts/test_issue_lint.py` |
| `agl-slice` and `handoff` point here and no longer carry their own title and body rule | both |

The shape is checked by a script and not left to prose because a rule in a skill is skipped
under load and a failing command is not. GitHub issue forms were left out: agents create
through `gh`, and a form only shapes the web page.

Outside sources agree on the top layer and say nothing on length: GitHub's guidance for its
coding agent asks for a clear problem, acceptance criteria, file pointers and a bounded task,
and a December 2025 study of issues handed to that agent (arXiv 2512.21426) compares merged
with closed work on criteria that include problem clarity, organization and scope. The word limit
is ours, from the 2026-12-07 finding that cost follows context size.

Not measured. Open issues written before this keep their old shape until someone picks them
up; rewrite on pick-up, not in bulk. `test_issue_lint.py` is not run by CI or `verify.sh`. To
check later: tokens spent in a slice's orient step, and how often the user has to ask what an
issue means.

## 2026-12-26: the gate reuses native runs

On 2026-12-26 the gate took 167 minutes over 40 runs, and 142 of them ran tests. In a profile
of one full run, 186 end-to-end tests used 86% of the CPU time and `clang` 52%, mostly on
programs whose LLVM module had not changed.

| Change | Where |
| --- | --- |
| A case of `test_build_suite` or `sim_suite` with the same module, runtime, clang and harness is compared by what it printed before | `crates/agl/tests/common/reuse.rs` |
| Only `verify.sh` turns it on (`AGL_TEST_REUSE`), and says how many cases it reused. CI and `sanitize.sh` build and run every case | `verify.sh`, `rust.yml`, `sanitize.sh` |
| The runtime library holds no path of its checkout, so that worktrees share the runs | `crates/agl-llvm/build.rs` |

The output is kept, not the verdict: a changed interpreter or expected file still fails. Only
a case that passed is kept, and one that fails on a kept run is built again first.

Measured on the two suites alone, on a busy machine: 375 CPU seconds with no reuse, 70 with
every case reused. A change to the runtime rebuilds every case. A program that fails only
sometimes can pass here and fail in CI. `AGL_TEST_REUSE= .claude/scripts/verify.sh` builds
everything. To check later: how many cases a usual gate reuses, from its `native cases:` line.

Later the same day, two more suites left the gate's bill:

| Change | Where |
| --- | --- |
| `gen_suite` (about 200 CPU seconds) runs in CI only: in `test`, and with the full set of seeds in both sanitizer jobs. By hand: `cargo nextest run -p agl --test gen_suite` | `verify.sh` |
| The safe-fix property calls the fixer in its own process, and only on the 128 of 1,085 check cases whose `diagnostics.json` has a safe fix. It started `agl` for every case before | `crates/agl/src/fix.rs`, `fix_suite.rs` |

## 2026-12-27: the environment hook replaces its file

The SessionStart hook in `settings.json` writes `$CLAUDE_ENV_FILE` with `>`, not `>>`. The hook
runs again when a session resumes or its history is condensed, and the file is kept. With `>>`
one long session held 28 copies of the environment, 1.2 MB, and every Bash command failed to
start with `E2BIG`: the file is part of each command line, and macOS allows 1 MB.

A session that is already in that state: keep one copy in
`~/.claude/session-env/<session>/sessionstart-hook-1.sh`, then restart the app.
