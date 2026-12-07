# 381: A balanced tail, held errors' brackets, and fixes inside broken text

**Implements:** DOC-SPEC 2 (delimiters, E0051); refines decisions PR-1c (new row PR-1d).
**Pitfalls:** one diagnostic per root cause. **Status:** built

## Scope

Closes #381 (PR-1-Q), #382 (PR-1-R), #389 (PR-1-S), #393 (PR-1-T). Parser recovery only, in
`crates/agl-syntax/src/parser/mod.rs` (`unmatched_braces`, new `balanced_tail`,
`expect_closer`, new `held_bracket_unclosed`, `unclosed`, `swallowed_unclosed`). No new codes,
no new data types beyond a `swallowed_closers` field. Left out: a balanced item *between* two
unclosed ones still falls back (#404); a held `(` at a keyword line stays unreported (`parse/1136`,
note 328; `parse/1166`, #405).

## Design

- **#381, a balanced item after the unclosed one.** `balanced_tail` walks the tokens back from
  the end, counting unpaired `}`, and returns the earliest token after the plain pass's settled
  point that is an item keyword at column 1 (`item_keyword`, shared with `line_keyword`: a
  comment, a statement or a lambda there does not count; 1160 and the unit test
  `a_balanced_tail_is_read_only_from_an_item_keyword`) with the rest of the file brace-balanced (stopping at the
  first `{` that has no `}` in its tail). The indentation pass reads only the braces before that
  point; the tail keeps its plain pairing, which is its own since it is balanced. A balanced
  tail holds no plain-open `{`, so every `{` the pass must place is still read. 1147 now marks
  the match's `{` (E0051 alone, no E0050); 1154 has a balanced item on each side.
- **#389, a held error's unclosed `(`.** Ruled: the `(` is its own root cause at any enclosing
  closer, not only at a re-paired `}`. `expect_closer` already reported it after the skip that
  follows a held error stopped at a re-paired `}`; it now does so at any enclosing closer and at
  the end of input, and also when the region reaches that closer without a skip (`h(@` NL `}`).
  `held_bracket_unclosed` holds the guards: `)` or `]` (a `{` only at a re-paired `}`, as
  before), no broken text literal after the opener, no closer of it before here, and no
  diagnostic already at this token (`h(a +` NL `}` keeps its E0050 at `}` alone, 1163). `unclosed`
  takes `own` and pushes the E0051 past the hold (1162 has no skip). When an inner bracket's
  E0051 already sits at this token (`g(1, h(1` NL `}`, 1164), both are reported and the outer
  one has no fix, as PR-1 does for two bodies ending at one line: the inner fix's `)` would be
  the one added. So does a bracket with an unclosed bracket of its kind inside it that a held
  skip swallowed unreported (`inner_unclosed`, 1169). In an `f` literal the placeholder now reports E0007 for the held `(` (1167). A keyword line is left out on purpose: 1136
  pins it.
- **#382, swallowed brackets at the end of input.** `swallowed_unclosed` also reports at the end
  of input, where no region reports a swallowed bracket, still only inside a bracket region (a
  top-level skip's brackets stay its E0050's). Each report records the bracket's closer
  (`swallowed_closers`). With #389 the call's `(` (a region
  whose skip ran to the end of input after E0035) is reported too, so the shape matches its
  `fn(x)` twin. A bracket unclosed at the end of input after such a report loses its fix when a
  swallowed bracket has the same closer: the closer added there would close that one first
  (`fixes_clear_their_diagnostics`; 1158 a `{` in a body, 1165 a `(` in a call). A `(` or `[`
  at the end of input with an unclosed one of its kind inside also has no fix (1170); braces are
  not counted, since indentation re-pairs them (1143).
- **#393, a fix inside broken text.** `unclosed` drops the fix when the token the closer would
  follow lies in a text literal with no closing quote before it on its line (`in_open_text`:
  scanning back, a `StrStart` before any `StrEnd` or line end). That covers a string's piece and
  an `f` literal's open placeholder (1161); a closed backtick text keeps its fix (1153), and so
  does a body after a broken string on an earlier line (1168).

## Errors and recovery

No new codes. New E0051s: a held error's `(`/`[` at an enclosing closer or the end of input
(1155–1158, 1162, 1164); a swallowed bracket at the end of input (1158, 1165); E0007 in a placeholder (1167). Dropped: 1147's E0050 cascade; the
E0051 fixes in 1158 (`fn` body), 1159, 1161, 1164 (outer `(`) and 1165 (call `(`).

## Spec gaps

Where a missing closer goes stays a heuristic (PR-1 to PR-1c). Recorded as PR-1d.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0055-balanced-misindented-then-nested-bodies` | accepts | Unchanged: a balanced file is never read for indentation |
| `parse/1147-balanced-item-after-unclosed-body` | rejects | Renamed from `…-falls-back`: E0051 at the match's `{`, no E0050 |
| `parse/1154-unclosed-item-between-balanced-items` | rejects | Balanced misindented items before and after: E0051 at the middle match's `{` |
| `parse/1155-held-error-paren-before-closing-brace` | rejects | E0018 and E0051 at the `(` before a plain `}` |
| `parse/1156-held-error-paren-at-end-of-input` | rejects | E0018, E0051 at the `(` and the `fn`'s `{` |
| `parse/1157-held-error-paren-before-enclosing-bracket` | rejects | E0018 and E0051 at the `(` before `]` |
| `parse/1158-swallowed-lambda-brackets-at-end-of-input` | rejects | E0035, E0051 at the `fn`'s `{` (no fix), the call's `(` and the lambda's `{` |
| `parse/1159-unclosed-body-fix-skips-broken-string` | rejects | E0005, E0051 at the `if`'s `{` with no fix |
| `parse/1160-column-one-comment-in-unclosed-item` | rejects | A comment at column 1 in the unclosed item is not a tail start: E0051 at the match's `{` |
| `parse/1161-unclosed-body-fix-skips-open-placeholder` | rejects | `f"a{x` last line: E0005, E0051 with no fix |
| `parse/1162-held-error-paren-right-before-closing-brace` | rejects | `h(@` NL `}`: E0018, E0051 at the `(` with no skip |
| `parse/1163-error-at-closer-holds-paren` | rejects | `h(a +` NL `}`: E0050 at `}` alone |
| `parse/1164-nested-unclosed-parens-share-closer` | rejects | `g(1, h(1` NL `}`: E0051 at both `(`, the outer one with no fix |
| `parse/1165-swallowed-paren-drops-call-paren-fix` | rejects | E0035 skip swallows `h(`: the call's `(` loses its fix, the `fn`'s `{` keeps it |
| `parse/1166-held-error-paren-at-keyword-line` | rejects | E0018 alone at a `let` line (#405) |
| `parse/1167-held-error-paren-in-placeholder` | rejects | `f"a{h(@ 1}"`: E0007 and E0018 |
| `parse/1168-unclosed-body-fix-after-broken-string-line` | rejects | A broken string on an earlier line: the body's E0051 keeps its fix |
| `parse/1169-held-skip-hides-inner-paren-from-fix` | rejects | `g(@, \|y\| h(y` in a re-paired body: E0018, E0051 at `g(` with no fix |
| `parse/1170-nested-unclosed-parens-at-end-of-input` | rejects | `g(1, h(1` at the end of input: the outer `(` has no fix |
| `parse/1136-held-paren-break-not-unclosed-brace` | rejects | Unchanged: a keyword line is not a closer |

## Review

Design review was folded into the code review: the note was written alongside the code, and
spec-reviewer judged both on the diff.
- spec-reviewer (review, 1b0cc6e3): fix-then-ship — 5 MAJOR: shared-spot `(` (1164), swallowed-closer kind (1165), unpinned guards (1162, 1163, 1167, unit test) fixed; balanced item between two unclosed ones deferred (#404), keyword line deferred (#405, pinned by 1166); 2 MINOR fixed (1168 pins the line bound; note wording)
- rust-reviewer (review, 1b0cc6e3): fix-then-ship — 1 MAJOR fixed (unit test for `balanced_tail`), 1 MINOR fixed (`item_keyword` shared with `line_keyword`), 1 MINOR declined (1158 keeps the issue's `|x|` shape), 1 MINOR noted (`unclosed` branch chain)
- spec-reviewer (review round 2, 5af421c7): fix-then-ship — 2 MAJOR fixed (a held skip's unreported inner `(`, 1169; shared spot at the end of input, 1170)
