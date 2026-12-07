---
name: agl-efficiency
description: Review how efficiently aglet's Claude Code sessions, CI and issue workflow run, and say what to change. Measures tokens, context size, calls, tool mix, gate failures, merge conflicts, CI durations and issue traffic with .claude/scripts/session-stats.py, compares two periods, and ranks changes by measured share. Invoke when the user asks for an efficiency, cost, token-usage or workflow review, or asks whether an earlier workflow change paid off.
---

A review answers two questions: where does the effort go, and did the last changes move it.
Both need two periods side by side. One period alone only describes.

## 1. Measure

```
.claude/scripts/session-stats.py --since <start of the period>            # this period
.claude/scripts/session-stats.py --since <earlier> --until <start>        # the one before
.claude/scripts/session-stats.py ci
.claude/scripts/session-stats.py issues
```

- Pick the boundary at a change you want to judge: the merge time of a workflow PR (`git log --format='%cI %s' -- .claude CLAUDE.md .github`), in UTC.
- The last baseline is in memory (`aglet-efficiency-baseline`). Use it when the earlier transcripts are gone.
- The script reads `~/.claude/projects`, which the sandbox allows; `ci` and `issues` call `gh` and run unsandboxed.
- `--json` gives the same report for a diff. Do not paste either report whole into the answer.

## 2. Read the numbers

Cost is the context a call carries times the number of calls. Almost everything else is small beside it, so start there.

| Number | What it tells you | What moves it |
| --- | --- | --- |
| Average context per call, share of calls above 200k | How much history each call re-reads | Work moved to subagents; shorter sessions; smaller tool results |
| Median calls per session | How long the main loop runs | The `slice-builder` hand-off; batching reads into one call |
| First-call context, main | What a session costs before it does anything: the harness, tools, plugins, skills list | Plugins and servers switched off. Most of it is the harness and cannot be removed |
| Tool result size by kind | What fills the context | Reading by section, quieter commands, `git diff --stat` before a full diff |
| Bash `edit:` kinds against Edit | Files rewritten through the shell, which costs output tokens and can miss silently | The Edit rule in `agl-slice` step 5 |
| Gate failed, by step | Round trips spent on fmt, clippy, tests | `verify.sh` applying fmt; clippy in the loop |
| Fail-then-fix streak length | Retry loops. Near 1 is healthy; 3 and up means guessing | A better brief, a narrower test filter |
| Conflict events and files | Shared files that parallel sessions all edit | Append-only files with `merge=union`; not editing a shared table per slice |
| Skills and subagents | Which process steps really run | Nothing by itself: a skill costs only when loaded |

Usually small, so measure before you spend time on them: the size of the skills, CI time, and issue reading and writing.

## 3. Check before you claim

- **A share is not a saving.** A large share can be mostly fixed cost. State what part of a number the change can reach, and say when that part is unmeasured.
- **Look inside a big bucket** before you blame it. Sample ten commands of the kind (`rg` the transcripts) and read them.
- **Squash merges hide what landed.** To ask whether a branch's work is on `main`, compare content (`git grep -F` for its added lines), not commit ids.
- **A count over a boundary is split by record time**, so a session that runs across the boundary appears in both periods. Its first-call context is counted only in the period where it started.
- Usage is counted once per message id; the transcripts repeat it.

## 4. Report

Lead with the finding, then one table of before and after for the numbers that moved or should have. Then at most five changes, each with the number it targets, how much of that number it can reach, and the file it touches. Say which earlier changes worked, which did not, and which are still unproven.

Changes to skills, scripts and CI go through the Direct lane of `agl-slice`, one PR each. A rule added to a skill or an agent is written in the present tense with no numbers, dates or incidents; its evidence goes in `.claude/README.md`, which no session loads. Repo settings (branch protection, merge methods) and anything account-wide are the user's to approve first.

## 5. Record

Update the baseline in memory with the new period's numbers and what is still unproven. Do not write the numbers into this skill or into the repo: they go stale.
