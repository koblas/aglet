---
name: agl-issue
description: How to write a GitHub issue for aglet that a person can read cold and an agent can pick up cheaply. Gives the title rule, the body shape for the three kinds (defect, slice, ruling), the word limits, and the lint and create commands. Invoke before opening or rewriting any issue on koblas/aglet, from either lane, a review, or a hand-off. Whether to open one at all is decided in agl-slice, Tracking work in issues.
---

Issue has two readers. Person who never saw session reads top. Agent picking it up reads all, pays tokens for every word. Top part same for both: what is wrong, shown, and what done looks like. Only pointers differ.

Whether to file: `agl-slice` → *Tracking work in issues* (bar, labels, duplicate search). This skill = how to write it.

## Title

- Says what is wrong or what gets built, plain words, as person would report it. `List literal rejected at a refined list return type (RC-8o)`.
- Decision or finding id last, in parentheses, when one exists. Never first: `RC-8o: …` tells reader nothing.
- No diagnostic code, issue number or id as subject. Name behaviour.
- ≤72 characters, no trailing period.

## Body

Sections in this order, `## ` headings spelled exactly. Nothing above first heading.

### defect (label `deferred`)

| Section | Holds |
| --- | --- |
| `## Summary` | 1–2 sentences, ≤60 words. What goes wrong and for whom. No ids, issue numbers, file names |
| `## Example` | Smallest program that shows it, fenced. Then line `Actual:` and line `Expected:` |
| `## Why now` | One line naming reason it is filed: `unsound accept`, `false reject` on plausible G1 task code, `G1 blocker`, or `deferred minor` from slice's own review |
| `## Done when` | `- [ ]` items reader can check: case that pins fix, case that pins what must stay rejected or accepted |
| `## Pointers` | For agent. Spec section, decision ids, design note, `path` + function, nearby cases, issue found in. One line each |
| `## Not in scope` | Optional. Neighbouring shapes this issue does not cover |

### slice (label `slice`)

`## Summary`, `## Why now`, `## Done when`, `## Pointers`; `## Example` and `## Not in scope` optional. `Why now` says what it unblocks. `Done when` lists what user of `agl` can do after, plus cases.

### ruling (label `ruling`)

| Section | Holds |
| --- | --- |
| `## Question` | One question user can answer, ≤60 words, no ids |
| `## Options` | Table: option, what follows from it (programs that change, cases that flip). ≥2 rows |
| `## Default` | Reading built meanwhile, and whether reversible. Once ruled: edit this section to `Ruled <date>: <answer>`, so nobody needs comments |
| `## Blocks` | What waits on answer, or `Nothing` |
| `## Pointers` | Spec text in conflict by section, decisions row, pinning case |

## Writing it

- **Top part plain.** Above `## Pointers`: words reader of language docs knows. Private ids (`IV-22n`, `INV-8`), paths, issue numbers go under Pointers. Summary must stand alone if rest deleted.
- **Point, never copy.** `DOC-SPEC 12, "len on List"`, not rule text. Link design note, don't retell it. Scout fetches.
- **No history.** Who found it, which review round, which session: one Pointers line (`Found in: #544 design review`) or dropped.
- **≤300 words above Pointers**, code and tables not counted. Over → issue is two issues, or retells record.
- **State in labels, not prose.** Kind, area, `g1` / `post-g1` / `g2`. Finishing PR says `Fixes #n`.
- **One issue, one fix.** Two reproducers needing different fixes = two issues.
- **Change of plan edits body.** Scope cut, ruling, new reproducer → rewrite section. Comments for discussion only; agent reads body alone.

## Lint, then create

Body in file under scratchpad (backticks break inline `--body`). One call:

```sh
.claude/scripts/issue-lint.py <defect|slice|ruling> "<title>" <file> \
  && gh issue create --title "<title>" --label <kind label> --label <area> --body-file <file>
```

Lint prints one line per problem, exits 1. Fix body, rerun; never create past failing lint. Rewriting existing issue: same lint, then `gh issue edit <n> --title "<title>" --body-file <file>`.

## Example

````markdown
## Summary

A list literal returned from a function whose return type is a length-limited list of a
refined element type is rejected, though each element and the length can be proved.

## Example

```agl
type Word = String matching "[a-z]+"
type Words = List<Word> len 1..=9

fn b() -> Words { ["abc"] }
```

Actual: `type-value-mismatch`, expected `Words`, found `List<String>`.
Expected: accepted.

## Why now

False reject on code a G1 task would plausibly contain.

## Done when

- [ ] `fn b` above checks clean, pinned by an accepting case.
- [ ] A literal with an element outside the pattern is still rejected, pinned by a rejecting case.

## Pointers

- Spec: DOC-SPEC 12, refinement table, `len` on `List`.
- Decisions: RC-8o. Design: `docs/design/544-refined-container-shape-match.md`.
- Code: `crates/agl-check/src/types/infer.rs`, list literal typing.
- Found in: #544 design review.
````
