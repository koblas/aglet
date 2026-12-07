# 328: An unclosed body swallowed by a skip, or held back by an arm error

**Implements:** DOC-SPEC 15 (one diagnostic per root cause), decision PR-1 (notes 053, 067).
**Pitfalls:** none specific. **Status:** built

## Scope

Issue #328 (PR-1-M), the two shapes note 067 left with no E0051 for the body missing its `}`:

- **a.** An earlier error's recovery skip swallows the `{` inside a bracket, and the skip stops
  at a re-paired `}` (note 067) that is not the partner of the skip's own region. Example: a
  foreign lambda `xs.map(|x| {` whose body has no `}`, inside a function. Today: E0035 only.
- **b.** An arm body (match or select) whose `{` has no `}`, after an error in one of its arms.
  The E0051 at the region break (`let` line) is held back by that error. Today: E0050 only.

Out of scope, split to #347 (PR-1-N): the three shapes where the indentation pass falls back to
the plain result (a tab, a three-deep nest with a mismatched pairing, a deeper line after the
re-paired `}`). They stay pinned by `parse/1117`, `1118`, `1123`.

## Design

Three small changes in `crates/agl-syntax`; no new type, module or API.

1. **`swallowed_unclosed`** (`parser/mod.rs`). Today it reports only when the skip stops at a
   re-paired `}` whose partner is the skip's own region's `{`. It now reports when the skip
   stops at *any* re-paired `}` (note 067), inside a region with an opener. The `{` the skip
   swallowed belongs to no region, so only the skip can report it. A swallowed `{` with a broken
   text literal between it and the stop (`text_error_between`) is skipped: the literal may be
   what swallowed its `}` (PR-1). A bracket region (`(` or `[`) unclosed at the `}` where the
   skip reported a swallowed `{` reports nothing when its own closer lies among the swallowed
   tokens (`g(xs.map(|x| {` NL `x + 1` NL `), 2)`); a bracket with no closer there still
   reports its E0051 (`parse/1139`).
2. **`unclosed`, held back** (`parser/mod.rs`). A new branch before the plain `report`: when
   diagnostics are held, the region's `{` has no `}` in the file (`unmatched_braces.open`), the
   current token is a region break, the parser is not stopped, no text error lies between the
   `{` and here, and the held diagnostic is not an E0053 right after the last token, the E0051
   is pushed anyway. The brace pass is lexical, so a marked `{` has no `}` whatever the held
   error was: the missing `}` is a root cause of its own. Two exceptions:
   - **A text error between.** A broken literal or a backtick string may hide the `}`;
     fixing it brings the `}` back, so the E0051 would be its cascade.
   - **An E0053 at the body's end** (`match x {` NL `1 => 1` NL `let j`): the last arm's `,`
     and the body's `}` are missing at one spot. The E0053 stands for both, and adding the `,`
     brings the E0051 back. Without this exception, fixing the inner E0051 of `parse/1111` would
     surface the outer arm's E0053 and the outer E0051 at once.
3. **Text errors** (`lib.rs`). The positions the parser treats as broken text literals gain an
   E0042 backtick string whose span holds a `}`. `lex_backtick` runs to the next backtick
   anywhere in the file, so it can hide a `}` exactly as an unclosed `"` does; one that holds
   no `}` hides nothing. A closed
   `/* … */` that contains a `}` is not added: fixing the comment does not bring the `}` back.

Reach of change 2, by region kind (probed on `main`):
- `Arms`, `Select { unclosed: true }`: the change. Held after an arm error until the break.
- `Block`: a change when the held error is one a statement boundary does not release (an
  E0024 `let mut`, an arm error inside the block): the R3 break at a column-1 item now reports
  the block's E0051 too (`parse/1138`). After a plain E0050 the boundary already releases it.
- `Members`, `Record`: no change seen; their breaks are reached after a release or not at all.
- Insensitive regions open with `(` or `[`, never in `unmatched_braces.open`: no change.

## Errors and recovery

No new code. Shape **a** gives E0035 plus one E0051 at the lambda's `{`, "before `}`", no fix
(the `}` it would need is already the function's). Shape **b** gives the arm's E0050 plus one
E0051 at the select's (or match's) `{`, "before `let`", with the fix after the last arm. An
arm body breaking at a column-1 item gives its own E0051 beside the function's (note 053). A
closed arm body with an arm error gives the E0050 alone. `parse/1121` gains an E0051 for the
`{` the paren skip swallowed (`x {`, three `{` and one `}` in the file): the change it pins.

Left, to #354: when the foreign lambda's `(` has no `)` either (`xs.map(|x| {` with neither
closer), the `(` gets no E0051, though `xs.map(fn(x) {` gives one; and a skip whose re-paired
`}`'s partner was itself swallowed (two nested foreign lambdas) still cascades an E0050 and
loses the function's E0051 at the end of input, as on `main`.

## Spec gaps

None new. A row PR-1b in `docs/decisions.md` narrows PR-1's Limit sentence: the two #328
shapes are reported; the fallback shapes go to #347, the remainders above to #354.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0054-closed-lambda-and-arm-bodies` | accepts | Lambda and select bodies nested in a function, all closed: no diagnostic |
| `parse/1019-skip-swallows-unclosed-lambda-body` | rejects | Shape a (the `)` present): E0035 and one E0051 at the lambda's `{` |
| `parse/1127-unclosed-select-after-arm-error` | rejects | Shape b, select: E0050 and one E0051 at the select's `{` |
| `parse/1128-unclosed-match-after-arm-error` | rejects | Shape b, match: E0050 and one E0051 at the match's `{` |
| `parse/1129-closed-select-arm-error-alone` | rejects | A closed select body with an arm error gives the E0050 alone (no break is read there) |
| `parse/1130-swallowed-brace-after-backtick-text` | rejects | Change 1's text guard: a backtick string over lines after the swallowed `{` hides its `}`, so no E0051 (an E0005 shape would do too, but its safe fix closes the string with the `}` still inside, which the fix sweep reads as no progress) |
| `parse/1131-held-arm-error-then-broken-text` | rejects | A second pin of the E0053 exception (the E0053 after the broken literal is the held one); the text guard itself is pinned by 1133, since an E0005 shape fails the fix sweep (its safe fix leaves the `}` inside the string) |
| `parse/1132-unclosed-match-at-column-one-item` | rejects | An arm body breaking at a column-1 item after an arm error: its own E0051 beside the function's |
| `parse/1133-held-arm-error-then-multiline-backtick` | rejects | Change 3: a backtick string over lines hides the `}`, so no E0051 |
| `parse/1134-last-arm-missing-comma-and-brace` | rejects | The E0053 at the body's end holds the E0051 back |
| `parse/1135-backtick-without-brace-hides-nothing` | rejects | Change 3: a backtick string over lines with no `}` keeps the E0051 at the end of input |
| `parse/1136-held-paren-break-not-unclosed-brace` | rejects | The marked-`{` gate: a held `(` region at a `let` break gives the E0050 alone |
| `parse/1137-swallowed-brace-owns-bracket-closer` | rejects | The bracket whose `)` the skip swallowed reports nothing beside the swallowed `{` |
| `parse/1138-held-statement-error-then-column-one-item` | rejects | A Block held by an E0024 reports its E0051 at a column-1 `fn` |
| `parse/1139-swallowed-brace-beside-unclosed-paren` | rejects | A bracket whose closer is missing keeps its E0051 beside the swallowed `{`'s |
| `parse/1121-paren-skip-stops-at-closer` | rejects | Re-blessed: the swallowed `x {` gets its E0051 |

## Review

- spec-reviewer (design, draft): fix-then-ship — 5 MAJOR fixed before code (text guard on
  change 1; change 2 cascades after a multi-line backtick, fixed by change 3; 1019 input closes
  its `)`; the open-region narrowing dropped; guard cases 1130, 1131, 1133 added), 2 MINOR: 1132
  added; the claim about bodies between the skip's region and the partner dropped
- spec-reviewer (review, 76b73fe6): fix-then-ship — 3 MAJOR fixed (an E0042 counts as a text
  error only when it holds a `}`, 1135; a bracket whose closer the skip swallowed reports
  nothing beside the swallowed `{`, 1137; the marked-`{` gate pinned by 1136), 1 MINOR fixed
  (1131 relabelled as a second E0053-exception pin; an E0005 shape for the text guard fails
  the fix sweep, so 1133 pins it)
- rust-reviewer (review, 76b73fe6): fix-then-ship — 2 MAJOR fixed (the end-of-input E0051 lost
  after a backtick on the opener's line, by the same `}` rule, 1135; the Block reach corrected
  in this note and pinned by 1138), MINORs: a redundant `holding` write removed; the E0053
  hold missing a multi-arm match deferred (#358)
- spec-reviewer (review round 2, 737d8284): fix-then-ship — 1 MAJOR fixed (the bracket
  suppression held only when that bracket's closer lies between its opener and the stop;
  1139)
