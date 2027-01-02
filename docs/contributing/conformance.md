# Conformance suite

The suite is the contract between implementations of AGL
([the specification, section 15](../spec/15-implementation-notes.md)). It is
written with the specification, not after it: every numbered rule and every
error code has at least one accepting case and one rejecting case.

## Layout

```text
conformance/
  lex/XNNN-name/     input.agl, tokens.json
  parse/XNNN-name/   input.agl, then tree.json or diagnostics.json
  check/XNNN-name/   a package, diagnostics.json
  fix/XNNN-name/     a package, expected/ after agl fix
  fmt/XNNN-name/     input.agl, expected.agl
  run/XNNN-name/     a package, seed, expected stdout, exit status and trace.json
```

aglet has eleven suites: `lex`, `parse`, `fmt`, `check`, `fix`, `test`,
`agl-run`, `api`, `query`, `examples` and `spec-examples`.

## Case kinds

A case is named `XNNN-name`: four digits, then a dash and a short name. The
first digit `X` is the case's kind, and the other three number it within that
kind, so each kind has room for 1000 cases. [The specification, section 15](../spec/15-implementation-notes.md),
writes `NNN-name`; aglet widens it because three digits left room for only 99
rejecting cases.

The number orders the cases and says which kind a case is; it does not have to
be unique. Two cases written at the same time may share one, so a case is
named, and cited, by its whole directory name.

- A case whose number starts with `0` **accepts**: it must produce no
  diagnostics.
- A case whose number starts with `1` **rejects**: it must produce at least
  one, recorded in `diagnostics.json` in the full JSON shape that
  [`--json`](../toolchain/json.md#diagnostic) prints, sorted by position.

Every lex and parse case is also checked for losslessness: the tokens, in
order, cover the whole input, and only spaces, tabs and carriage returns lie
between them.

## Expected files

`tokens.json` is an array with one object per token: `kind`, `text`, `at`
(`line:col`), and `value` only when the cooked value differs from the text.
`tree.json` writes a node as `["Kind", ...children]` and a token as
`"kind text"`.

To regenerate expected files after an intended change:

```bash
UPDATE_EXPECT=1 cargo test -p agl-syntax --test conformance --test conformance_parse
```

Then read every changed file as a reviewer would. A blessed cascade, a wrong
span or a fix that does not fix is a bug, not a new baseline. `UPDATE_EXPECT`
never turns an accepting case into a rejecting one, or the reverse.
