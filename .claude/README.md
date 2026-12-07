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
