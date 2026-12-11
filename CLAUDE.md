# aglet

aglet is the Rust bootstrap compiler for AGL, and it is a **spike** aimed at gate G1. The spec
lives in a Claude Docs doc, not in this repo: <https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76>.
Read it as the `agl-spec` skill describes. The "Language specification" tab (DOC-SPEC) is
normative. The "Agent handoff notes" tab holds the invariants INV-1 to INV-12 and the
pitfalls IMP-*.

## Workflow

This repo uses a light local pipeline, not the throughline plugin. Before you change anything,
invoke `agl-slice`.

| Piece | What it is |
| --- | --- |
| `agl-slice` skill | Two lanes. **Direct** covers tooling, refactors and known-fix bugs. **Slice** covers spec behaviour and runs: orient (through `slice-scout`), design note, design review, conformance cases first, implement (in `slice-builder`), verify, code review (two rounds at most), one fix pass, record, commit, one PR against `main`. One session per slice |
| `agl-spec` skill | Reading the spec doc, and what to do when it is silent or wrong |
| `rust-compiler` skill | Crate layout, the front-end contract, diagnostics, tests, blessing |
| `agl-docs` skill | The docs site: page types and the shape of each, snippets and compiler output taken from running `agl`, the checks. Voice is in `.claude/rules/docs-voice.md` |
| `agl-issue` skill | How to write an issue a person can read cold and an agent can pick up cheaply: title, body sections per kind, word limits. `.claude/scripts/issue-lint.py` checks it before `gh issue create` |
| `handoff` skill | Ends a phase: brings the note, decisions and issues up to date, commits, and prints the next session's prompt |
| `spec-reviewer` agent (Opus) | Design review of `docs/design/*.md`, then the diff checked against the spec, the invariants and conformance coverage |
| `rust-reviewer` agent (Sonnet) | Implementation quality: panics, recovery, boundaries, simplicity, tests |
| `slice-scout` agent (Sonnet) | Does a slice's reading (spec, decisions, earlier notes, code, cases) in its own context and returns pointers and verbatim rule text |
| `slice-builder` agent (Opus) | Implements a slice from its reviewed note and red cases in its own context, blesses, runs the gate, commits; also applies the fix pass |
| `agl-efficiency` skill | Reviews token use, gate failures, conflicts, CI and issue traffic with `.claude/scripts/session-stats.py`, comparing two periods |
| `.claude/scripts/verify.sh` | The gate: fmt (applied, so commit what it rewrites), clippy with `-D warnings`, tests. Prints `rc=` per step |
| `docs/decisions.md` | Choices the spec left open, each pinned by a case. These are candidates for DOC-SPEC 16 |
| GitHub issues | Every open item, labelled `deferred` (put-off work), `ruling` (a spec question for the user) or `slice` (a planned slice), plus an area. A phase that defers work opens an issue; a PR that finishes one says `Fixes #n` in its body. `docs/open-items.md` only points there |
| `docs/design/` | One design note per slice that needs one |

Skills and agents hold rules only. Why each rule exists, with the measurements, is in `.claude/README.md`; read it before changing one.

## Hard rules

- Never edit the spec doc unless asked. Stop and ask before anything that weakens an invariant.
- Every rule and every error code gets an accepting and a rejecting case under `conformance/`.
- The front end never panics on input, and emits one diagnostic per root cause.
- `verify.sh` must exit 0 before you commit. A PreToolUse hook (`.claude/scripts/guard.py`) blocks opening a PR for a tree the gate did not pass on, `gh pr merge`, and edits to the release-please files. Commit and PR titles feed release-please: follow `.claude/rules/git.md`.

## Environment

devenv through direnv, with Rust pinned in `devenv.nix`. A SessionStart hook loads the
environment into Bash, so `rustc --version` should match the pin. If it does not, use
`devenv shell -- <cmd>`. The sandbox cannot read this checkout, so Bash commands that touch it
run unsandboxed.
