{
  pkgs,
  lib,
  config,
  inputs,
  ...
}:

{
  # https://devenv.sh/packages/
  packages = [
    pkgs.git
    pkgs.cargo-nextest # faster test runner; `cargo test` works too
    pkgs.jq # reading `agl --json` diagnostics
    pkgs.uv # runs Zensical for the docs site (`docs`, `docs-serve`)
    pkgs.go # the Go baselines of the G1 task set (g1/check.py)
    # LLVM for the compiled-backend spike (spike/llvm-runtime): clang turns
    # the hand-written .ll workloads into objects; llc and opt inspect them.
    # Pinned to one major version so the IR syntax and the optimizer the
    # numbers came from stay fixed; devenv.lock pins the exact build.
    pkgs.llvmPackages_21.clang
    pkgs.llvmPackages_21.llvm
  ];

  # The bootstrap compiler (crates/) is Rust. The toolchain is pinned through
  # rust-overlay (see devenv.yaml) so every checkout builds with the same
  # rustc; bump `version` deliberately, not by channel drift.
  # .github/workflows/rust.yml reads `version` from this file.
  languages.rust = {
    enable = true;
    channel = "stable";
    version = "1.100.1";
    components = [
      "rustc"
      "cargo"
      "clippy"
      "rustfmt"
      "rust-analyzer"
      "rust-src"
    ];
  };

  # Keep cargo's registry and installed tools inside the project state
  # rather than ~/.cargo, as exemplar does with GOPATH.
  env.CARGO_HOME = config.env.DEVENV_STATE + "/cargo";

  # https://devenv.sh/scripts/
  #
  # Each script works on the checkout it is run from. $DEVENV_ROOT is the
  # checkout the environment was loaded from, which in a git worktree is
  # usually the main one, so the scripts find the root from the current
  # directory instead and fall back to $DEVENV_ROOT outside an aglet checkout.
  scripts.aglet-root.exec = ''
    root=$(git rev-parse --show-toplevel 2>/dev/null)
    if [ -n "$root" ] && [ -f "$root/devenv.nix" ] && [ -f "$root/mkdocs.yml" ]; then
      echo "$root"
    else
      echo "$DEVENV_ROOT"
    fi
  '';
  scripts.agl.exec = ''
    cargo run --quiet --manifest-path "$(aglet-root)/Cargo.toml" --bin agl -- "$@"
  '';

  # The documentation site (mkdocs.yml, docs/). `docs` builds it to out/site
  # and fails on broken links, as .github/workflows/docs.yml does; keep the
  # version in step with that workflow.
  scripts.docs.exec = ''
    cd "$(aglet-root)" && uvx zensical==0.0.70 build --strict --clean "$@"
  '';
  scripts.docs-serve.exec = ''
    cd "$(aglet-root)" && uvx zensical==0.0.70 serve "$@"
  '';

  enterShell = ''
    export PATH=$CARGO_HOME/bin:$PATH
    rustc --version
  '';

  # https://devenv.sh/tests/
  enterTest = ''
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    cargo nextest run --workspace --locked --no-fail-fast
  '';
}
