# G1 harness

Runs a model on the G1 task set (`g1/tasks/`, #588) in AGL and in Go, and scores it with the
hidden tests, on the terms ruled on #585. Built for #589; the real experiment is G1-5 (#590).

| File | What it is |
| --- | --- |
| `harness.py` | The loop: `run`, `replay`, `summary` |
| `models.py` | `ClaudeModel` (Messages API) and `ReplayModel` (canned responses: the stub and the replayer) |
| `probe.py` | The timing probe: re-check and test times on the reference solutions, no model |
| `test_harness.py` | The loop tested with the stub model: no network, no key. Runs in the `g1` workflow |

## Running

```bash
cargo build --release -p agl
uv run --with anthropic python3 g1/harness/harness.py run --runs 3
```

- The key comes from the environment (`ANTHROPIC_API_KEY`, or a profile from `ant auth login`).
  The harness never reads, prints or records it, and model-written code runs with a scrubbed
  environment that does not hold it.
- `--model` (default `claude-opus-5-5`), `--effort` (default `high`), `--lang agl,go`, `--seed`,
  `--jobs`, and task filters as arguments (`01 02 band`-style substrings of the task names).
- Results go to `g1/results/<stamp>-run/` (ignored by git): one `<task>-<lang>-run<i>.json` per
  run, plus `summary.md` and `summary.json`. `harness.py summary DIR` rebuilds the summary.
- `--model stub:reference` writes each reference solution in one round, with no API call: it
  checks the whole pipeline, and every task should pass.
- `harness.py replay RUN.json` re-runs one recorded run with the recorded model responses: the
  same tool calls on today's toolchain.
- `python3 g1/harness/probe.py --go` prints the timing table; `--agl` picks the binary.

`ClaudeModel` has not been run against the API (no key in CI). G1-5 starts with one task in each
language to check it before the full run.

## The loop

Per task, language and run, a fresh conversation:

1. A workspace is made in a temp directory outside the repository. It holds the given files
   (`agl.toml`; `go.mod` and `world.go`) and `prompt.md` with the other language's section cut.
2. The system prompt says how the workspace and the rounds work. For AGL it carries the output
   of `agl guide`; Go gets no reference. The first user message is the prompt.
3. **A round** is one model turn: the model calls tools until it ends its turn without one (at
   most 40 calls a round). The harness then runs `agl check --json` and `agl test` (`go vet` and
   `go test`) and sends their output as the next user message.
4. The task stops when both pass at the end of a round (`green`), after 8 rounds
   (`round_limit`), on a refusal, or on a model error (`model_error`). Hidden results never
   decide when to stop.
5. **Scoring**, after every round, on a copy the model never sees: its `*_test.*` files are
   deleted, the given files restored, the hidden test copied in, and `agl test` (`go test`)
   run. AGL is first formatted with `agl fmt`, because `agl test` refuses a file not in
   canonical form and Go has no such rule. **Success** is the hidden result of the last round.

Tools: `write_file`, `read_file`, `list_files` (paths stay in the workspace), and for AGL
`agl_check`, `agl_fix`, `agl_fmt`, `agl_test`, `agl_run`, `agl_explain`; for Go `go_vet`,
`go_test`. Each runs fixed argv; only a test filter and a diagnostic code are passed through.
Every process has a timeout (60 s check, 120 s test, 30 s run).

A task passes when 2 of its 3 runs succeed. The summary gives each language's rate of passed
tasks and AGL / Go against the lines: pass at 80% or more, stop below 50%.

## What a run records

`success`, `stop`, `rounds_used`, `first_hidden_pass_round`; `diagnostics`, each name with how
often it was seen in a re-check (the model's own and the harness's; Go output has no names, so a
Go diagnostic line counts as `go`); `timings.recheck_s` and `timings.test_s`, the wall time of
every re-check and test run the model saw (agl has no test cache yet, so every `agl test` is the
full package and is the affected-test run); per round the hidden result; every invocation with
its source, argv, exit status and codes; token usage; the full transcript; and, for
reproduction, the model id and settings, the seed (passed to `agl test --seed`), the agl
version, repository commit, `go version`, and hashes of the prompt, system prompt and guide.
The API has no seed: the transcript is what makes a run replayable.

## Containment

The model has no repository, spec or conformance access through its tools. `agl run` and
`go test` run its code with the real file system, though, and that code could read the
checkout by absolute path, hidden tests included. Run G1-5 where the checkout is not readable to
the workspace user (a container, or a copy of only `g1/tasks` outside the user's reach) if that
matters for the reading of the results.

## Timing probe, 2026-12-08

`probe.py --iterations 5`, release build, on the reference solutions with their hidden tests:
every task is far inside both lines. Re-check: worst 0.013 s (16), against 1 s. Affected tests
(the full package): worst 0.079 s (03), against 10 s. A debug build is at most 0.023 s and
0.101 s. For comparison, `go vet` takes about 0.08 s and `go test` about 0.23 s.
