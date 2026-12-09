# G1 harness

Runs a model on the G1 task set (`g1/tasks/`, #588) in AGL and in Go, and scores it with the
hidden tests, on the terms ruled on #585. Built for #589; the real experiment is G1-5 (#590).

| File | What it is |
| --- | --- |
| `harness.py` | The loop: `run`, `replay`, `summary` |
| `models.py` | `ClaudeModel` (Messages API), `ClaudeCodeModel` (the local `claude -p`) and `ReplayModel` (canned responses: the stub and the replayer) |
| `tools_mcp.py` | The harness's tools served over MCP to `claude -p` |
| `isolation_probe.py` | Checks, with one real `claude -p` round, that the `claude-code` backend sees only its workspace and tools |
| `probe.py` | The timing probe: re-check and test times on the reference solutions, no model |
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
- Results go to `g1/results/<stamp>-run/` (ignored by git): one `<task>-<lang>-run<i>.json` per
  run, plus `summary.md` and `summary.json`. `harness.py summary DIR` rebuilds the summary.
- `--model stub:reference` writes each reference solution in one round, with no API call: it
  checks the whole pipeline, and every task should pass.
- `harness.py replay RUN.json` re-runs one recorded run with the recorded model responses: the
  same tool calls on today's toolchain.
- `python3 g1/harness/probe.py --go` prints the timing table; `--agl` picks the binary.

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

## The argument-label experiment (`--labels`, #672)

`run --labels a|b|c` runs AGL under one of the three call rules of
[the experiment](../../docs/design/672-argument-label-experiment.md): `a` today's, `b` every
argument labelled, `c` only the first unlabelled. Without the flag nothing here applies and a
run is what it was. With it:

- **Binary.** The run uses the experiment build of `agl`, which alone reads
  `[bootstrap.experiment] labels`. It is built on first use at `target/experiment/release/agl`
  (`cargo build --release -p agl --features experiment --target-dir target/experiment`), or
  pass `--agl`. Go is not run: it has no variants and is the control of a run without the flag.
- **Files.** `g1/variants.py` derives `g1/variants/<b|c>/<task>/agl/` from each task with
  `agl fix` and `agl fmt` under the rule; `a` is the task's own files. The workspace gets the
  variant's `agl.toml`, with the rule in it, and the scoring copy gets that manifest and the
  variant's hidden test. A task that cannot be written under a rule is listed in
  `g1/variants/<v>/EXCLUDED`, is not run, and is named in the summary. None is today.
- **Guide and prompt.** The system prompt holds `g1/guide/guide-<v>.md`, which
  `g1/build_guide.py` builds from `agl guide`: the section on calls is the hand-written
  `g1/guide/calls-<v>.md`, every `agl` fence is converted by `agl fix`, the calls in running
  text by a table, and under `b` and `c` a declaration's `;` is written `,`. The prompt is
  rendered the same way, in its AGL copy only: the `;` of its signature block, and each call in
  its running text by the label fixes the checker offers for it. The calls are rendered under
  `a` as well, since the prose is written without labels and today's rule rejects it as it is. `agl explain` is not
  converted: its examples are in today's form under every rule, a skew the triage reports. The run stops if the committed guide is not what the
  binary builds.
- **Counts.** Each record has `labels`, `tool_calls`, `output_tokens` and `label_diagnostics`:
  the seven label names of the note (`call-label-missing`, `-forbidden`, `-unknown`,
  `-mismatch`, `call-arguments-mismatch`, `call-bool-label-missing`,
  `call-positional-type-duplicate`), per diagnostic and per call. A call is the `(` a
  diagnostic sits in, so three missing labels in one call are three diagnostics and one call;
  the two names about a declaration are counted as declarations.
  Counts are over every check of the run, as `diagnostics` is; `distinct_calls` counts a call
  that stays wrong once. `arg_type_mismatches` counts `type-value-mismatch` on a whole argument:
  under `a` two swapped positional arguments are a type error, not a label diagnostic, so the
  line stands beside the label counts and is not added to them.
- **Renamed parameters.** Under `b` and `c` a parameter's name is part of the interface. When
  the hidden test fails and every diagnostic of the scoring copy is a label diagnostic in the
  hidden test file, the record's `hidden_label_only` names them; the summary counts the runs
  where they are all `call-label-unknown` as failed on a renamed parameter, and the rest as
  failed on other labels (a `;` moved under `a`, say).
- **Summary.** `summary.json` gets `labels`, one entry per variant with the measures above,
  medians per run, and the same per run index for the spread between runs; `summary.md` prints
  it as a table. Run the three variants into one `--out`: record names carry the variant.
- **Reference tokens.** `harness.py reference-tokens [--model ID]` counts the reference
  solutions once per variant and writes `g1/variants/reference-tokens.json`, with the tokenizer
  named. The model's tokenizer is the API's token-count endpoint; when it cannot be reached the
  file says so and the count is `g1-lexemes-1`, the harness's own split into words, numbers,
  strings, comments and punctuation.

`g1/check.py` holds all of it in place: the derived files are what `variants.py` generates,
each reference passes its hidden test under its rule, each rendered prompt passes the stub check,
and each guide is what `build_guide.py` builds with every fence holding under its rule.

## Containment

A run cannot write the given files (`agl.toml`; `go.mod`, `world.go`): `write_file` answers that
the file is protected (#675). They set what the run is judged under, the label rule included.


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
