---
name: handoff
description: End the current aglet phase (a slice designed, a slice built, or a fix pass done). Brings the design note, docs/decisions.md, the GitHub issues for deferred work and rulings, and the README status up to date, commits, and prints the one-line prompt that starts the next phase in a fresh session. Trigger when the user says "hand off", "wrap up this phase" or "end the session", or invokes /handoff.
---

Adapted from heph's `handoff` skill. The next session starts from the repo and its GitHub
issues, and nothing else. Anything that exists only in this conversation is lost, so write it
down now, in the place the next session will read.

## 1. Which phase is ending

| Phase | Where the hand-off lives |
| --- | --- |
| Slice designed (note reviewed, no code yet) | `docs/design/NNN-*.md`, status `reviewed` |
| Slice built (verified, reviewed, committed, PR open) | The design note (status `built`), `docs/decisions.md`, and the README status table only when a whole area changed state (`agl-slice` step 9) |
| Fix pass done | The design note's `## Review` section: each finding fixed (with its sha) or deferred (with its reason and issue) |

## 2. Make the record complete

- **Design note.** Its scope is correct, and its conformance plan names every case. Spec gaps are each resolved, with a row in `docs/decisions.md`. `## Review` holds one verdict line per reviewer per round (see `agl-slice` → *Running reviews*).
- **Deferred work gets an issue.** Each deferred finding has a number in the note and a reason; a finding dropped without a reason gets reported again. Open one GitHub issue per deferred item, and write its `#n` next to the item in the note. Work with no design note (a Direct-lane change) records its deferred findings in the issue alone, never only in a commit body.

  ```
  gh issue create --title "<ID>: <short summary>" --label deferred --label <area> --body-file <file>
  ```

  The body holds the full summary, when it should be done ("Next"), and links to the record on `main` (`https://github.com/koblas/aglet/blob/main/docs/design/NNN-*.md`). Areas: `lexer`, `parser`, `fmt`, `check`, `interp`, `cli`, `conformance`, `examples`, `perf`. Build the body in a file: backticks in `--body "…"` run in the shell. Write design-note finding numbers as "finding 3", not `#3`, which GitHub links to issue 3.
- **A ruling the user needs gets an issue too.** A spec defect or gap keeps its row in `docs/decisions.md` (the record, pinned by a case) and also gets an issue labelled `ruling` plus an area, whose body states the question, the suggested reading and a link to the row.
- **Close what this phase finished.** The PR that finishes an issue says `Fixes #n` in its body, one line per issue, so merging closes it. Partly done: comment on the issue with what is left instead.
- **Check against the sources.** Every `**Spec defect` or `**Spec gap` row in `docs/decisions.md` that is still open has a `ruling` issue, and every design note's `### Deferred` table entry has a `deferred` issue. Run `gh issue list --label <label>` before you create one, so you do not open a duplicate. `docs/open-items.md` is only a pointer to these lists; do not add rows to it.
- **The gate.** `.claude/scripts/verify.sh` exits 0 on the commit you are handing off. Quote its rc lines in the commit body or the note.

**Stop and ask** instead of printing the next step when either of these holds:
- a reviewer BLOCKER is open;
- a choice made this phase weakens an invariant and the user has not ruled on it.

## 3. Save what is worth keeping

- **A fact about the repo or the toolchain that cost time to find** goes in the repo: in the skill it concerns, in `CLAUDE.md`, or in a comment next to the code. Do not put it in memory.
- **Memory** is for the user's preferences.
- **A spec defect** goes in `docs/decisions.md`, in a `ruling` issue and in your report to the user, never into the spec doc.

## 4. Commit, then print the next step

Commit with a Conventional Commit message. End with exactly one line the user can paste into a new session:

```
Implement docs/design/NNN-<slug>.md (spec cache: ~/.cache/agl-spec/language-specification@rev<N>.md)
Run the fix pass in docs/design/NNN-<slug>.md, findings <list>
Design the next slice: DOC-SPEC 15 step <n>, <topic> (#<slice issue>)
```

Do not keep working past the phase boundary in this session.
