# 067: Finding the nested body that is missing its `}`

**Implements:** DOC-SPEC 15 (one diagnostic per root cause), decision PR-1 (note 053).
**Pitfalls:** none specific. **Status:** built

## Scope

Issue #250 (PR-1-L). The unmatched-brace pass of PR-1 pairs `{` and `}` with one stack and
marks the `{` left over. When a body inside another body is missing its `}`, the last `}`
pairs with the inner `{`, so the *outer* one is marked. Two shapes then give more than one
diagnostic per root cause:

- **a.** A match missing its `}` inside a function, followed by an indented statement: E0051
  on the function's `{` at the end of input, E0050 at `let` and at `+`.
- **b.** An impl method missing its `}`, followed by an indented member: E0051 on the impl's
  `{`, E0050 at the next member's name.

This slice marks the inner brace in those shapes and gives a marked block one more break.
Everything else in PR-1 stays as it is.

## Design

`unmatched_braces` (`parser/mod.rs`) becomes two passes:

1. **Plain pass**, as today. If it leaves no `{` over, the result is empty and nothing below
   runs: a balanced file is never touched, whatever its indentation.
2. **Indentation pass**, only when the plain pass left braces over. A stack of `(index,
   indent)`, where `indent` is the count of leading spaces of the line the `{` is on. At a
   `}` that is the first token on its line, with indent `c`: if the top's indent is greater
   than `c` and some entry below has indent exactly `c`, pop and mark every entry above that
   one (each is a body whose `}` is missing), then pop that one as the pair. Otherwise pop
   the top, as the plain pass does. A `}` that is not first on its line pops the top.
3. **Fallback.** The indentation result is used only if no line it reads is indented with a
   tab, and every `}` it pairs differently from the plain pass pairs a `{` the plain pass left
   over, and the first line after it is not indented deeper than it (a deeper line says the
   body goes on, so the `}` is misindented, not that body's end). Otherwise the plain result
   stands (`parse/1116`, `1118`, `1123`).

The `}` tokens the indentation pass paired differently are kept with their `{`
(`Unpaired::repaired`). The parser honours them: a region whose `{` is not a `}`'s partner
is unclosed at that `}` (E0051 "before `}`") and leaves it to its owner, and a recovery skip
stops there instead of matching it against a `{` it skipped. Without this, the parser would
give the `}` to the innermost region and the outer body, now unmarked, would lose its break
(`parse/1115`).

At a re-paired `}`:
- the E0051 of a body that ends there is not held back by an earlier error, and its fix goes
  after the last token on a line indented deeper than the body's `{` line; the fix is dropped
  when another `{` with no `}` lies inside the body, since that `{` would take the `}`;
- an E0050 or E0053 at that `}` is dropped when the statement or arm that meets it starts on
  a line at or left of the body's `{` line, which by indentation is not in the body: the
  E0051 is its cause (`parse/1122`). An error in a line inside the body is its own and is
  kept (`parse/1125`, `1126`);
- a recovery skip that stops there reports E0051 for a `{` it swallowed that has no `}`,
  other than the token its own error was reported at, when no open region will report
  one there (`parse/1124`).

`at_region_break`, `RegionKind::Block`: today a column-1 line starting with an item keyword
(R3). Added: when the block's own `{` is marked, a line starting with an item keyword at a
column at or left of the opener line's indent. This is what shape **b** needs: `fn twice`
at column 3 ends `get`'s body, whose `{` line is indented 2. The impl's `{` is no longer
marked, so its `Members` region stays plain and `fn twice` is read as its next member.

Shape **a** needs no new rule: once the match's `{` is marked, the existing `Arms` rule ends
it at the line starting with `let`.

## Errors and recovery

No new code. Shape **a** gives one E0051 at the match's `{`, "before `let`", with the fix after
`_ => 1,`; the function body then closes at its own `}`. Shape **b** gives one E0051 at
`get`'s `{`, "before `fn`", with the fix after `self.a`; no E0051 on the impl and no E0050 at
`twice`. Cases where the marked brace does not change (1098–1112) keep their diagnostics;
1102's mark moves from the impl to the method, with the same output.

## Spec gaps

None new. PR-1 already records that the body with a missing `}` is found by a heuristic over
the raw braces; this refines the heuristic. The PR-1 row loses its "Limit" sentence and gains
the indentation rule and the new cases.

A marked block does not break at *any* line at or left of its opener's indent: the design
review ruled it out of this slice (it would end closed blocks at a merely misindented line).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0053-misindented-closed-bodies` | accepts | A balanced file whose `}` columns mislead: no diagnostic, the indentation pass never runs |
| `parse/1113-unclosed-match-in-fn-body` | rejects | Shape a: one E0051 at the match's `{` |
| `parse/1114-unclosed-method-indented-member` | rejects | Shape b: one E0051 at the method's `{`, plus an unrelated E0050 in a later function |
| `parse/1115-unclosed-last-method` | rejects | The last method missing its `}`: E0051 before the re-paired `}`, which closes the impl |
| `parse/1116-misindented-closer-falls-back` | rejects | A misindented `}` inside a body that is closed: the plain result, as on `main` |
| `parse/1117-tab-indented-unclosed-body` | rejects | Tab-only indentation, compared in bytes: the match missing its `}` is marked (note 347) |
| `parse/1118-balanced-item-before-unclosed-body` | rejects | A balanced item before the unclosed one is not read for indentation: `fn b`'s match is marked (note 347) |
| `parse/1119-unclosed-method-left-of-member` | rejects | The block break at a member strictly left of the opener's indentation |
| `parse/1120-stray-body-skip-stops-at-closer` | rejects | A line skip (a body on an interface method) stops at the re-paired `}`, which closes the interface |
| `parse/1121-paren-skip-stops-at-closer` | rejects | A closer skip (a bad token in a call) stops at the re-paired `}` |
| `parse/1122-unclosed-match-before-expression-line` | rejects | A match missing its `}` before an expression line: one E0051, no cascade at the `}` |
| `parse/1123-deeper-line-after-closer-falls-back` | rejects | A deeper line right after the re-paired `}`: the plain result, as on `main` |
| `parse/1124-skip-swallows-unclosed-brace` | rejects | A skip swallows a `{` with no `}`: its E0051 is still reported |
| `parse/1125-arm-comma-kept-before-closer` | rejects | An arm inside the body missing its `,`: E0053 kept beside the E0051 |
| `parse/1126-incomplete-statement-kept-before-closer` | rejects | A statement inside the body left incomplete: E0050 kept beside the E0051 |

Unit tests in `parser/tests` for `unmatched_braces`: the inner brace is marked in both
shapes; a tab-indented file and a count mismatch fall back to the plain result.

## Review

- spec-reviewer (design, uncommitted draft): fix-then-ship — 3 MAJOR fixed before commit
  (the parser now honours re-paired `}`; the fallback compares pairings, not counts; cases
  1115–1119 added), 1 MINOR partly fixed (1119 pins a member strictly left; a deeper item
  keyword inside a marked block has no case, since no item may appear there)
- rust-reviewer (review, b47115e): fix-then-ship — 2 MAJOR fixed (indentation read through a
  shared line-start table, so neither pass nor the block break is quadratic in line length);
  MINORs fixed: one indentation helper, plain pass without a fake source, corpus helpers
  tested, `spec_examples.rs` has one `dir()`. Each re-paired-`}` branch was neutered in turn:
  the `expect_closer` one in the unclosed branch was redundant (removed); the two skip
  branches are now pinned by 1120 and 1121. Not done: a pinned spec-example count, since
  that corpus is regenerated from the spec and its size moves with each revision
- spec-reviewer (review, b47115e): fix-then-ship — 3 MAJOR fixed (E0051 at a re-paired `}` no
  longer held back, cascades there dropped, fix placed by indentation; a deeper line after a
  re-paired `}` falls back; the skip branches pinned by 1120, 1121 and 1124), 1 MINOR fixed
  (the PR-1 row keeps a Limit sentence). Limits left, deferred to #328: a body whose `{`
  an earlier error's skip swallowed inside a bracket, and an unclosed select body after an
  arm error, are not reported (main reported an E0051 on the outer brace instead); three-deep
  nests, tabs and mismatched pairings fall back to the plain pass
- spec-reviewer (review round 2, 0d5951f): fix-then-ship — 1 MAJOR fixed (the cascade drop at a
  re-paired `}` is limited to a statement or arm outside the body by indentation; 1125, 1126)
- rust-reviewer (review round 2, 0d5951f): fix-then-ship — 1 MAJOR fixed (each line's
  indentation is measured once into a line table, so a wide indent before many braces is
  linear: 100k spaces and 100k braces on one line parse in 0.3 s)
