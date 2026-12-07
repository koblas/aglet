# 347: Indentation pairing fallbacks, and what a skip at a re-paired `}` still loses

**Implements:** DOC-SPEC 2 (delimiters, E0051), 2.x match arms (E0053); refines decisions PR-1,
PR-1b. **Pitfalls:** one diagnostic per root cause. **Status:** built

## Scope

Closes #347 (PR-1-N), #354 (PR-1-O), #358 (PR-1-P). Parser recovery only, in
`crates/agl-syntax/src/parser` (`mod.rs`: `unmatched_braces`, `pair_braces`, `unclosed`,
`comma_held_at_end`; `recover.rs`: `swallowed_unclosed`; `exprs.rs`: `missing_comma`).

Left out: with `})` indented under the inner lambda (`xs.map(|x| {` NL `ys.map(|y| {` NL `y`
NL `})` NL `let j = 3` NL `j`, no final `}`), nothing is re-paired, and the outer lambda's `(`
and `{` get no E0051 at the end of input while the `fn(x)` twin reports all three. Not a
re-paired-brace shape: #382. A balanced item *after* the unclosed one, holding a misindented
`}`, still falls back: #381, pinned by `parse/1147-balanced-item-after-unclosed-body` (renamed by note 381).

## Design

### #347, `unmatched_braces`

Each fallback shape, why it falls back today, and what changes:

1. **Tabs (1117).** `Indent::width` counts bytes, so a file whose brace lines indent only with
   tabs, or only with spaces, compares consistently. The lines read are the lines of `{` and
   `}` tokens in the part of the file the pass reads (item 2). Fall back when, among those
   lines, one's leading whitespace holds a tab and another's (or the same one's) holds a space;
   a line at column 0 has neither. `Indent` gains a `space` flag beside `tab`. No tab width is
   chosen. `body_goes_on` also reads the line after a re-paired `}`: when that line is indented
   in the other style, the body counts as going on (fall back).
2. **A balanced item before the unclosed one (1118).** The plain stack is empty after `fn a`'s
   last `}`, so `fn a` is balanced; the indentation pass re-reads its misindented `}` and drops
   a pair (`Some` → `None`), so everything falls back. Change: the indentation pass runs only
   on the braces after the last point where the plain stack was empty (a balanced prefix is
   never read for indentation, as a balanced file already is not). Pairs before that point
   keep the plain result.
3. **A chain of re-pairings (issue's three-deep nest, new case).** `fn {` / `if {` /
   `lambda {`, the `}` at the `if`'s indentation pairs the `if`'s `{`, which the plain pass gave
   to the final `}`; the final `}` then pairs the `fn`'s `{`. Today the first `}` falls back
   because its new partner is not plain-open. Change: a `}` that pairs differently is accepted
   when its new partner is plain-open **or** is the plain partner of a later `}` that also
   pairs differently. Guard: a differing `}` that pairs the top of the stack in the
   indentation pass (no drain: the end of a chain) and starts its line (a mid-line `}`'s indentation is never read) is accepted only when its line's width
   equals its partner `{`'s line width. Still rejected: any differing `}` whose indentation
   pairing is `None`, and an indentation result whose open count differs from the plain one.
   `fn f {` / `  if c {` / `    xs.map(fn(x) {` / `      x + 1` / `  })` / `  }` / `  0` (no
   final `}`) is refused by the guard (the second `}`, width 2, pops the `fn`'s `{`, width 0)
   and keeps the plain result: one E0051 at the `fn`'s `{` (case 1145).
   `repaired` then lists only the `}` whose indentation pairing skipped stack entries (the
   drain in `pair_braces`), with that partner; a `}` that pairs the top of the stack in the
   indentation pass (the final `}` above) is an ordinary closer for the parser.
4. **A deeper line after the re-paired `}` (1123): kept.** `}` at column 1 then `  2`: the line
   continues `fn a`, so the `}` closes the `if` and `fn a` really lacks its `}` before `fn b`.
   The plain result (E0051 at `fn a`'s `{`, fix after `2`) is the right one; re-pinned as
   intended, not as a fallback.

### #354, skips stopping at a re-paired `}`

- **Swallowed foreign lambda in an unclosed `(` (`let k = xs.map(|x| {` NL `x + 1` NL
  `let j = 3` NL `j` NL `}`).** Trace first whether the `(` is an entry of the skip's `nest` or
  an open Insensitive region. If `nest`: `swallowed_unclosed` filters `nest` through
  `unmatched_braces.open` (braces only), so a `(`/`[` entry with no closer before the re-paired
  `}` is dropped; report it too (E0051 "`(` is never closed:
  expected `)` before `}`", no fix). If a region (as in
  `1139-swallowed-brace-beside-unclosed-paren`, which reports it through `unclosed`): find the
  early return in `expect_closer` (`holding`, `is_stopped`, a held E0050) that drops it in this
  shape and let it report. Target: E0035, then E0051 at the `(` and at the `{`, both "before
  `}`"; the `{`'s E0051 has no fix, as every `swallowed_unclosed` one.
- **Re-paired `}` whose partner the skip swallowed (`})` at the outer lambda's indentation).**
  Today: E0035, inner `{` E0051, then E0050 "expected `:`, found `=`" at `let j`, and no E0051
  for the `fn`'s `{` at the end of input. Target = the `fn(x)` twin: E0035, E0051 for the inner
  `(` and inner `{` before `}`, E0051 for the `fn`'s `{` at the end of input; no E0050. The
  skip, at a re-paired `}` whose partner is an entry of its own `nest`, consumes the `}`, pops
  `nest` down to and including that partner, reports E0051 (as `swallowed_unclosed` does) for
  each entry above the partner, then resumes its normal stop rules, so the `)` after the `}` is
  taken by whoever owns it: a `nest` entry if the skip opened the `(`, otherwise the enclosing
  paren region's closer.

### #358, `comma_held_at_end`

Keep the exception (1134 stays as blessed) and make it test the last missing `,`, not the start
of the merged E0053: `missing_comma` records the end offset of each arm it adds an edit for
(a parser field beside `comma`, or the second element of the state), and
`comma_held_at_end` compares that offset with the last token's end.

## Errors and recovery

No new codes. Each fixed shape loses a cascade: 1117 drops its two E0050s, 1118 its E0050
"expected `=>`, found `}`", the nested-lambda shape its E0050 "expected `:`". Every reported
E0051 names a `{`, `(` the user must close; no `{` is reported twice.

## Spec gaps

The spec does not say where a missing `}` goes; PR-1 and PR-1b already record the heuristic.
New row PR-1c, which also rewrites PR-1's Limit sentence (tab, three-deep nest, deeper line):
- tab indentation is compared as written (bytes), falling back only when brace lines (or the
  line after a re-paired `}`) mix tabs and spaces;
- a balanced prefix is not read for indentation; a balanced item after the unclosed one still
  falls back (#381);
- a chain of re-pairings is accepted, with the width guard at its end;
- `repaired` lists only the `}` whose indentation pairing skipped stack entries; a differing
  `}` that pairs the top of the stack is an ordinary closer for the parser;
- 1123's plain reading is the intended one.

It narrows PR-1b: a skip no longer stops at a re-paired `}` whose partner is in its own `nest`
(it consumes it, #354 shape 2), and a swallowed `(` or `[` with no closer now gets its E0051
too. The E0053 hold tests the last missing comma, not the merged E0053's start.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0055-balanced-misindented-then-nested-bodies` | accepts | A balanced file is never read for indentation: a misindented `}`, a three-deep nest, a match whose arms all have `,` parse clean. The indentation rules only run on rejecting input |
| `parse/1117-tab-indented-unclosed-body` | rejects | Re-blessed: E0001, E0051 at the match's `{`, no E0050 |
| `parse/1118-balanced-item-before-unclosed-body` | rejects | Renamed from `1118-indent-pairing-count-falls-back`; E0051 at `fn b`'s match `{`, no E0050 |
| `parse/1123-deeper-line-after-closer-falls-back` | rejects | Unchanged; now the intended reading |
| `parse/1140-mixed-tab-space-indent-falls-back` | rejects | Tab-indented `{` lines, a space-indented `}` line: plain result |
| `parse/1141-chained-repair-finds-lambda-body` | rejects | Three-deep nest: E0035 and E0051 at the lambda's `(` and `{` |
| `parse/1142-swallowed-lambda-paren-at-repaired-closer` | rejects | E0035, E0051 at `(` and `{` before `}` |
| `parse/1143-repaired-closer-of-swallowed-lambda` | rejects | E0035, E0051 inner `(` and `{`, `fn` `{` at end of input; no E0050 |
| `parse/1144-several-arms-missing-commas-and-brace` | rejects | Two arms without `,`: E0053 alone |
| `parse/1145-refused-chain-closed-lambda` | rejects | Chain guard: a width-2 `}` popping a width-0 `{` refuses; one E0051 at the `fn`'s `{` |
| `parse/1146-other-style-line-after-closer-falls-back` | rejects | Tab-indented body, space-indented line after the re-paired `}`: plain result |
| `parse/1147-balanced-item-after-unclosed-body` (renamed by note 381) | rejects | A `None` link: plain result, pinned for #381 |

## Review

- spec-reviewer (design, 372d5ee7): fix-then-ship — 5 MAJOR fixed in the note, 2 MINOR fixed; balanced-item-after shape deferred (#381), end-of-input lambda shape deferred (#382)
- spec-reviewer (review, 6709d28d): fix-then-ship — 4 MAJOR fixed in fd4b1833 (held-error skip, other-style and mid-line cases, swallowed `[`), 1 MINOR fixed, 1 MINOR deferred (#389)
- rust-reviewer (review, 6709d28d): fix-then-ship — 3 MAJOR fixed in fd4b1833 (untested branches pinned), 3 MINOR fixed (dead guards removed); fix-placement gap found in the fix pass deferred (#393)
