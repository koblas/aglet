# 635: agl fmt changes layout only (D-62)

## Scope

DOC-SPEC 14 "Layout and rewrites" (rev801), D-62 (notes rev196). `agl fmt` changes layout
only. Five rewrites that change the code become `format`-area diagnostics, each with one
`safe` fix that `agl fix` applies. Only `agl check` reports them (D-49, FC-2: skipped, not
filtered):

| Written | Name | `agl fix` writes | Today |
| --- | --- | --- | --- |
| `T(v)` with `v: T` | `format-conversion-redundant` | `v` | checker emits; fmt also applies |
| `let x = Int32(3)` | `format-literal-conversion-redundant` | `let x: Int32 = 3` | checker emits; fmt also applies |
| `while true { }` | `format-loop-condition-redundant` (new) | `for { }` | fmt rewrite (`fmt/mod.rs` `while_true`) |
| a body `{ return x }` | `format-return-redundant` (new) | `{ x }` | fmt rewrite (`lone_return`, part a) |
| `!x.is_some()` etc. | `format-negated-test-redundant` (new) | `x.is_none()` | nothing |

Also #621: `missing_return` stops on any earlier diagnostic in the tail, `format` ones
included, so a format spelling hides `call-return-missing` in `agl check`. A negated test
in a tail would newly do the same, so the guard is fixed here (`Fixes #621`).

Stays in `agl fmt`, because DOC-SPEC lists it as formatting: a trailing bare `return` or
`return ()` in a body (section 7, "Function results": "the formatter removes it"),
redundant parentheses, `total: total` → `total` (section 2 and 14), `-> ()` (section 4).

## Design

**fmt.** Remove `while_true` and part (a) of `lone_return` (the lone-`return x` body) from
`fmt/mod.rs` `unit_results`; keep part (b), the trailing bare return. Tighten
`normalize.rs` `self_check` to match: drop the `loops`, `renames` and lone-body `returns`
allowances that only those two needed. `agl fmt` (`main.rs` `fmt_cmd`/`fmt_file`) no longer
runs the checker: drop `Rewrites`, `check_with_dependencies` there and the
`apply_fixes` step, so `fmt` is syntax-only again. `Facts.rewrites` and
`Report.files[].rewrites` go once nothing reads them (builder confirms no reader in
query/api). The doc-example `fold` keeps carrying diagnostics and their fixes onto doc
lines: only its `rewrites` argument goes. The new names inside a `///` example are
reported on the doc lines with their fix, like the conversions (check/1268).

**Detection.** All three new checks live in agl-check's inference walk, next to the
conversion judgement, and run only when `env.format` is set (`Want::Check`):

- *Loop condition*: a `while` whose condition is the literal `true`, unparenthesised.
  `while (true)` stays `foreign-endless-loop` alone (one diagnostic per root cause). Span:
  `while true`. Fix: replace that range with `for`; a label is outside the range and kept.
- *Return*: a fn or lambda body whose only statement is `return e` with a value. Span: the
  `return` keyword. Fix: delete `return` and the whitespace up to `e`. A bare `return` /
  `return ()` is fmt's (above), not this.
- *Negated test*: a prefix `!` whose operand, after peeling parentheses, is a zero-argument
  call of `is_some`/`is_none`/`is_ok`/`is_err` that resolves to the std `Option` or `Result`
  method (a user type's own `is_some` is not flagged). Span: from `!` to the end of the
  call. Fix: delete the `!` token and rename the method (`is_some`↔`is_none`,
  `is_ok`↔`is_err`); parentheses are left for the layout fix. The grammar allows one
  prefix operator, so a double negation is `!(!x.is_some())`: the inner one is reported,
  and `agl fix` converges to `x.is_some()` over passes.

A comment inside a fix's edited range: the diagnostic is still reported, with no fix (as
the conversions do today, CV-5). For the loop condition this cannot happen: a comment
between `while` and `true` does not parse.

**#621.** In `missing_return` (`infer.rs` ~2726-2742) skip `is_format` diagnostics when
deciding whether the tail already failed.

**Records and tests that say fmt rewrites.** Decisions CV-2, CV-5, FC-1, FC-2's "#621
deferred" sentence and the D-42 row (l.731) are superseded by new rows (old rows
untouched). Text to correct: `codes.rs` explain of `format-conversion-redundant` (l.117,
"`agl fmt` and `agl fix` apply") and of `foreign-endless-loop` (l.195, `while true` is
`format-file-not-canonical`); `parser/stmts.rs` l.571-573 comment. CLI tests in
`crates/agl/tests/cli.rs` that pin CV-5 (`test_fmt_removes_a_conversion_…`) are inverted:
`agl fmt` leaves the conversion, `agl fix` removes it.

**Registry.** Three rows in `codes.rs` (non-provisional, with summary and explain text);
update `only_the_formatter_names_count_as_format`; three rows in
`docs/diagnostic-names.md`.

## Errors and recovery

No new parse paths. The checks only add a diagnostic and never change the type of the
expression: `!x.is_some()` still types as `Bool`. `agl fix` meets overlapping edits
(a misformatted file whose `format-file-not-canonical` region covers a rewrite):
`apply_fixes` drops the clashing fix and `fix_package` applies it on the next pass.

## Spec gaps

- **G1, rewrite count.** DOC-SPEC 14 says "Four rewrites" and lists four; section 7, the
  `format` area row and D-62 add `format-return-redundant`. Build five (RW-1);
  `ruling` issue #642.
- **G2, `!` over parentheses.** `!(x.is_some())` is reported; the fix leaves the parens
  for fmt. Decision row.
- **G3, what stays in fmt.** Trailing bare return, parens, field shorthand, `-> ()` stay,
  as the spec lists them, though section 14 says fmt "never changes what the code says"
  (W-2). Decision row; `ruling` issue #642 with G1.
- **G4, which tests.** Only the std `Option` and `Result` methods; a user type's
  `is_some` is its own API. Decision row, check/0151.
- **G5, `while (true)`.** `foreign-endless-loop` alone, one diagnostic per root cause.
  Decision row, check/1512.
- **G6, comments.** Built differently from the reviewed note: no input puts a comment
  inside an edit range, so every rewrite keeps its fix and the comment stays (RW-5,
  check/1511).
- **G7, spans.** loop condition: `while true`; return: the `return` keyword; negated
  test: `!` to the end of the call. Decision row, check/1504-1508.

**Breaking.** A program with `!x.is_some()` passed `agl check` and now fails it; `agl fmt`
on `while true` no longer rewrites it; `agl check` reports a different name for it. Title
`feat(fmt)!: leave code rewrites to agl fix` with a `BREAKING CHANGE:` footer. Migration:
run `agl fix`.

**Migration in the repo.** Every accepting source with one of these spellings
(`check/0064`, `0094`, `1195`, `examples/022`, g1 task solutions, std, guide fences) is
rewritten to the canonical spelling, not turned into a rejecting case.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| check/1504-while-true | rejects | loop-condition, with label; fix |
| check/1505-return-only-body | rejects | return-redundant, fn and lambda; fix |
| check/1506-negated-test-option | rejects | negated-test, is_some/is_none |
| check/1507-negated-test-result | rejects | negated-test, is_ok/is_err |
| check/1508-negated-test-in-expression | rejects | inside `&&`, under parens, `!!` |
| check/1509-conversion-hides-no-return | rejects | #621: both codes |
| check/1510-negated-test-hides-no-return | rejects | #621 with the new name |
| check/1511-rewrite-with-comment | rejects | diagnostic, no fix |
| check/1512-while-paren-true | rejects | `foreign-endless-loop` alone |
| check/1513-rewrite-in-doc-example | rejects | new names on doc lines, with fix |
| check/1514-return-unit-body | rejects | `return ()`, `return (())`, `return` are fmt's only (RW-2) |
| check/0151-negated-user-test | accepts | user type's `!u.is_some()` not flagged |
| check/0152-canonical-forms | accepts | `for {}`, `x.is_none()`, `{ x }`, `return` in guard/if/arm and multi-statement body |
| fix/0013-loop-condition | fixes | `while true` → `for` |
| fix/0014-return-redundant | fixes | `{ return x }` → `{ x }` |
| fix/0015-negated-test | fixes | Option, Result, in expression, `!!` converges |
| fix/0016-conversions | fixes | both conversions |
| fix/0017-misformatted-with-rewrites | fixes | overlap converges |
| fix/0018-conversion-and-missing-return | fixes | #621 input: `return m` |
| fix/0019-return-redundant-layout | fixes | atom body goes flat (RW-8) |
| fmt/0036-rewrites-left-alone | accepts | fmt keeps all five spellings; idempotent |
| fmt/0037-lone-return-kept | accepts | `{ return x }` fn and lambda kept |
| agl-run/0008-rewrites-run | accepts | run reports none of the five |
| test/0084-rewrites-tests-run | accepts | test reports none of the five |

`fmt/1054-while-true` and `fmt/1050-return-only-body` are removed (fmt no longer changes
them; 0036/0037 cover them). `fmt/1051-final-return-dropped` stays. Reblessed or
rewritten because they record fmt doing a rewrite: `fmt/1055-comment-closes-empty-body`
(`while true` kept, rest of its layout change pinned), `fmt/1056-comment-before-body`
(`{ return x }` kept), `check/1495-non-canonical-layout-reported` (`while true` now its own
name). Every other blessed file a rebless changes is read in step 6.

## Seen, not filed

- A `law` body `{ return a == a }` is not flagged (section 7 names functions and closures).
- `x.is_some() == false` is accepted, another spelling of `is_none` that no rule names.
- `return` with `n * 2` on the next line gives three diagnostics (pre-existing).

- D-49's "Claude's choice" in the notes tab still says the format area covers "spellings the
  formatter rewrites" (spec doc, not edited).
- `while // c` newline `true {` gives two `syntax-token-unexpected` for one cause
  (pre-existing).

## Review

- spec-reviewer (design, 916aa53d): fix-then-ship — 7 MAJOR, 3 MINOR fixed in the note and cases
- spec-reviewer (review, f323f12e): fix-then-ship — 3 MINOR fixed in aa12e9cc; decisions RW-1 to RW-9
- rust-reviewer (review, f323f12e): fix-then-ship — 2 MAJOR, 1 MINOR fixed in aa12e9cc
