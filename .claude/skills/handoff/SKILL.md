---
name: handoff
description: End the current aglet phase (a slice designed, a slice built, or a fix pass done). Brings the design note, docs/decisions.md, docs/open-items.md and the README status up to date, commits, and prints the one-line prompt that starts the next phase in a fresh session. Trigger when the user says "hand off", "wrap up this phase" or "end the session", or invokes /handoff.
---

Adapted from heph's `handoff` skill. The next session starts from the repo and nothing else.
Anything that exists only in this conversation is lost, so write it down now, in the place the
next session will read.

## 1. Which phase is ending

| Phase | Where the hand-off lives |
| --- | --- |
| Slice designed (note reviewed, no code yet) | `docs/design/NNN-*.md`, status `reviewed` |
| Slice built (verified, reviewed, committed) | The design note (status `built`), `docs/decisions.md` and the README status table |
| Fix pass done | The design note's `## Review` section: each finding fixed (with its sha) or deferred (with its reason) |

## 2. Make the record complete

- **Design note.** Its scope is correct, and its conformance plan names every case. Spec gaps are each resolved, with a row in `docs/decisions.md`. `## Review` holds one verdict line per reviewer per round (see `agl-slice` → *Running reviews*).
- **Open items.** List only real questions, each marked "for the user" or "for the next slice".
- **Deferred findings.** Each has a number in the note and a reason. A finding dropped without a reason gets reported again. Work with no design note (a Direct-lane change) records its deferred findings next to the work, for example in that directory's README, never only in a commit body.
- **The index.** `docs/open-items.md` lists every open item in the repo, one row each, pointing to the record that holds the detail. Add a row for each spec defect or gap, deferred finding and open question this phase opened, and remove the rows this phase closed. Spec defects and gaps are owner `user`; deferred work is owner `slice`. Check it against its sources: every `**Spec defect` or `**Spec gap` row in `docs/decisions.md`, every design note's `### Deferred` table, and any README open-items table.
- **The gate.** `.claude/scripts/verify.sh` exits 0 on the commit you are handing off. Quote its rc lines in the commit body or the note.

**Stop and ask** instead of printing the next step when either of these holds:
- a reviewer BLOCKER is open;
- a choice made this phase weakens an invariant and the user has not ruled on it.

## 3. Save what is worth keeping

- **A fact about the repo or the toolchain that cost time to find** goes in the repo: in the skill it concerns, in `CLAUDE.md`, or in a comment next to the code. Do not put it in memory.
- **Memory** is for the user's preferences.
- **A spec defect** goes in `docs/decisions.md`, in `docs/open-items.md` and in your report to the user, never into the spec doc.

## 4. Commit, then print the next step

Commit with a Conventional Commit message. End with exactly one line the user can paste into a new session:

```
Implement docs/design/NNN-<slug>.md (spec cache: ~/.cache/agl-spec/language-specification@rev<N>.md)
Run the fix pass in docs/design/NNN-<slug>.md, findings <list>
Design the next slice: DOC-SPEC 15 step <n>, <topic>
```

Do not keep working past the phase boundary in this session.
