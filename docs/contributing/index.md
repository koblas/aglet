# Contributing

## Set up

The environment comes from [devenv](https://devenv.sh), with Rust pinned in
`devenv.nix`. With direnv:

```bash
direnv allow
```

Or without it:

```bash
devenv shell
```

`rustc --version` should then report the pinned version.

## Repository layout

| Path | Holds |
| --- | --- |
| `crates/agl-syntax` | Source loading, the lexer, the parser, diagnostics and the code registry |
| `crates/agl` | The `agl` command-line tool |
| `conformance/` | The conformance suite: one directory per case |
| `docs/` | This site, plus design notes (`docs/design`) and implementation decisions (`docs/decisions.md`), which stay in the repository |

## Check a change

```bash
devenv test
```

`devenv test` runs `cargo fmt --check`, `cargo clippy` with warnings as errors,
and the full test suite. All three must pass before a commit. Commit messages
follow [Conventional Commits](https://www.conventionalcommits.org).

The front end must never panic on input, and the lints enforce it: no
`unwrap`, `expect`, `panic` or unchecked indexing outside tests.

## Specification questions

The specification lives in a separate document and is not edited from this
repository. Where it is silent or ambiguous, aglet picks the reading that
keeps every invariant, pins it with a conformance case, and records it in
[`docs/decisions.md`](https://github.com/koblas/aglet/blob/main/docs/decisions.md).

## Documentation

This site is `mkdocs.yml` plus `docs/`, built by
[Zensical](https://zensical.org). In the devenv shell:

```bash
docs-serve
```

previews it with live reload, and

```bash
docs
```

builds it to `out/site`, failing on a broken link, as the `docs` workflow does
before it publishes to GitHub Pages.
