# The G3 harness

`loop.py` gives a model one of the change tasks in `../tasks/`, on a fresh copy of one version of the
program, and scores the result with `../tasks/tasks.py`. Nothing here is a gate run by itself: the gate
is run once, on the held-out set, when the owner says so.

```bash
cargo build --release -p agl
python3 g3/harness/loop.py run --model stub:reference 19                  # no model: checks the pipeline
python3 g3/harness/loop.py run --model claude-opus-5-6,claude-sonnet-5-6 06 07 13 19 25
python3 g3/harness/loop.py summary DIR
```

It needs `agl`, Go and Rust, and for a real model Claude Code with a login. It uses G1's isolated
`claude -p` (`g1/harness/README.md` says what that cuts off). Results go outside the repository, to
`~/.cache/aglet-bench/runs/`, or to `--out DIR`. The same command with the same `--out` goes on where it
stopped. `--budget` (50 USD) stops it from starting more runs. The cost is what the API would charge; a
subscription is not billed it. `--set DIR` takes the tasks from another directory, such as `../harder`.

## Rival languages

`--lang blood,moonbit` runs the same tasks in two more new languages, for the round of languages in Gate 4. The repository
does not hold what they need. `G3_RIVALS` (`~/.cache/aglet-bench/rivals` when unset) has a directory for each:

| Entry | What |
| --- | --- |
| `program/` | The frozen version of the program |
| `guide.md` | The guide that the language ships for agents, put into the system prompt as AGL's is. Blood: `skills/blood/SKILL.md` at v0.0.30. MoonBit: `skills/moonbit-agent-guide/SKILL.md` of moonbitlang/skills |
| `toolchain/` | The unpacked toolchain: `blood`, or `bin/moon` with `bin/moonrun`, used as `MOON_HOME` |

Tasks 19 to 24 and the two bugs of the held-out set have no patch for these languages, so they cannot run there. Blood ships no
formatter, so its models have no `format` tool. Each has tools for what its own toolchain explains and looks up, as AGL has.

## A run

1. The workspace gets one version, with the bug patched in for tasks 19 to 24, and what
   `../tasks/README.md` lists under "Running one". The versions' own READMEs are left out, since AGL has
   none and the others point to files that a run may not see.
2. The program is built, checked and tested once before the clock starts, so every language starts with
   warm caches.
3. The model works until it ends its turn. Then the harness builds, checks and tests the program. If one
   of them fails, the model sees the output and goes on, for up to 8 rounds of at most 200 tool calls.
4. `tasks.py score` runs on a copy. A run passes when nothing differs, the unit tests pass and step 3
   ended green.

Every language has the same tools: read, search, edit, write and delete files, build, check, test,
format, run the samples and run the program. AGL also has `agl fix`, `agl explain` and `agl query`, and
its system prompt carries `agl guide`. A model has no shell and cannot change the package manifests.

## What it measures

Each is AGL divided by Go, over the tasks and runs that every language finished.

- **Cost**: `cost_usd` as Claude Code reports it.
- **Tokens**: all of them, output and input, with cached input counted in full each time it is read.
- **Wall time**: the model and the tools. Scoring is not in it. It depends on how much runs at once.
- **Lines changed**: the median over runs. Added and removed lines of the program, without its tests.
- **Lines of tests changed**: the same for the tests. It is shown beside the line above and judges nothing.

`testcode.py` says which lines are tests. It is what only a test build compiles, wherever a language keeps it:
in AGL `_test.agl` files and `spec/`; in Go `_test.go` files and helpers that import `testing`; in Rust items
under `#[cfg(test)]` or `#[test]`, modules declared so, and `tests/`.

The owner ruled that tests do not count on 30 December 2026, after seeing the trial below, where AGL was over
Go with them and under Go without them (row LG-1 in `docs/decisions.md`).

## The trial of 30 December 2026

Tasks 06, 07, 13, 19 and 25, one run each with Opus 5.6 and Sonnet 5.6, three runs at once. It was for
sizing and does not count toward the gate. All 30 runs passed, for 14.19 USD at API prices.

| AGL / Go | Opus 5.6 | Sonnet 5.6 |
| --- | --- | --- |
| Cost | 1.19 | 1.39 |
| Total tokens | 1.67 | 2.05 |
| Wall time | 1.22 | 1.43 |
| Lines changed, median | 0.90 | 0.82 |
| Lines of tests changed, median | 1.93 | 1.73 |
| Both together, median | 1.44 | 1.50 |

The line counts were taken again from the saved patches with `testcode.py`. The records of the trial itself
still count Rust's tests as program lines, so `summary` on them shows Rust too high.

## The second trial, the same day

The same five tasks in AGL and Go, side by side, with the shorter `agl guide` (#1075, #1078) and an `agl build` that
keeps compiled parts (#1076). One run each, three at once. All 20 passed, for 9.53 USD. It does not count toward the
gate either.

| AGL / Go | Opus 5.6 | Sonnet 5.6 |
| --- | --- | --- |
| Cost | 1.15 | 1.17 |
| Total tokens | 1.36 | 1.40 |
| Wall time | 1.07 | 1.07 |
| Lines changed, median | 1.00 | 0.87 |
| Lines of tests changed, median | 1.29 | 1.98 |

On the other 25 open tasks, run the same way, all 100 runs passed for 50.60 USD. Over all 30, AGL / Go was, for
Opus and Sonnet: cost 1.05 and 1.15, tokens 1.13 and 1.38, wall time 0.98 and 1.05, lines changed 0.77 and 0.82.

## The gate run

On 30 and 31 December 2026, at `e23be3c6`: the ten held-out tasks, five runs each, in AGL, Go and Rust, three at once,
with Opus 5.6, Sonnet 5.6 and Haiku 5.5 at high effort. All 450 runs passed, for 188.16 USD at API prices. AGL meets
every line of row LG-1.

| AGL / Go (90% range) | Line | Opus 5.6 | Sonnet 5.6 | Haiku 5.5, reported only |
| --- | --- | --- | --- | --- |
| Cost | 1.25 Opus, 1.5 Sonnet | 1.05 (0.95 to 1.17) | 1.07 (0.94 to 1.21) | 1.28 (1.08 to 1.64) |
| Total tokens | 1.5 | 0.99 (0.83 to 1.21) | 1.35 (1.17 to 1.58) | 1.10 (1.01 to 1.22) |
| Wall time | 1.1 | 0.99 (0.88 to 1.15) | 1.01 (0.92 to 1.13) | 1.07 (1.00 to 1.16) |
| Lines changed, median | 1.0 | 0.91 (0.62 to 1.36) | 0.98 (0.76 to 1.33) | 0.95 (0.67 to 1.48) |
| Lines of tests changed, median | none | 1.21 | 1.81 | 1.00 |

The ranges come from resampling the ten tasks. Those for time and lines reach past the line, and so does Sonnet's for
tokens, so another ten tasks could land on the other side.

| Mean, median for lines | Opus: AGL, Go, Rust | Sonnet: AGL, Go, Rust | Haiku: AGL, Go, Rust |
| --- | --- | --- | --- |
| Cost, USD | 0.75, 0.71, 0.65 | 0.43, 0.40, 0.37 | 0.17, 0.14, 0.13 |
| Total tokens, thousands | 267, 270, 203 | 422, 312, 266 | 2297, 2095, 1728 |
| Wall time, s | 78, 78, 70 | 80, 79, 71 | 207, 193, 177 |
| Lines changed | 44.5, 49, 67.5 | 47.5, 48.5, 67.5 | 49.5, 52, 64 |

The run stopped once, for seven hours, when the machine lost its connection. Three runs of one task broke (Sonnet in Go,
Sonnet in Rust, Haiku in AGL) and were repeated, so for that task the languages did not all run on the same day. No
transcript names a hidden test, a solution or the held-out directory. The raw records stay on the owner's machine,
because they hold the held-out tasks.

## Limits

- Code that a model writes runs as your user when it is built and tested. It gets no login, but it could
  read the checkout by an absolute path. Look for such paths in the transcripts, or run it in a
  container.
- It drives Claude models only. The gate leaves a second vendor out (row LG-3); one would need a class like `ClaudeCode`.
