---
name: agl-slice
description: The aglet workflow. Covers how a piece of the AGL bootstrap compiler goes from spec to merged code, through the Direct lane and the Slice lane (orient, design note, design review, conformance cases first, implement, verify, code review, one fix pass, record and commit, open the PR). Invoke before starting any change to the compiler, the conformance suite or the toolchain, and whenever you are unsure how much process a change needs.
---

aglet is a **spike**: a Rust bootstrap of AGL that has to reach gate G1 (DOC-SPEC 15, and
"Agent handoff notes" section 7) quickly. Keep the process light, and keep it honest. Every
behaviour is pinned by a conformance case, every guess is written down, and every change is
reviewed by someone other than its author.

## Lanes

Choose the lane yourself, say it in one line, and start.

| Lane | When | Steps |
| --- | --- | --- |
| **Direct** | Tooling, devenv, CI, docs, renames, refactors with no behaviour change, a bug with a known fix | Do it → `verify.sh` → `rust-reviewer` if Rust changed → commit → PR (step 10). A bug fix starts with a failing test (`pipeline:tdd` describes the cycle). Put its red output in the commit body: a regression test that was never seen failing may not test the bug |
| **Slice** | Anything that adds or changes language behaviour: a spec rule, a diagnostic, a CLI command | The ten steps below |

There are no user pauses in either lane, with two exceptions:
- **Editing the spec doc.** Ask first.
- **Breaking an invariant.** If a change would break any of INV-1 to INV-12, stop and ask. A change like that is a redesign, not a fix (handoff notes, section 2).

## One session per slice

A session does one slice and ends when its PR is open and green. Context grows with every
call, and a session that carries one slice's history into the next pays for it on every
later call. Rulings that come back after the PR opens are applied in the same session only
when they touch that PR; the next slice starts in a fresh session from the `handoff` prompt.

## The Slice lane

A slice is one step, or a part of one step, of the DOC-SPEC 15 build order (1 lexer, parser and formatter; 2 names and types; 3 the pure interpreter and `agl test`; and so on). Make it small enough to review in one sitting: about one spec subsection, or one family of error codes.

1. **Orient, through a scout.** Read the slice's issues yourself, in one call (*Tracking work in issues* has the form), and make sure the spec cache is at the doc's current rev (`agl-spec`). Then spawn `slice-scout` with the brief under *Handing off the reading*. It reads the spec, `docs/decisions.md`, earlier notes, the code and the nearby cases, and returns pointers and verbatim rule text. Do not do that reading here: measured on three slices, it added 50k to 95k tokens that every later call then carried. After the report, open only the ranges you need to design, by the rules under *Reading without filling the context*. Check each spec quote you rely on against the cache; the scout locates, and the reading of a rule is yours. List the rules and error codes the slice owns. Skip the scout when the slice is one rule in one module you already have open.
2. **Design note.** A slice that adds a module, a data structure, a public API between crates, or a choice the spec leaves open gets `docs/design/NNN-<slug>.md`, from the template in `docs/design/README.md`. `NNN` is the number of the GitHub issue the slice starts from (`docs/design/341-<slug>.md` for #341); a slice with no issue opens one first (`--label slice`). Do not take the next number in the directory, and do not write claim files to reserve one: two sessions that start together pick the same next number, and GitHub hands out issue numbers one at a time. Notes 001 to 069 were numbered in sequence and keep their names. Keep it to a page: what is in scope, the data types, how errors recover, the spec gaps and the choice made for each, and the conformance cases planned. A slice with none of these skips the note and says so in one line.
3. **Design review.** Spawn `spec-reviewer` on the note (`mode: design`). Fix every BLOCKER and MAJOR before you write code. This step is the cheap one. A wrong design found after implementation costs about ten times as much.
4. **Conformance first.** Write the cases in the layout DOC-SPEC 15 gives (`conformance/<kind>/XNNN-name/`, decision C-4): at least one accepting and one rejecting case per rule and per error code. Take the numbers from `.claude/scripts/next-case.sh <kind> <0|1> [count]`, which prints the lowest numbers no case uses here, on `main` or on any pushed branch. Do not reserve a range and do not write claim files. If a merge from `main` brings a case with a number you used, keep both: the whole name `XNNN-name` names a case (decision C-6), and renaming one churns every file that cites it. Cite a case by its whole name. Do not bless the expected files yet; the slice is red now.
5. **Implement, in a subagent.** Commit the note and the red cases (`wip: cases`), then spawn `slice-builder` with the brief under *Handing off the build*. It writes the Rust, blesses the expected files, runs the gate and commits. Do not run the edit-and-test loop in this session: each of its calls would re-send the whole design conversation, and it is where most of a slice's calls are. While it runs, do nothing that touches the working tree. Build here only when the change is a few lines in one file. If it reports `blocked`, settle the question (the note, a decision, a ruling issue), then `SendMessage` the same builder; do not spawn a second one.
6. **Read what was blessed.** The builder blessed with `UPDATE_EXPECT=1 cargo test --test conformance`. Read every new or changed expected file as a reviewer would, from `git diff <base>..HEAD -- conformance`, and check the report's "changed outside the slice" and "departures from the note" lines against the diff. A blessed cascade, a wrong span or an unfixable fix is a bug, not a baseline: send it back to the builder.
7. **Verify.** Run `.claude/scripts/verify.sh` once yourself and report its `rc=` lines; the builder's report is a claim, not the gate. Every line must be `rc=0`. The script applies `cargo fmt` itself and names the files it rewrote; commit them, and do not run `cargo fmt` as a step of your own first.
8. **Code review.** Spawn `spec-reviewer` (`mode: diff`) and `rust-reviewer` in parallel on the diff since the slice started. Do one fix pass over their BLOCKER and MAJOR findings: `SendMessage` the findings to the same `slice-builder`, which still holds the code in context, then re-run `verify.sh`. A reviewer returns at most three MINOR findings, each with a stated cost. For each, either fix it or defer it to a `deferred` issue (see *Tracking work in issues*) and list it in the commit body. At most two rounds: a second runs only if the fix pass changed the design or a ruling changed the code, covers only the fix commits, and reports only BLOCKER and MAJOR. Anything still open after round two is a `deferred` issue, or goes to the user if it is a BLOCKER.
9. **Record and commit.**
   - Record each choice the spec left open in `docs/decisions.md`, with the case that pins it. These are candidates for DOC-SPEC 16; do not write them into the spec doc.
   - Record each choice by adding rows or a section; do not rewrite or reorder what is there. `.gitattributes` merges the file by union, so two slices that both append never conflict.
   - Leave the status table in `README.md` alone unless the slice changes the state of a whole build-order area (a row goes from not built to done). Every slice used to add a sentence to the same row, which made the table the main source of merge conflicts. What a slice built is in its design note and its PR.
   - Commit with a Conventional Commit message, for example `feat(lexer): ...` or `fix(parser): ...`.
10. **Open the PR.** One PR per slice, based on `main`. Never stack PRs: a squash-merge into a stack branch never reaches `main`. A slice too big for one PR splits into sequential PRs, each opened after the one before it has merged. Squash to one commit whose subject matches the PR title (`.claude/rules/git.md`), put `Fixes #n` lines in the body, then read `gh pr checks <n>` once and report every check. A hook (`.claude/scripts/guard.py`) blocks `gh pr create` unless `verify.sh` passed on exactly the tree being opened, so run the gate after the last change, commit, and open the pull request in a call of its own. It also blocks `gh pr merge` and edits to the release-please files. A check that fails or never starts (`startup_failure`) is reported, not ignored. Never merge.

## Tracking work in issues

Open work lives in GitHub issues on `koblas/aglet`, not in a file. `docs/open-items.md` only says what the labels mean.

- **Pick up.** A slice or a fix starts from an issue when there is one: `slice` for planned checker slices, `deferred` for put-off work. Read the issue and the records it links.
- **Defer.** Work either lane puts off (a MINOR left unfixed, a case that needs a later slice) gets an issue: `gh issue create --title "<ID>: <summary>" --label deferred --label <area> --body-file <file>`. The body has the full summary, when to do it, and links to the record on `main`. A design note also lists it, with its `#n`. The `handoff` skill has the details.
- **Rulings.** A spec defect or gap the user must rule on gets a row in `docs/decisions.md` and an issue labelled `ruling`.
- **Finish.** The PR that completes an issue says `Fixes #n` in its body, one line per issue.
- Check for a duplicate before you open an issue, with one search: `gh issue list --state open --search "<code or id>" --json number,title,labels --jq '.[] | "\(.number) \([.labels[].name] | join(",")) \(.title)"'`.
- The labels are fixed, so do not run `gh label list`. Kinds: `deferred`, `ruling`, `slice`. Areas: `lexer`, `parser`, `fmt`, `check`, `interp`, `cli`, `conformance`, `examples`, `perf`.
- Read an issue once, as `gh issue view <n> --json title,body,labels --jq '.title, .body'`. Add `comments` to the fields only when a ruling was given in a comment.

## Handing off the reading

The scout knows nothing of this conversation:

```
Slice: <name>
Issues: #<n>, #<n>
Spec: DOC-SPEC <sections>, cache ~/.cache/agl-spec/<tab>@rev<N>.md (notes tab cache: <file or none>)
Codes and keywords: <E-codes, type and function names, spec terms from the issues>
Crates likely touched: <from the issues>
Already known: <what you need no pointer for>
```

It answers in a fixed shape of at most 700 words: a `coverage` line, then issues, spec
quotes with line numbers, decision rows, earlier notes, code pointers, codes, cases,
disagreements, not found. Read `coverage` first. `partial` names what was left out and why;
before you design, `SendMessage` the same scout for the parts that bear on the design (it
still holds what it read), and do not treat a heading marked `(+N more)` as the whole list.
A report with no `coverage` line is not complete: ask.

## Reading without filling the context

These hold for you, the scout and the builder. Each one is a hit seen in a real session.

- **Outline, then a range.** `rg -n '^#' <note or spec>`, `rg -n 'fn |struct |enum ' <file>` or the LSP tool's symbols first; then `sed -n 'a,bp'` for the part you need, 80 lines at most. Never `cat` a design note, a source file or a case directory (one earlier note: 14k characters).
- **Find code with the LSP tool** (definition, references, symbols) before `rg` and `sed -n`.
- **Cap what a command prints.** `| cut -c1-220` on `rg`, `| head -40` per file in a loop, `| tail -40` on a build (a loop over case files: 23k characters).
- **Never read a spilled result.** When output is cut off or saved to a file for being too large, run a narrower command. Reading the saved file pays for the same text twice (one read: 38k characters).
- **Several reads in one call.** Each call re-sends the whole context.

## Handing off the build

The builder knows nothing of this conversation. Its brief is the whole hand-off:

```
Slice: <name> (#<issue>)
Note: docs/design/NNN-<slug>.md (reviewed at <short sha>)
Base: <short sha of the wip: cases commit>
Spec: DOC-SPEC <sections>, cache ~/.cache/agl-spec/<tab>@rev<N>.md; pitfalls IMP-<n>
Cases, all red now: <conformance paths>
Codes owned: <E-codes, with the rule each one enforces in a phrase>
Where it goes: <crates and modules, from the note>
Decided already: <choices from the note and decisions.md the code must follow>
Out of scope: <what a later slice does>
```

Do not paste the note or the spec into the brief; the builder reads the files. What comes
back is a report of at most 400 words with a commit to check.

## Running reviews

The approach is adapted from heph's `board` skill. A reviewer told only "review this" re-reads
the whole codebase. One shared brief, pinned to fixed commits, keeps reviews cheap and keeps
them from tripping over each other.

**Pin the subject.**
- At design review, the subject is the note.
- At code review, the subject is `<base-sha>..<head-sha>`, never a branch name and never the live tree. Commit the slice (a WIP commit is fine) before reviewing.
- Reviewers read code with `git show <head>:<path>` and `git diff <base>..<head> -- <path>`, because the working tree may change under them.

**One brief.** Paste the same brief into every reviewer at a stage, then add each reviewer's lane and question:

```
Stage: design | review
Subject: <docs/design/NNN-*.md> | Base: <sha> Head: <sha> (<N> files, +A/-B)
Spec: DOC-SPEC <sections>; pitfalls IMP-<n>; decisions <ids>
Already verified on <head>: verify.sh rc=0 (<N> tests) — do not re-run
What it does: <two or three sentences>
Files that matter: <paths, with line ranges when the change is local>
Decided already: <settled choices, not to be reopened>
Prior verdicts: <round 2+ only, from the note's Review section>
Scratch: $TMPDIR/review-<agent>-<short head>/ (yours alone)
Your lane: <what this reviewer owns; what belongs to the other one>
Your question: <the specific thing to judge>
Answer: verdict, then ranked findings with file:line and a failing input. About 600 words at most.
```

Give the diffstat, not the diff: the reviewer reads the lines it needs. Do not pass on your own
conclusions about the code.

**Lanes.**
- `spec-reviewer` owns fidelity: rules, codes, invariants, recorded choices and suite coverage per rule.
- `rust-reviewer` owns robustness, simplicity, performance and test quality.

A finding raised in both lanes means the lanes in the brief were unclear.

**Run.**
- Spawn both reviewers in one message so they run in parallel.
- For a second round on the same slice, `SendMessage` the reviewer from round one with the delta and the new head. Do not spawn a fresh one. There is no third round (step 8).
- While they run, fix only what neither reviewer covers.

**Record.** Append the verdicts to the design note's `## Review` section (create it if missing), one line per reviewer:

```
- spec-reviewer (review, <short sha>): fix-then-ship — 3 MAJOR fixed in <sha>, 1 MINOR deferred (#18)
- rust-reviewer (review, <short sha>): ship
```

`#18` is the GitHub issue the deferred finding went to.

A BLOCKER is fixed before commit, or overruled with a stated reason the user agrees to. A `rethink` verdict goes to the user.

**Models.** The models are set in the agents' frontmatter:
- `spec-reviewer` runs on Opus, because tracing rules across a large spec is the deep work.
- `rust-reviewer` runs on Sonnet.
- `slice-builder` runs on Opus: a wrong implementation costs a review round, which costs more than the model.

Give any ad-hoc subagent the cheapest model that fits:
- `model: "haiku"` for locating code, listing callers or summarising a file.
- `model: "sonnet"` for mechanical edits and well-specified fixes.

Keep Opus for design and for spec interpretation.

## Done means

- `verify.sh` exits 0.
- Every rule and every code in the slice has an accepting and a rejecting case.
- No reviewer BLOCKER or MAJOR is open.
- Each choice the spec left open is recorded.
- The work is committed, and its PR against `main` is open with its checks reported.

"Tests pass" alone is not done. To end a session at a phase boundary, use `handoff`.
