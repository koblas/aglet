# 404: Balanced items between unclosed ones, and a lexer error's bracket at a keyword line

**Implements:** DOC-SPEC 2 (delimiters, E0051); refines decision PR-1d (new row PR-1e).
**Pitfalls:** one diagnostic per root cause. **Status:** built

## Scope

Closes #404 (PR-1-U) and #405 (PR-1-V), both deferred from note 381's review. Parser recovery
only, in `crates/agl-syntax/src/parser/mod.rs` (`unmatched_braces`, `pair_braces`, new
`balanced_items`, `expect_closer`, new `lex_hold`). No new codes.

## Design

- **#404, a balanced item between two unclosed ones.** `balanced_items` splits the part of the
  file the indentation pass reads (`from..to`, after the balanced prefix and before the balanced
  tail) at each item keyword at column 1 (`starts_item`, as `balanced_tail` reads one), and keeps
  each piece from such a keyword to the next whose braces balance on their own. A stack pass
  pairs a balanced piece's braces inside it whatever lies around it, so its plain pairing is its
  own: `pair_braces` takes those ranges as `skip`, the plain pairs in them are left out of the
  comparison, and the tab-and-space check ignores their brace lines. The rest is read in one
  pass, as before; the issue's "a pass per unclosed item" was not needed, and one pass keeps
  every existing case's result. A piece with a `}` too many is not balanced and is read: the
  plain result stands there, as before (unit test `a_balanced_item_between_unclosed_ones_is_not_read`).
- **#405, a held lexer error's bracket at a keyword line.** Note 328 kept a held `(` unreported
  at a `let` line (1136): the held E0050 inside it is a parser error, and the parser cannot say
  where the arguments it lost were to end. A lexer error (E0018) differs: the parser reads around
  the bad character, so the bracket's contents parse and its missing closer is a root cause of
  its own, as its unheld twin (`h(a + 1` NL `let`) reports. `lex_hold` records the error token
  that started a hold, set only when nothing was held before, and cleared wherever the hold
  ends and whenever a parser error is held back behind it (`h(@ +,` loses arguments as 1136
  does: the E0018 alone, 1177). At a region break, `expect_closer` now treats the bracket as its
  own cause while `lex_hold` is set, with `held_bracket_unclosed`'s guards unchanged. The lexer
  error may lie before the bracket too (`@ h(x + 1`, 1176): the hold's statement still has no
  parser error. The same holds at a column-1 item line (1178). Nested
  `f(g(x @` reports both, the outer one with no fix, as PR-1d does at a closer (1164, 1174):
  the unheld `f(g(x` reports only `g(`, holding `f(` back behind it, but with the hold already
  taken by the E0018, holding `f(` back would leave it for after the fix (the fix sweep's
  rule). A parser error reported before the lexer error keeps the hold a parser one
  (1173), and a release clears `lex_hold` with the hold, so a lexer error before a lambda body
  whose last line holds a parser error does not make the outer `(` its own cause (1175).

## Errors and recovery

No new codes. New E0051s: each unclosed match `{` in 1171 (the two E0050 cascades are gone);
the `(` in 1166 and the `[` in 1172 at a `let` line, with their fixes. 1136 and 1173 keep the
E0050 alone.

## Spec gaps

Where a missing closer goes stays a heuristic (PR-1 to PR-1d). Recorded as PR-1e.

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0055-balanced-misindented-then-nested-bodies` | accepts | Unchanged: a balanced file is never read for indentation |
| `parse/1171-balanced-item-between-unclosed-items` | rejects | #404: E0051 at each match's `{`, no E0050 |
| `parse/1166-held-error-paren-at-keyword-line` | rejects | Re-blessed: E0018 and E0051 at the `(` before `let` |
| `parse/1172-held-error-bracket-at-keyword-line` | rejects | The same for a `[` |
| `parse/1173-parse-error-then-lexer-error-holds-paren` | rejects | E0050 before the E0018 in the `(`: the E0050 alone, as 1136 |
| `parse/1174-nested-parens-lexer-error-at-keyword-line` | rejects | `f(g(x @` at a `let` line: E0051 at both `(`, the outer one with no fix |
| `parse/1175-released-lexer-hold-not-paren-cause` | rejects | A lexer error, then a lambda body ending in an E0050: the `(` stays unreported |
| `parse/1176-lexer-error-before-paren-at-keyword-line` | rejects | `@ h(x + 1` before `let`: E0018 and E0051 at the `(` |
| `parse/1177-held-parse-error-after-lexer-error-holds-paren` | rejects | `h(@ +,` before `let`: the E0018 alone, as 1136 |
| `parse/1178-held-error-paren-at-column-one-item` | rejects | `h(@ + 1` right before a column-1 `fn`: E0018, E0051 at the `(` and at the body's `{` |
| `parse/1136-held-paren-break-not-unclosed-brace` | rejects | Unchanged: a held parser error keeps its `(` at a keyword line |

## Review

Left: a hold over an unclosed bracket can drop a later line's own error (`h(@` NL `let j = 3 +,`;
the unheld `h(x` does too), predating this slice: #418.

Design review folded into the code review, as in note 381: the note was written with the code.
- spec-reviewer (review, ec082532): fix-then-ship — 2 MAJOR fixed (a parser error held behind the lexer error, 1177; a lexer error before the bracket, 1176), 1 MAJOR predating the slice deferred (#418), 2 MINOR fixed (column-1 item line, 1178; unit test cited in PR-1e)
- rust-reviewer (review, ec082532): fix-then-ship — 2 MAJOR fixed (nested brackets, 1174; the `lex_hold` clear, 1175), 2 MINOR fixed (`item_start_at` shared, keyword checked first)
- spec-reviewer (review round 2, d677cd0d): ship — 1 note: recover.rs's dropped E0031 leaves `lex_hold` set, harmless since the closer path clears it
