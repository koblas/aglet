---
name: agl-slice
description: The aglet workflow. Covers how a piece of the AGL bootstrap compiler goes from spec to merged code, through the Direct lane and the Slice lane (orient, design note, design review, conformance cases first, implement, verify, code review, one fix pass, record and commit, open the PR). Invoke before starting any change to the compiler, the conformance suite or the toolchain, and whenever you are unsure how much process a change needs.
---

aglet = **spike**: Rust bootstrap of AGL, must reach gate G1 (DOC-SPEC 15, "Agent handoff notes" section 7) fast. Process light, honest. Every behaviour pinned by conformance case, every guess written down, every change reviewed by someone not author.

## Lanes

Pick lane yourself, state in one line, start.

| Lane | When | Steps |
| --- | --- | --- |
| **Direct** | Tooling, devenv, CI, docs, renames, no-behaviour-change refactors, bug with known fix | Do it → `verify.sh` → `rust-reviewer` if Rust changed → commit → PR (step 10). Bug fix starts with failing test (`pipeline:tdd` describes cycle). Put red output in commit body: regression test never seen failing may not test bug |
| **Slice** | Anything adding/changing language behaviour: spec rule, diagnostic, CLI command | Ten steps below |

No user pauses in either lane, two exceptions:
- **Editing the spec doc.** Ask first.
- **Breaking an invariant.** Change would break any of INV-1 to INV-12 → stop, ask. That = redesign, not fix (handoff notes, section 2).

## One session per slice

Session does one slice, ends when PR open and green. Context grows every call; carrying one slice's history into next costs on every later call. Rulings arriving after PR opens applied same session only if they touch that PR; next slice starts fresh session from `handoff` prompt.

## The Slice lane

Slice = one step, or part of one, of DOC-SPEC 15 build order (1 lexer, parser, formatter; 2 names and types; 3 pure interpreter and `agl test`; etc.). Small enough to review in one sitting: ~one spec subsection or one error-code family.

1. **Orient, through a scout.** Read slice's issues yourself, one call (*Tracking work in issues* has form); ensure spec cache at doc's current rev (`agl-spec`). Spawn `slice-scout` with brief under *Handing off the reading*. It reads spec, `docs/decisions.md`, earlier notes, code, nearby cases; returns pointers + verbatim rule text. Don't do that reading here: every later call would carry it. After report, open only ranges needed to design, per *Reading without filling the context*. Check each relied-on spec quote against cache; scout locates, rule reading is yours. List rules and error codes slice owns. Skip scout when slice = one rule in one module already open.
2. **Design note.** Slice adding module, data structure, public API between crates, or choice spec leaves open gets `docs/design/NNN-<slug>.md`, from template in `docs/design/README.md`. `NNN` = GitHub issue number slice starts from (`docs/design/341-<slug>.md` for #341); slice without issue opens one first (`--label slice`). Never take next number in directory or reserve one. Max one page: scope, data types, error recovery, spec gaps + choice for each, planned conformance cases. Slice with none of these skips note, says so in one line.
3. **Design review.** Spawn `spec-reviewer` on note (`mode: design`). Fix every BLOCKER and MAJOR before code. Wrong design cheapest to fix here.
4. **Conformance first.** Write cases in DOC-SPEC 15 layout (`conformance/<kind>/XNNN-name/`, decision C-4): ≥1 accepting + ≥1 rejecting case per rule and per error code. Get numbers from `.claude/scripts/next-case.sh <kind> <0|1> [count]` — prints lowest numbers unused here, on `main`, or any pushed branch. Never reserve range. Merge from `main` brings case with your number → keep both: whole name `XNNN-name` names case (decision C-6). Cite case by whole name. Don't bless expected files yet; slice red now.
5. **Implement, in a subagent.** Commit note + red cases (`wip: cases`), spawn `slice-builder` with brief under *Handing off the build*. It writes Rust, blesses expected files, runs gate, commits. No edit-and-test loop in this session. While it runs, touch nothing in working tree. Build here only if change = few lines in one file. Reports `blocked` → settle question (note, decision, ruling issue), then `SendMessage` same builder. Reports `partial` → spawn fresh builder with continuation brief; no `SendMessage`.
6. **Read what was blessed.** Builder blessed with `UPDATE_EXPECT=1 cargo test --test conformance`. Read every new/changed expected file as reviewer, from `git diff <base>..HEAD -- conformance`; check report's "changed outside the slice" and "departures from the note" lines against diff. Blessed cascade, wrong span, unfixable fix = bug, not baseline: send back to builder.
7. **Verify.** Run `.claude/scripts/verify.sh` once yourself, report its `rc=` lines; builder's report = claim, not gate. Every line must be `rc=0`. Script applies `cargo fmt` itself, names rewritten files; commit them. Don't run `cargo fmt` as own step first.
8. **Code review.** Spawn `spec-reviewer` (`mode: diff`) + `rust-reviewer` in parallel on diff since slice start. One fix pass over BLOCKER/MAJOR findings: spawn fresh `slice-builder` with fix-pass brief under *Handing off the build* (no `SendMessage` to builder that built), re-run `verify.sh`. Reviewer returns ≤3 MINOR findings, each with stated cost. Each: fix or defer to `deferred` issue (see *Tracking work in issues*) and list in commit body. Max two rounds: second runs only if fix pass changed design or ruling changed code, covers only fix commits, reports only BLOCKER/MAJOR. Still open after round two → `deferred` issue, or user if BLOCKER.
9. **Record and commit.**
   - Record each spec-open choice in `docs/decisions.md` with pinning case. Candidates for DOC-SPEC 16; don't write into spec doc. Add rows or section; don't rewrite/reorder existing (file merges by union).
   - Edit `README.md` status table only when slice changes state of whole build-order area (row goes not built → done). What slice built lives in design note and PR.
   - Commit with Conventional Commit message, e.g. `feat(lexer): ...` or `fix(parser): ...`.
10. **Open the PR.** One PR per slice, based on `main`. Never stack PRs: squash-merge into stack branch never reaches `main`. Slice too big for one PR → sequential PRs, each opened after previous merged. Squash to one commit, subject matches PR title (`.claude/rules/git.md`), `Fixes #n` lines in body, then read `gh pr checks <n>` once, report every check. Hook (`.claude/scripts/guard.py`) blocks `gh pr create` unless `verify.sh` passed on exact tree being opened: run gate after last change, commit, open PR in own call. Also blocks `gh pr merge` and edits to release-please files. Check failing or never starting (`startup_failure`) reported, not ignored. Never merge.

## Tracking work in issues

Open work lives in GitHub issues on `koblas/aglet`, not file. `docs/open-items.md` only defines labels.

- **Pick up.** Slice or fix starts from issue when one exists: `slice` for planned checker slices, `deferred` for put-off work. Read issue + linked records.
- **Defer.** Work either lane puts off (unfixed MINOR, case needing later slice) gets issue, written and created as `agl-issue` says (title, body sections, lint). Design note also lists it with `#n`.
- **Bar for new issues.** Finding inside slice's own rule → fixed in slice (or deferred MINOR, step 8). Finding outside it (pre-existing, next to slice) → issue only if one of: unsound accept; false reject on code G1 task would plausibly contain; blocker for G1 tooling. Label it `g1` too when G1 task hit it. Any other out-of-slice finding → one line under design note's `## Seen, not filed` (no note: PR body), no issue. Issue filed below bar anyway gets `post-g1`.
- **Rulings.** Spec defect/gap user must rule on → row in `docs/decisions.md` + issue labelled `ruling`, in `agl-issue`'s ruling shape.
- **Finish.** PR completing issue says `Fixes #n` in body, one line per issue.
- Check duplicate before opening issue, one search: `gh issue list --state open --search "<code or id>" --json number,title,labels --jq '.[] | "\(.number) \([.labels[].name] | join(",")) \(.title)"'`.
- Labels fixed; don't run `gh label list`. Kinds: `deferred`, `ruling`, `slice`. Gate: `g1`, `post-g1`, `g2` (step of gate G2 Speed, or issue that counts against its bar; `gh issue list --label g2` = that gate's work queue). Areas: `lexer`, `parser`, `fmt`, `check`, `interp`, `cli`, `conformance`, `examples`, `perf`.
- Read issue once, as `gh issue view <n> --json title,body,labels --jq '.title, .body'`. Add `comments` to fields only when ruling given in comment.

## Handing off the reading

Scout knows nothing of this conversation:

```
Slice: <name>
Issues: #<n>, #<n>
Spec: DOC-SPEC <sections>, cache ~/.cache/agl-spec/<tab>@rev<N>.md (notes tab cache: <file or none>)
Codes and keywords: <E-codes, type and function names, spec terms from the issues>
Crates likely touched: <from the issues>
Already known: <what you need no pointer for>
```

Answers in fixed shape, ≤700 words: `coverage` line, then issues, spec quotes with line numbers, decision rows, earlier notes, code pointers, codes, cases, disagreements, not found. Read `coverage` first. `partial` names what left out and why; before design, `SendMessage` same scout for design-relevant parts (still holds what it read); heading marked `(+N more)` ≠ whole list. Report without `coverage` line incomplete: ask.

## Reading without filling the context

Applies to you, scout, builder.

- **Outline, then a range.** `rg -n '^#' <note or spec>`, `rg -n 'fn |struct |enum ' <file>` first; then `sed -n 'a,bp'` for needed part, ≤80 lines. Never `cat` design note, source file, or case directory.
- **Cap what a command prints.** `| cut -c1-220` on `rg`, `| head -40` per file in loop, `| tail -40` on build.
- **Never read a spilled result.** Output cut off or saved to file for size → run narrower command. Reading saved file pays for same text twice.
- **Several reads in one call.** Each call re-sends whole context.

## Handing off the build

Builder knows nothing of this conversation. Brief = whole hand-off:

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

Don't paste note or spec into brief; builder reads files. Returns report ≤400 words with commit to check.

Builder reports `partial` → fresh builder, same brief plus:

```
Continue from: <short sha of the last builder's commit>
Green already: <cases>
Still red: <cases>
From the last builder: <its "for the next builder" lines, verbatim>
```

Fix pass → fresh builder:

```
Fix pass: <slice> (#<issue>)
Note: docs/design/NNN-<slug>.md
Diff: <base sha>..<head sha>
Findings, fix each:
  <severity> <file:line> <finding, with its failing input, verbatim from the reviewer>
Not to fix: <findings deferred or rejected, so it leaves them>
```

## Running reviews

Reviewer told only "review this" re-reads whole codebase. One shared brief pinned to fixed commits keeps reviews cheap, stops reviewers tripping over each other.

**Pin the subject.**
- Design review: subject = note.
- Code review: subject = `<base-sha>..<head-sha>`, never branch name, never live tree. Commit slice (WIP fine) before review.
- Reviewers read code with `git show <head>:<path>` and `git diff <base>..<head> -- <path>`; working tree may change under them.

**One brief.** Paste same brief into every reviewer at a stage, then add each reviewer's lane + question:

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

Give diffstat, not diff: reviewer reads lines it needs. Don't pass own conclusions about code.

**Lanes.**
- `spec-reviewer` owns fidelity: rules, codes, invariants, recorded choices, suite coverage per rule.
- `rust-reviewer` owns robustness, simplicity, performance, test quality.

Finding raised in both lanes = brief lanes unclear.

**Run.**
- Spawn both reviewers in one message, parallel.
- Second round same slice: `SendMessage` round-one reviewer with delta + new head. No fresh spawn. No third round (step 8).
- While they run, fix only what neither reviewer covers.

**Record.** Append verdicts to design note's `## Review` section (create if missing), one line per reviewer:

```
- spec-reviewer (review, <short sha>): fix-then-ship — 3 MAJOR fixed in <sha>, 1 MINOR deferred (#18)
- rust-reviewer (review, <short sha>): ship
```

`#18` = GitHub issue deferred finding went to.

BLOCKER fixed before commit, or overruled with stated reason user agrees to. `rethink` verdict goes to user.

**Models.** Set in agents' frontmatter:
- `spec-reviewer` on Opus: tracing rules across large spec = deep work.
- `rust-reviewer` on Sonnet.
- `slice-builder` on Opus: wrong implementation costs review round, more than model.

Ad-hoc subagent gets cheapest fitting model:
- `model: "haiku"` for locating code, listing callers, summarising file.
- `model: "sonnet"` for mechanical edits, well-specified fixes.

Opus for design and spec interpretation only.

## Done means

- `verify.sh` exits 0.
- Every rule and code in slice has accepting + rejecting case.
- No reviewer BLOCKER or MAJOR open.
- Each spec-open choice recorded.
- Work committed, PR against `main` open, checks reported.

"Tests pass" alone ≠ done. End session at phase boundary → use `handoff`.

## The closing reply

Reply that ends slice or phase = exactly these three lines, nothing after. Answers to questions mid-session keep their own shape.

```
Status: ready to merge | handed off | needs ruling | blocked
Evidence: <see below>
Next step: <one sentence: what the user does and when. "Nothing to do" if nothing>
```

- **Status**: one of the four, no other words. `ready to merge` = every line under *Done means* holds and no check failing. `handed off` = phase ended before PR, next session continues. `needs ruling` = spec question only user settles. `blocked` = anything else stopping work, failing or never-starting check included.
- **Evidence**: checkable, quoted not paraphrased. `ready to merge` → PR link + gate's `rc=` lines + check counts. `handed off` → commit + note path. `needs ruling` → issue link + rule text in question. `blocked` → exact failing line.
- **Next step**: names the action and its moment ("Merge … once the two pending checks pass"). `handed off` → the `handoff` prompt for next session, in backticks.
- Anything else worth telling (deferred issues opened, MINOR left, departures from note) goes in PR body or issue before reply, never as fourth line.
