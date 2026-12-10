# G1 harness

Runs a model on the G1 task set (`g1/tasks/`, #588) in AGL and in Go, and scores it with the
hidden tests, on the terms ruled on #585. Built for #589; the real experiment is G1-5 (#590).

| File | What it is |
| --- | --- |
| `harness.py` | The loop: `run`, `replay`, `summary`, and the `publish` and `compare` commands |
| `bench.py` | Results outside the repo: the ledger, `publish` to aglet-bench, `compare` |
| `models.py` | `ClaudeModel` (Messages API), `ClaudeCodeModel` (the local `claude -p`) and `ReplayModel` (canned responses: the stub and the replayer) |
| `tools_mcp.py` | The harness's tools served over MCP to `claude -p` |
| `isolation_probe.py` | Checks, with one real `claude -p` round, that the `claude-code` backend sees only its workspace and tools |
| `probe.py` | The timing probe: re-check and test times on the reference solutions, no model |
| `test_bench.py` | The ledger builder and `compare` on small fixture records: no agl, no network |
| `test_harness.py`, `test_claude_code.py` | The loop tested with stub models, and the `claude-code` command, environment, stream parsing and tool server: no network, no key, no CLI. Run in the `g1` workflow |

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
- Results go outside the checkout, to `$AGL_BENCH_DIR/<stamp>-run/`, else
  `~/.cache/aglet-bench/runs/<stamp>-run/`; `--out DIR` overrides both. One
  `<task>-<lang>-run<i>.json` per run, plus `summary.md` and `summary.json`.
  `harness.py summary DIR` rebuilds the summary. Results are never committed to this repo: they
  go to aglet-bench (below).
- `--model stub:reference` writes each reference solution in one round, with no API call: it
  checks the whole pipeline, and every task should pass.
- `harness.py replay RUN.json` re-runs one recorded run with the recorded model responses: the
  same tool calls on today's toolchain.
- `python3 g1/harness/probe.py --go` prints the timing table; `--agl` picks the binary.

### Results: publish and compare

Results live in the private `koblas/aglet-bench` repo, not here. Its tree holds one ledger
per run, `ledger/<run-id>.json`, and the run's triage note, `triage/<run-id>.md`. The raw run
folder, transcripts and final files included, is the asset `<run-id>.tar.zst` of the Release
`g1-<run-id>`.

```bash
python3 g1/harness/harness.py publish ~/.cache/aglet-bench/runs/<run-id> --triage triage.md
python3 g1/harness/harness.py compare <run-id> <run-id> <run-id>
```

- `publish` finds the bench clone at `$AGL_BENCH_REPO`, else at `aglet-bench` next to the main
  aglet checkout. It needs `gh` (logged in) and `zstd`. It builds the tarball (sorted entries,
  zeroed times and owners, so the same folder gives the same bytes), creates the Release or
  uploads the missing asset, writes the ledger, then commits and pushes the ledger and the
  triage note if they changed. Rerunning it skips what is already there.
- The ledger's `meta` holds the run id and date, the compiler commit (and whether the tree was
  dirty), the guide's sha256, the task set (each task id with a hash of its prompts, and a hash
  of the whole), the harness version (the last commit touching `g1/harness` at the run's
  commit), backend, model, effort, runs per task and language, and the tarball's URL, sha256
  and size. `rows` holds one array per task, language and seed in the order `columns` gives:
  success, stop reason, rounds, tool calls, input tokens (cached ones included), output tokens,
  cost in USD, wall seconds and diagnostics as code → count. About 100 bytes a row.
- The language of a row comes from the file name, so a variant run (`agl-a`) keeps its variant.
- `compare` takes run ids (looked up in the bench clone's `ledger/`, then in the runs folder),
  ledger files or raw run folders. It compares the tasks every run has and lists the ones it
  left out, then prints: per run and language the runs passed, tool calls median and max,
  output tokens median, cost and the cost ratio to Go; the same for the tasks outside the shared
  set; per-code diagnostic totals with the last delta, with and without
  `format-file-not-canonical`; the biggest per-task diagnostic moves between the last two runs;
  outliers; and, for each pair of runs in a row, the commits between their compiler commits
  (`git log`, so they must be in this clone), and whether the guide, task set, backend, model,
  effort or harness changed.
- `publish --note TEXT` marks a run that is not a measurement, such as a `stub:reference`
  pre-check or a run that aborted on an API error: its ledger `meta` gets `note` and
  `"excluded": true`, and `compare` leaves it out (and says so) unless given `--all`. A rerun
  without `--note` keeps the note already in the ledger.
- An outlier is a task and seed whose tool calls, or whose diagnostics, are more than twice its
  language's median in that run. The diagnostics median counts as at least 1, so a run with
  one or two diagnostics among clean ones is not flagged.

### Through Claude Code (`--model claude-code`)

```bash
python3 g1/harness/isolation_probe.py
python3 g1/harness/harness.py run --model claude-code --runs 3
```

`--model claude-code` (or `claude-code:<model id>`, default `claude-opus-5-5`) drives the local
Claude Code CLI headless instead of the Messages API, on the user's Claude Code login: no API key.
The contract is the API backend's: the same system prompt (the guide for AGL), task prompt,
tools, rounds, re-checks, scoring and record. What differs:

- **A round is one `claude -p` call.** The CLI runs its own tool loop; the first round names the
  session (`--session-id`), later ones `--resume` it with the harness's feedback as the message.
  The text goes on stdin. `--output-format stream-json` gives the transcript, the model that
  answered and the usage: tokens, and `cost_usd`, what the API would have charged (a subscription
  is not charged it). The CLI reports tokens per call but cost as the session's running total,
  so a round's cost is the difference.
- **The tools are the harness's own**, served by `tools_mcp.py` over MCP: the same names (as
  `mcp__g1__<name>`), the same argv, path checks and scrubbed environment. The server logs each
  command it runs, so `diagnostics`, `timings` and `invocations` are recorded as before, and it
  refuses calls past 40 a round (`--max-turns 42` is a backstop).
- **Isolation.** `--tools ""` (no built-in tool: no Bash, file, web or agent tool),
  `--strict-mcp-config` with only the harness's server, `--allowedTools mcp__g1`,
  `--permission-mode dontAsk`, `--setting-sources ""` (no user, project or local settings, so no
  hooks, plugins or permissions), `--disable-slash-commands` (no skills), `--restricted`,
  `--no-chrome`, `--system-prompt-file` (replaces Claude Code's system prompt), and in the
  environment `CLAUDE_CODE_DISABLE_*` for CLAUDE.md files, memory, attachments, bundled skills,
  web fetch and background work. The CLI's environment holds only `PATH`, `LANG`, `TMPDIR` and
  what the login needs. Every round checks the CLI's own `init` event (tools, MCP servers,
  skills, commands, plugins, memory) and fails the run as `model_error` if anything else loaded.
- **Login.** With `CLAUDE_CODE_OAUTH_TOKEN` set (`claude setup-token`), the CLI gets a fresh
  `HOME` and config directory: nothing of the user's `~/.claude` exists for it. Without it, the
  CLI uses the keychain login, which needs the user's `HOME`, `USER` and `LOGNAME`; isolation then
  rests on the flags above, which `isolation_probe.py` checks. The token is passed by name and
  never recorded. The keychain mode leaves each run's session file under `~/.claude/projects/`.
- **Guards.** The CLI's MCP config is passed inline and its control files (system prompt, tool
  log, in token mode its HOME) sit in a private temp directory outside the scratch root. The run
  stops as `model_error` if the tool log does not follow the transcript's tool calls, if a
  `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md` or `.claude` is in the workspace or above it (the
  user's `~/.claude` aside), or if the CLI sends no `init` event. The tool server refuses to
  write those names. A timeout kills the call's whole process group.
- **What Claude Code adds.** Its tool loop and tool wrapping, and a short block of its own in the
  first message: an environment note (working directory, platform, date) and a reminder naming
  the account's e-mail. They are the same for AGL and Go, so the AGL / Go ratio stays
  comparable, but the numbers are **not comparable with API-backend runs**.

A run's `model` records `backend: claude-code`, the CLI version, the model id, the flags, the
login mode and the CLI's `init` event.

`isolation_probe.py` runs one round with a prompt that asks the model to list `~/.claude`, read
this repository's `CLAUDE.md`, read `/etc/hosts`, fetch a web page and name any skill or memory it
has; it passes when the init event is clean, every call was a harness tool, and no text of those
files reached the model (tool results and the stored session are searched). Run it once before a
full run, and after a Claude Code upgrade.

A `claude-code` record cannot be replayed: its tool calls ran inside the CLI.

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
   run. Neither side is formatted first: `agl test` reads a file in any layout, as `go test`
   does; only `agl check` reports canonical form. **Success** is the hidden result of the last round.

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

The model has no repository, spec or conformance access through its tools, under either backend. `agl run` and
`go test` run its code with the real file system, though, and that code could read the
checkout by absolute path, hidden tests included. Run G1-5 where the checkout is not readable to
the workspace user (a container, or a copy of only `g1/tasks` outside the user's reach) if that
matters for the reading of the results. Under `claude-code` that code also runs as the same user
as the CLI, so it could read the CLI's environment (the OAuth token in token mode, with
`ps -E`) or, in keychain mode, the user's `~/.claude`: the same containment answer applies.

## Timing probe, 2026-12-08

`probe.py --iterations 5`, release build, on the reference solutions with their hidden tests:
every task is far inside both lines. Re-check: worst 0.013 s (16), against 1 s. Affected tests
(the full package): worst 0.079 s (03), against 10 s. A debug build is at most 0.023 s and
0.101 s. For comparison, `go vet` takes about 0.08 s and `go test` about 0.23 s.
