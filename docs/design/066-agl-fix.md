# 066: `agl fix`

**Implements:** DOC-SPEC 14 (`agl fix [--review]`; "A `safe` fix removes its diagnostic…"; the
`fix/NNN-name/` suite layout). **Picks up:** #52 (FIX-1, design 015). **Status:** built

## Scope

`agl fix [--review]`, which until now printed "not implemented" with exit 2. It lives in
`crates/agl` (the CLI); no other crate changes.

**Deferred: doc-comment examples (#37, TS-O3).** Planned for this slice, then left open. The
draft adds a synthetic `*_test.agl` file per host with the host's lines, so positions map back
exactly. But every synthetic file gets E0010 (its text is not canonical), and
`agl_check::lower_package` only lowers a report with no diagnostics, so no example could run
without a notion of a generated unit inside `agl-check`, which parallel slices own. #37 holds
the design, the blocker and a pointer to the draft.

**Deferred: FX-5 (#322).** E0161's review fix on a `Result` binding always gives E0331, so
`agl fix --review` trades one error for another there; `fix/0002` uses E0108's review fix.

Not in scope: `agl fix` on one file or on a directory without `agl.toml` (the spec gives the
command no path).

## Design (`crates/agl/src/main.rs`, `fix_cmd`)

Runs on the package in the current directory; no `agl.toml` is exit 2, as for `agl test`.

1. Read the package and `check_package` it.
2. For each `src/` or `spec/` file, walk its diagnostics in report order (position, then code)
   and take one fix of each: its first `safe` fix, else, with `--review`, its first `review`
   fix. A diagnostic's fixes are alternatives (E0052 offers `&&` or parentheses, E0700
   `R.of(x)` or `x.clamp(…)`), so at most one of them is applied.
3. Apply them with `diag::apply_fixes`: each fix whole or not at all. A fix that overlaps one
   taken before it waits for the next pass. Write each changed file with `replace_file`
   (write beside, then rename).
4. Repeat from 1 until a pass changes no file. Nested fixes land one level a pass (the inner
   one overlaps the outer and waits), so the pass count grows with nesting and is no sign of
   a fault. A fix that would bring a file back to a text it already had is: `agl fix` stops
   with an internal error, exit 2. A backstop of 100 passes stops a fix that keeps growing its
   file without repeating.
5. Print `fixed <path>` (JSON `{"file": …, "action": "fixed"}`, the shape of `agl api`'s lines)
   for each file rewritten in any pass, by path. Then print the diagnostics that remain, as
   `agl check` does. Exit 1 if any remain, 0 if none. After a failure, stderr says how many
   files were already rewritten.

The loop is `fix_package`, which takes the check and the write as closures, so its stopping
rules are unit-tested with a fake checker.

A file is only rewritten from a report of its current text, so no span is applied to text it
was not computed for. E0010's fix covers most of a file and so clashes with nearly every other
fix of its pass: in practice formatting lands first and the rest in the passes after.

## Errors and recovery

No new codes. An I/O error reading or writing is reported with the path, exit 2. A package that
cannot be read is reported as `agl check` reports it.

## Spec gaps

| Id | Question | Reading |
| --- | --- | --- |
| FX-1 | Which of a diagnostic's fixes `agl fix` applies | One: the first `safe`, else (with `--review`) the first `review`; fixes are alternatives |
| FX-2 | One pass or many | Passes until one changes nothing; an overlapping fix waits a pass. A file coming back to an earlier text is an internal error (exit 2); 100 passes is a backstop |
| FX-3 | Output and exit status | `fixed` lines, then the remaining diagnostics; exit 1 if any remain |
| FX-4 | Files `agl fix` writes | `src/` and `spec/`, never `agl.toml`. Protected paths (§3, the manifest's `[protect]`) are not blocked and not labelled here: labelling is `agl oracle-diff`'s, and no crate reads `[protect]` yet |

## Conformance plan

`conformance/fix/NNNN-name/`, run by `crates/agl/tests/fix_suite.rs`: a package, `expected/` (its
`src/` and `spec/` trees after `agl fix`), `stdout`, `status`, and an optional `args`.

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `fix/0001-safe-fixes` | accepts | E0162 and E0010 applied, in `src/` and `spec/`; the two-edit receiver fix applied whole, and the overlapping inner `Box.named` fix in the next pass (FX-1, FX-2, FX-4) |
| `fix/0002-review-fixes` | accepts | `--review` applies E0108's review fix |
| `fix/0003-nothing-to-fix` | accepts | a clean package: no output, nothing written |
| `fix/1001-review-needs-flag` | rejects | without `--review` the review fix is left and printed, exit 1 (FX-3) |
| `fix/1002-unfixable` | rejects | the safe fix applied, an unfixable E0199 printed, exit 1 |
| `fix/0004-review-alternatives` | accepts | of E0052's two review fixes, only the first is applied (FX-1) |
| `fix/0005-nested-fixes` | accepts | twelve nested receiver fixes, one level a pass, all applied (FX-2) |
| `fix/0006-chained-review-fixes` | accepts | `--review` splits a thirteen-link comparison chain, one link a pass (FX-2) |
| `cli.rs`: `fix_needs_a_package`, `fix_reports_each_rewritten_file_in_json` | rejects / accepts | exit 2 without `agl.toml`; the JSON line |
| `main.rs` unit tests | — | safe before review (FX-1); stops when a pass changes nothing; a cycle and the backstop are exit 2; a failed write or check keeps the files already written; a no-op fix writes nothing (FX-2, FX-3) |
| `fix_suite.rs`: `safe_fixes_remove_their_diagnostics_across_the_check_suite` | property | §14 over every `check/` package with a safe fix: none left after `agl fix`, and each code reported at most as often as before less its safe-fixable diagnostics |

## Review

- spec-reviewer (design, 9108718): fix-then-ship. The TS-O3 findings (header rule, E0196 blame,
  E0001 twice, example-only imports, dropped fixes, E0801 reach, `}` in a body, fence
  spellings) went to #37 with the draft. FIX-1: safe before review (FX-1), exit 2 when fixes do
  not settle (FX-2), `spec/` edits labelled (FX-4), and cases for alternatives, the cap and the
  §14 property added.
- spec-reviewer (review, a59b9bc): fix-then-ship — 2 MAJOR fixed (a fixed pass cap failed deep
  nesting: now a cycle check plus a 100-pass backstop, pinned by `fix/0005`, `fix/0006`; the
  `spec/`-only protected label ignored `[protect]`: removed, FX-4 records why), 1 MINOR fixed
  (the §14 property now counts per code).
- rust-reviewer (review, a59b9bc): fix-then-ship — 1 MAJOR fixed (unit tests for a failed
  write, a failed later check and a no-op fix; JSON test with a `spec/` file), 3 MINOR fixed
  (pass count, stderr says how many files were rewritten, the property harness fails on a line
  it cannot parse).
- spec-reviewer (review round 2, bcc0741): ship.
