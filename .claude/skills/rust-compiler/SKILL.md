---
name: rust-compiler
description: Rust conventions for the aglet bootstrap compiler. Covers the crate layout, the front-end contract (never panic on input; recover and keep going), diagnostics and the code registry, spans, dependencies, error handling, comments, and testing (unit tests, conformance cases, blessing with UPDATE_EXPECT). Invoke when writing or reviewing any Rust in crates/, or when deciding where new code lives.
---

## Layout

```
crates/agl-syntax   source text → tokens → lossless syntax tree, formatter
crates/agl-check    names, types, generics, imports and the flow checks
crates/agl          the `agl` binary: argument parsing, file I/O, output, exit codes
conformance/        the conformance suite (DOC-SPEC 15), one directory per case
docs/decisions.md   choices the spec left open
docs/design/        design notes, one per slice that needs one
```

Add crate when phase earns one, per DOC-SPEC 15 pipeline: `agl-ir`, `agl-interp`, later `agl-rust`.
Dependency rule: arrows point toward syntax.
- `agl` may depend on every crate.
- `agl-syntax` depends on no compiler crate.
- No crate below `agl` touches file system or process. Take `&str` or `SourceFile`, return values.

## The front-end contract

- **Never panic on user input.** Any input: lexer, parser, checker return result + diagnostics. Lexer and parser always produce output; error becomes `Error` token or node, processing continues. Any `expect`/`unwrap` outside tests must guard internal invariant, never input property. Message states invariant.
- **One diagnostic per root cause** (DOC-SPEC 14). Recovery must not cascade. Group repeated mechanical faults into one diagnostic carrying single fix with every edit, like E0001.
- **Diagnostics follow shape in DOC-SPEC 14.**
  - Every code registered in `codes.rs` with rule slug + `agl explain` text. Code spec doesn't assign → mark `provisional`, record in `docs/decisions.md`.
  - Severity `error` or `note`. No warnings, no way to silence diagnostic.
  - `safe` fix removes its diagnostic, cannot change meaning of already-compiling code. Fix that guesses intent = `review`.
  - Output sorted with `diag::sort` → identical every run.
- **No recursion over tree.** Syntax tree = flat arena (`tree.rs`). Every consumer (dumper, formatter, checker, interpreter) walks with explicit stack — input like `a+a+a…` builds chains deep enough to overflow recursive walk. Parser's own recursion bounded by depth limit (E0059).
- **Spans are byte ranges** (`Span`). Convert to 1-based line + scalar-column only at output, via `SourceFile::line_col`.
- **Lossless.** Every source byte belongs to some token/node, comments included, except spaces, tabs, CRs between tokens (tabs + CRs reported as E0001). Lets formatter and fixes reproduce file. Conformance harness checks on every lex input; give every later stage equivalent check.

## Code

- Edition 2024. `unsafe` forbidden workspace-wide. Workspace lints forbid slicing, indexing, `unwrap`, `expect`, `panic!` outside tests (`clippy.toml` exempts `#[test]` code). Use `.get(..)`, handle `None`. `cargo clippy --all-targets -- -D warnings` is gate. Never `#[allow]` lint without `// reason:` comment on line above.
- Dependencies minimal: `serde`, `serde_json`, `clap` so far. Before adding crate, justify in commit body. Never add parser generator or bignum crate without design note.
- Enums for closed sets (token kinds, keywords, error codes) + exhaustive `match`. No stringly-typed dispatch.
- Comments:
  - Module doc: what module does + which spec section it implements.
  - Function doc: its contract.
  - No history, no comments restating code.
  - Fixing comment → shorter or truer, never longer.
- Binary thin. `agl` parses args, reads files, calls library functions, maps result to exit code: 0 clean, 1 diagnostics reported, 2 usage or internal error. Language logic in `main.rs` = finding.

## Tests

| Kind | Where | Use for |
| --- | --- | --- |
| Unit | `#[cfg(test)] mod tests` beside code | Internal invariants, small helpers |
| Conformance | `conformance/<kind>/XNNN-name/` (decision C-4), run by `crates/*/tests/conformance.rs` | Every observable rule + every error code: one accepting + one rejecting case each |
| Spec examples | `agl check` over code fences in DOC-SPEC (`agl-spec`) | Catch drift between spec and implementation |

- **Case names.** `0NNN` = accepting, `1NNN` = rejecting (decision C-4). Name describes rule, not bug that motivated it. `.claude/scripts/next-case.sh <kind> <0|1> [count]` prints free numbers; two cases may share number, so whole name = case name (decision C-6).
- **Blessing.** `UPDATE_EXPECT=1 cargo test --test conformance` rewrites expected files. Then read every changed file: blessing records whatever code does, bugs included. Check diagnostics not cascades, spans sit on offending text, hand-applied fix really clears its diagnostic.
- **Test-first** for bug fixes: write case reproducing bug, watch fail, then fix.
- **Narrow loop while working**, e.g. `cargo nextest run -p agl-syntax lexer::` (or `cargo test`). Run full `.claude/scripts/verify.sh` once, at end.
- **Edit loop is clippy, not `check`:** `cargo clippy -p <every crate you touched> --all-targets --keep-going -- -D warnings`. `check` hides lints until gate runs; without `--keep-going` signature change reports one crate per round.
- **Wrap anything that can hang in `timeout`**, e.g. `timeout 120 cargo test -p agl-syntax <name>`. Lexer/parser loop making no progress looks like slow test until timeout gives exit code.
- **Find definitions and outlines with `rg`,** several searches in one call.
- **Before changing signature,** or when name is shared by several items, find every caller, tests included: LSP `workspaceSymbol` with the name, then `incomingCalls` or `findReferences` at line it gives (rust-analyzer, from `rust-analyzer-lsp` plugin + devenv's toolchain). Doesn't miss caller through re-export or trait, doesn't hit same-named function. Caller list = size of change. Tool reports no server → `rg -n '\.name\('`.
- **LSP traps.** "No symbols found" on first call = still indexing; retry once. Never `documentSymbol` on large file: prints every field.
- **No tests that only assert value just set,** no tests asserting absence after refactor. Test behaviour.
- **Never pipe gate command** through `head`, `tail`, `grep` without `set -o pipefail`. Pipe masks exit status.