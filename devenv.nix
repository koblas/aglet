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
  ];

  # The bootstrap compiler (crates/) is Rust. The toolchain is pinned through
  # rust-overlay (see devenv.yaml) so every checkout builds with the same
  # rustc; bump `version` deliberately, not by channel drift.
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
  scripts.agl.exec = ''
    cargo run --quiet --manifest-path "$DEVENV_ROOT/Cargo.toml" --bin agl -- "$@"
  '';

  # The documentation site (mkdocs.yml, docs/). `docs` builds it to out/site
  # and fails on broken links, as .github/workflows/docs.yml does; keep the
  # version in step with that workflow.
  scripts.docs.exec = ''
    cd "$DEVENV_ROOT" && uvx zensical==0.0.70 build --strict --clean "$@"
  '';
  scripts.docs-serve.exec = ''
    cd "$DEVENV_ROOT" && uvx zensical==0.0.70 serve "$@"
  '';

  enterShell = ''
    export PATH=$CARGO_HOME/bin:$PATH
    rustc --version
  '';

  # https://devenv.sh/tests/
  enterTest = ''
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace
  '';
}
