# 053: Parser recovery batch

**Implements:** DOC-SPEC 1 (regions), 2 (grammar), 12 ("Tests", E0043), 14 (E0050, E0051,
E0053, E0231, E0800). One diagnostic per root cause (INV, handoff notes "front-end contract").
**Pitfalls:** IMP-4. **Status:** built

Clears #32 (D1, note 002), #179 (RS-1b, note 039), #38 (TS-D1–D3, note 022), #33 (D2, note
002) and #234 (LB-13, note 049).

## Scope

| In | Out |
| --- | --- |
| A record type, match, select, impl or interface body whose `{` is the outermost unpaired one no longer swallows the file (#32): item-level bodies, and a body before a column-1 item | Any recovery change for blocks (R3 already covers them). A body missing its `}` inside another body before an indented line (#250) |
| One diagnostic for the two select-arm cases of #179 | |
| E0043 for `expect [1] == [1]` and `expect -` NL `}`; E0800 alone for `impl Test` outside a test file (#38) | |
| Unit tests reach the two untested parser messages (#33) | |
| One `label_len` helper for the four places that decide a loop label (#234), no behaviour change | |

## Design

**Region kinds (#32).** `Region.block: bool` becomes `Region.kind: RegionKind`: `Plain`,
`Block`, `Arms` (match body), `Select { unclosed }`, `Record`, `Members` (impl and interface).
`Parser::new` runs one O(n) stack pass over raw `{` / `}` and keeps the unmatched openers,
ascending. A body is marked `Arms`, `Record` or `Members` only when its `{` is one of them
(`mark_if_unclosed`); otherwise it stays `Plain`. In a valid program every `{` is matched, so no
break below can reject one, and a bad line inside a closed body keeps its own E0050.
`at_region_break` in a Sensitive region:

- `Block`: unchanged (R3), a column-1 line starting with an item keyword. Ungated.
- `Arms`, `Select { unclosed: true }`: a line starting (any column) with an item keyword or
  `let` (a constant). An arm whose body unwound at a line ends there with no error of its own,
  so an outer body can break at the same line (a match inside a match arm).
- `Record`: a line starting with an item or a statement keyword. No field starts with either.
- `Members` (set only when the first member is indented; with column-1 members a column-1
  item line says nothing): a column-1 line with an item keyword, unless another region was reported unclosed
  at that token (`unclosed_at`). Otherwise an impl whose method lacks its `}`, followed by a
  column-1 `fn g() {}` and the file's last `}`, would give two E0051 and a stray `}`.
- When one line ends two bodies (a match and its block, both missing `}`), each gets its own
  E0051: the second is not held back, has no fix (its `}` would land where the inner one's
  does), only in Sensitive bodies, and not after a broken text literal between its opener and
  the line.
- The line where a region was reported unclosed is read in the wrong region, so `release` does
  not resume diagnostics there; they resume on the next line.
- `end_of_line` accepts a token at the start of a line: a body that unwound after a trailing
  `,` skipped the newline without consuming it.

**Select arms (#179).**
1. In `select_arm`, at a newline whose next token is `if`: one E0050 ("expected `if` or `=>`
   on the same line, found a line end"), then the newline is bumped and the guard and body parse
   as usual.
2. The `else =>` lookahead in `if_expr` (RS-8) applies only when the innermost region is a
   select body (`in_select_body`). Blocks, match bodies and lambdas push their own region, so a
   match inside a select arm reads `else` as the if's branch. There, `else =>` is one E0050 at
   `=>`, reported directly ("expected `{` or `if` after `else`, found `=>`: a match's catch-all
   arm is `_ =>`") so the idiom check does not call it a foreign lambda.

**Foreign test forms (#38).** In `idioms::foreign_test`:
- TS-D1: `[` counts as an operand after `expect` only when whitespace separates them, so
  `expect [1] == [1]` is E0043 and `expect[0]` stays E0032.
- TS-D3: the window counts significant tokens, not raw ones, so an error at the first token
  after `expect -` and a line end is E0043.
- TS-D2 (checker, `scope.rs`): no E0800 for the prelude `Test` as the target of an impl
  (inherent or `impl I for Test`); E0231 alone in any kind of file. Declaring a type of one's own clears it; E0800's advice
  would leave E0231 (design review). §14's E0800 wording is ruling #242.

**#33.** `parser/tests.rs` builds a `Parser`, exhausts its fuel, then calls `parse`; a
`#[cfg(test)]` module in `items.rs` runs `refine_def` on `Int`. Both assert the message.

**#234.** `agl_syntax::loops::is_label(name, colon) -> bool`: `lower :` (LB-6). `at_label`, the two label checks in the idiom scan, `label_of`
and `fmt`'s `while_true` call it.

## Errors and recovery

| Input | Before | After |
| --- | --- | --- |
| Record body missing `}`, then `fn g` | one E0050 at `fn`, rest of file lost | E0051 at `{`, rest parsed |
| Impl or interface body missing `}`, then column-1 `fn g` | `g` read as a member; interface: E0050 at its body | E0051 at `{`, `g` an item |
| Item-level `let x = match y {` missing `}` | swallows the file | E0051, rest parsed |
| Select guard on the next line | two E0050 | one E0050 |
| `if c { 1 }` NL `else => 2` in a match | E0053 and E0050 | one E0050 |
| A bad line inside a closed body (`pub b: Int`, `fn helper()` in a match) | one E0050 | unchanged |
| `impl Test { }` outside a test file | E0231 and E0800 | E0231 |

## Spec gaps

None new in the grammar. RS-8 is narrowed and TS-11 extended (decisions rows updated). New rows
PR-1 (where an unclosed body ends), PR-2 (`impl Test` outside a test file: E0231 alone; §14's
E0800 wording against §12 is ruling #242) and PR-3 (a select guard on the next line).

## Conformance plan

| Case | Accepts / rejects | Pins |
| --- | --- | --- |
| `parse/0051-column-one-members` | accepts | impl and interface with column-1 members, a const and a law, balanced braces |
| `parse/0052-body-lines-that-never-break` | accepts | a field type on the next line (`fn(Int) -> Int`), an arm body `fn(…)` or `return 1` on the next line, `if … { }` NL `else { }` in match and select arms |
| `parse/1098-unclosed-record-body` | rejects | one E0051; the later independent E0050 is still reported |
| `parse/1099-unclosed-impl-body`, `1100-unclosed-interface-body` | rejects | the same for impl and interface |
| `parse/1101-unclosed-match-item-level`, `1108-unclosed-select-body` | rejects | an item-level match and select |
| `parse/1102-unclosed-method-in-impl`, `1109-unclosed-law-in-interface` | rejects | nested unwind: one E0051 |
| `parse/1103-unclosed-match-and-block` | rejects | two E0051 |
| `parse/1107-closed-body-bad-line` | rejects | `pub b: Int` in a closed record, `fn helper()` in a closed match: one E0050 each |
| `parse/1110-unclosed-record-statement-line` | rejects | a record ends at a statement keyword |
| `parse/1111-unclosed-nested-bodies` | rejects | a match in a match arm, both unclosed: two E0051 |
| `parse/1112-unclosed-match-before-const` | rejects | a match ends at a `let` constant |
| `parse/1104-select-guard-next-line` | rejects | one E0050 |
| `parse/1105-match-if-else-arrow` | rejects | one E0050 in a match; a select nested in a match arm keeps RS-8's E0053; a match nested in a select arm gets E0050 |
| `parse/1106-foreign-expect-edges` | rejects | E0043 for `expect [1] == [1]` and `expect -` NL `}`; E0032 for `expect[0]` |
| `check/1280-impl-test-outside-test-file` | rejects | E0231 alone |
| `check/1281-impl-test-in-test-file` | rejects | E0231 alone |
| `check/1283-impl-iface-for-test-outside-test-file` | rejects | `impl Ord for Test`: E0231 alone |
| `check/0120-impl-local-in-test-file` | accepts | an inherent impl of a test file's own type |
| `items.rs` / `parser/tests.rs` unit tests | — | the two messages of #33 |

## Review

- spec-reviewer (design, uncommitted): fix-then-ship. 5 MAJOR (ungated Arms/Record break, TS-D2 root cause, missing accepting and rejecting cases, decisions rows), 3 MINOR (0051 validity, Record on statement keywords, note drift). All applied before code review.
- spec-reviewer (review, c2a89c4): fix-then-ship. 4 MAJOR: nested match in an arm, `let` after an unclosed match, the outer-brace limit (recorded in PR-1, deferred #250), `impl I for Test` (PR-2 extended). 3 MINOR: Members fix on column-1 members (Members now needs an indented first member), the `else =>` message outside a match (reworded, block case pinned in 1105), the note's scope line. All fixed in the fix pass.
- rust-reviewer (review, c2a89c4): fix-then-ship. 2 MAJOR: extra E0051 after a broken text literal (second E0051 only in Sensitive bodies, not after a text error), Members on column-1-member impls (indented first member required). 4 MINOR: `}`-deletion lossless test added, `is_label(name, colon)` and the `while` check in fmt, `unclosed_at` doc, the `For` guard (replaced by the impl-target check, pinned by 1283). All fixed in the fix pass.
