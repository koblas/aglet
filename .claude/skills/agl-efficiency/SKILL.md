---
name: agl-efficiency
description: Review how efficiently aglet's Claude Code sessions, CI and issue workflow run, and say what to change. Measures tokens, context size, calls, tool mix, gate failures, merge conflicts, CI durations and issue traffic with .claude/scripts/session-stats.py, compares two periods, and ranks changes by measured share. Invoke when the user asks for an efficiency, cost, token-usage or workflow review, or asks whether an earlier workflow change paid off.
---

Review answers two questions: where effort go, did last changes move it.
Both need two periods side by side. One period alone only describes.

## 1. Measure

```
.claude/scripts/session-stats.py --since <start of the period>            # this period
.claude/scripts/session-stats.py --since <earlier> --until <start>        # the one before
.claude/scripts/session-stats.py ci
.claude/scripts/session-stats.py issues
```

- Boundary = change you want to judge: merge time of workflow PR (`git log --format='%cI %s' -- .claude CLAUDE.md .github`), UTC.
- Last baseline in memory (`aglet-efficiency-baseline`). Use when earlier transcripts gone.
- Script reads `~/.claude/projects` (sandbox allows); `ci` and `issues` call `gh`, run unsandboxed.
- `--json` gives same report for diff. Never paste either report whole into answer.

## 2. Read the numbers

Cost = context per call × number of calls. Almost all else small beside it. Start there.

| Number | What it tells you | What moves it |
| --- | --- | --- |
| Avg context per call, share of calls >200k | How much history each call re-reads | Work moved to subagents; shorter sessions; smaller tool results |
| Median calls per session | How long main loop runs | `slice-builder` hand-off; batching reads into one call |
| First-call context, main | Session cost before doing anything: harness, tools, plugins, skills list | Plugins and servers off. Most is harness, not removable |
| Tool result size by kind | What fills context | Read by section, quieter commands, `git diff --stat` before full diff |
| Bash `edit:` kinds vs Edit | Files rewritten via shell: costs output tokens, can miss silently | Edit rule in `agl-slice` step 5 |
| Gate failed, by step | Round trips on fmt, clippy, tests | `verify.sh` applying fmt; clippy in loop |
| Fail-then-fix streak length | Retry loops. Near 1 healthy; 3+ = guessing | Better brief, narrower test filter |
| Conflict events and files | Shared files parallel sessions all edit | Append-only files with `merge=union`; no shared-table edit per slice |
| Skills and subagents | Which process steps really run | Nothing alone: skill costs only when loaded |

Usually small, measure before spending time: skill size, CI time, issue reading/writing.

## 3. Check before you claim

- **Share ≠ saving.** Big share can be mostly fixed cost. State what part change can reach; say when that part unmeasured.
- **Look inside big bucket** before blaming. Sample ten commands of that kind (`rg` transcripts), read them.
- **Squash merges hide what landed.** To check branch work on `main`, compare content (`git grep -F` for added lines), not commit ids.
- **Count over boundary split by record time** — session spanning boundary appears in both periods. First-call context counted only in period where it started.
- Usage counted once per message id; transcripts repeat it.

## 4. Report

Lead with finding, then one before/after table for numbers that moved or should have. Then max five changes, each with target number, how much of it reachable, file touched. Say which earlier changes worked, which not, which still unproven.

Changes to skills, scripts, CI go through Direct lane of `agl-slice`, one PR each. Rule added to skill or agent: present tense, no numbers, dates, incidents; evidence goes in `.claude/README.md` (no session loads it). Repo settings (branch protection, merge methods) and anything account-wide need user approval first.

## 5. Record

Update baseline in memory with new period numbers + what still unproven. Never write numbers into this skill or repo: they go stale.