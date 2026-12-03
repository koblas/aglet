---
name: agl-spec
description: How to read the AGL language specification, which lives in a Claude Docs doc rather than in this repo. Gives the doc and tab ids, explains how to page through a large tab and turn it into markdown with .claude/scripts/spec-md.py, says which tab is authoritative for what, and says how to record a gap or conflict without editing the doc. Invoke before implementing or reviewing anything that a spec rule governs.
---

The spec is the Claude Docs doc **"A language for agent-authored code: design brief"**,
<https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76>. Its doc id is
`d50f8a85-d032-4a62-9ebb-97393746a0d5`. Only the Claude Docs connector can read it
(`read`, which you may need to load with ToolSearch). Never fetch it from the web.

## Tabs

| Tab | Tab id | Body node id | Authority |
| --- | --- | --- | --- |
| Language specification (DOC-SPEC) | `5330a2b8-643c` | `b2112b6e-6b22` | Normative: syntax, rules, semantics, error codes, toolchain. Wins every conflict |
| Agent handoff notes (DOC-NOTES) | `a8f0e93f-b291` | `e3858816-f51e` | Invariants INV-1 to INV-12, decisions D-*, pitfalls IMP-*, weak points W-*, open questions P-* |
| Design brief (DOC-BRIEF) | `a31e24bd-1930` | `12821857-75cd` | Why a rule exists. Read it only when a rule looks arbitrary |
| Appendices: related work | `52b746d1-a228` | `2d9b40fe-e1cb` | Background. Rarely needed |

## Reading a tab

**First check for a cached export.** Look for `ls ~/.cache/agl-spec/`. The file name carries the
doc revision, as in `language-specification@rev2.md`. Use the cache when its rev matches the
doc's current one; a cheap `read` of the doc ref shows the current rev. Then read only the
sections you need, by heading: `rg -n '^#' <file>`, then `sed -n '<a>,<b>p' <file>`.

**To refresh the cache, export the tab.** One call returns the whole tab, code blocks included:

1. `export( container = {"kind":"project","id":"d50f8a85-d032-4a62-9ebb-97393746a0d5"}, file = "<tab id>", format = "markdown" )`. You may need to load the tool with ToolSearch first. The result is too large to show inline, so the harness saves it to a file.
2. `python3 .claude/scripts/spec-export.py <saved file>`. It decodes the result into `~/.cache/agl-spec/<tab>@rev<N>.md`. The cache sits outside the scratchpad so the next session can use it.

**To read one rule:**
- `read` the body node with `payload = {"kind":"search","text":"E0310"}`.
- A partial prose `read` can be converted with `.claude/scripts/spec-md.py`. Prefer export for anything larger than one section: converting the XML by hand is where content gets lost.

Doc ids, decision ids and section numbers are stable. Cite them as `DOC-SPEC 7`, `IMP-12`, `INV-5`.
In code, a module doc may name the spec section it implements ("spec section 1"). Other ids
(`IMP-*`, `D-*`, `L-*`) belong in design notes, decisions, conformance case names and commit
messages. A code comment states the rule itself.

## When the spec is silent, ambiguous or wrong

- **Silent or ambiguous.** Pick the reading that keeps every invariant. Pin it with a conformance case, and add a row to `docs/decisions.md` (an `L-`, `P-`, `T-` or similar prefix per area).
- **Self-contradictory, or an example that does not parse.** Treat it as a spec defect (W-2). Record it in `docs/decisions.md` under the area concerned, open a GitHub issue labelled `ruling` (see `agl-slice` → *Tracking work in issues*), and name it in your report to the user.
- **Breaks an invariant.** Stop and ask the user.
- **Never edit the doc** unless the user asks you to. It belongs to the user, and its "Open items" section (DOC-SPEC 16) is theirs to rule.

The doc changes. Before relying on a rule you read in an earlier session, check it again: read the tab with `{"kind":"view","sinceRev":<rev>}`, or read it in full.
