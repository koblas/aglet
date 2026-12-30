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

## Limits

- Code that a model writes runs as your user when it is built and tested. It gets no login, but it could
  read the checkout by an absolute path. Look for such paths in the transcripts, or run it in a
  container.
- It drives Claude models only. A model of a second vendor needs a class like `ClaudeCode`.
