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

Add a crate when a phase earns one, following the DOC-SPEC 15 pipeline: `agl-ir`, `agl-interp`,
and later `agl-rust`.
The dependency rule is that the arrows point toward syntax:
- `agl` may depend on every crate.
- `agl-syntax` depends on no compiler crate.
- No crate below `agl` touches the file system or the process. Those crates take `&str` or `SourceFile` and return values.

## The front-end contract

- **Never panic on user input.** For any input, the lexer, the parser and the checker return a result and diagnostics. The lexer and the parser always produce output; an error becomes an `Error` token or node, and processing goes on. Any `expect` or `unwrap` outside tests must guard an internal invariant, never a property of the input. Its message states that invariant.
- **One diagnostic per root cause** (DOC-SPEC 14). Recovery must not produce cascades. Group repeated mechanical faults into one diagnostic that carries a single fix with every edit, as E0001 does.
- **Diagnostics follow the shape in DOC-SPEC 14.**
  - Every code is registered in `codes.rs` with its rule slug and its `agl explain` text. A code the spec does not assign is marked `provisional` and recorded in `docs/decisions.md`.
  - Severity is `error` or `note`. There are no warnings, and there is no way to silence a diagnostic.
  - A `safe` fix removes its diagnostic and cannot change the meaning of code that already compiled. A fix that guesses intent is `review`.
  - Output is sorted with `diag::sort`, so it is identical on every run.
- **No recursion over the tree.** The syntax tree is a flat arena (`tree.rs`). Every consumer (dumper, formatter, checker, interpreter) walks it with an explicit stack, because input such as `a+a+a…` builds chains deep enough to overflow a recursive walk. The parser's own recursion is bounded by its depth limit (E0059).
- **Spans are byte ranges** (`Span`). Convert them to 1-based line and scalar-column positions only at output, through `SourceFile::line_col`.
- **Lossless.** Every source byte belongs to some token or node, comments included, except spaces, tabs and CRs between tokens (tabs and CRs are reported as E0001). This lets the formatter and the fixes reproduce the file. The conformance harness checks it on every lex input; give every later stage an equivalent check.

## Code

- Edition 2024. `unsafe` is forbidden for the whole workspace. The workspace lints forbid slicing, indexing, `unwrap`, `expect` and `panic!` outside tests (`clippy.toml` exempts `#[test]` code). Use `.get(..)` and handle the `None`. `cargo clippy --all-targets -- -D warnings` is a gate. Never put an `#[allow]` on a lint without a `// reason:` comment on the line above it.
- Keep dependencies minimal: `serde`, `serde_json` and `clap` so far. Before adding a crate, say why in the commit body. Never add a parser generator or a bignum crate without a design note.
- Use enums for closed sets (token kinds, keywords, error codes) and exhaustive `match`. Avoid stringly-typed dispatch.
- Comments:
  - A module doc says what the module does and which spec section it implements.
  - A function doc states its contract.
  - Write no history, and no comments that restate the code.
  - When fixing a comment, make it shorter or truer, never longer.
- The binary is thin. `agl` parses arguments, reads files, calls library functions and maps the result to an exit code: 0 clean, 1 diagnostics reported, 2 usage or internal error. Language logic in `main.rs` is a finding.

## Tests

| Kind | Where | Use for |
| --- | --- | --- |
| Unit | `#[cfg(test)] mod tests` beside the code | Internal invariants and small helpers |
| Conformance | `conformance/<kind>/XNNN-name/` (decision C-4), run by `crates/*/tests/conformance.rs` | Every observable rule and every error code: one accepting case and one rejecting case each |
| Spec examples | `agl check` over the code fences in DOC-SPEC (`agl-spec`) | Catching drift between the spec and the implementation |

- **Case names.** `0NNN` cases are accepting and `1NNN` cases are rejecting (decision C-4). A case name describes the rule, not the bug that motivated it. `.claude/scripts/next-case.sh <kind> <0|1> [count]` prints free numbers; two cases may share a number, so the whole name is the case's name (decision C-6).
- **Blessing.** `UPDATE_EXPECT=1 cargo test --test conformance` rewrites the expected files. Then read every changed file: blessing records whatever the code does, bugs included. Check that diagnostics are not cascades, that spans sit on the offending text, and that a fix applied by hand really clears its diagnostic.
- **Test-first** for bug fixes: write the case that reproduces the bug, watch it fail, then fix it.
- **Narrow loop while working**, for example `cargo nextest run -p agl-syntax lexer::` (or `cargo test`). Run the full `.claude/scripts/verify.sh` once, at the end.
- **The edit loop is clippy, not `check`:** `cargo clippy -p <every crate you touched> --all-targets --keep-going -- -D warnings`. `check` hides lints until the gate runs, and without `--keep-going` a signature change reports one crate per round. (From heph.)
- **Wrap anything that can hang in `timeout`**, for example `timeout 120 cargo test -p agl-syntax <name>`. A lexer or parser loop that makes no progress looks like a slow test until a timeout gives it an exit code.
- **Find code with the LSP tool first** (rust-analyzer, from the `rust-analyzer-lsp` plugin and devenv's toolchain): go to definition, find references, list a file's symbols. One call answers what a chain of `rg` and `sed -n` reads answers in five, and it does not miss a caller through a re-export or a trait. Fall back to `rg` for text that is not a symbol (an error code, a string, a comment), and when the tool reports no server.
- **Before changing a signature,** find every caller, tests included: LSP references on the function, or `rg -n '\.name\('`. The caller list is the size of the change.
- **No tests that only assert a value just set,** and no tests that assert something is absent after a refactor. Test behaviour.
- **Never pipe a gate command** through `head`, `tail` or `grep` without `set -o pipefail`. A pipe masks the exit status.
