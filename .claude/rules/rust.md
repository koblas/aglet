---
paths:
  - "**/*.rs"
---

- Conventions for every Rust edit are in `.claude/skills/rust-compiler/SKILL.md`. In short: never panic on input, one diagnostic per root cause, every code registered in `codes.rs`, no `unsafe`, no un-reasoned `#[allow]`.
- Bash calls run inside the devenv shell when direnv is allowed. Confirm with `rustc --version`, which must report the version pinned in `devenv.nix`. If it does not, prefix commands with `devenv shell --`.
- The gate is `.claude/scripts/verify.sh`: fmt, clippy with `-D warnings`, and the tests. It must exit 0 before any hand-off or commit.
