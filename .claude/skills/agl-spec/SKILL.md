---
name: agl-spec
description: How to read the AGL language specification, which lives in a Claude Docs doc rather than in this repo. Gives the doc and tab ids, explains how to page through a large tab and turn it into markdown with .claude/scripts/spec-md.py, says which tab is authoritative for what, and says how to record a gap or conflict without editing the doc. Invoke before implementing or reviewing anything that a spec rule governs.
---

Spec = Claude Docs doc **"A language for agent-authored code: design brief"**,
<https://claude.ai/artifact/TJxeMXqixYmDNkVNbEWp76>. Doc id
`d50f8a85-d032-4a62-9ebb-97393746a0d5`. Only Claude Docs connector can read it
(`read`, may need loading via ToolSearch). Never fetch from web.

## Tabs

| Tab | Tab id | Body node id | Authority |
| --- | --- | --- | --- |
| Language specification (DOC-SPEC) | `5330a2b8-643c` | `b2112b6e-6b22` | Normative: syntax, rules, semantics, error codes, toolchain. Wins every conflict |
| Agent handoff notes (DOC-NOTES) | `a8f0e93f-b291` | `e3858816-f51e` | Invariants INV-1 to INV-12, decisions D-*, pitfalls IMP-*, weak points W-*, open questions P-* |
| Design brief (DOC-BRIEF) | `a31e24bd-1930` | `12821857-75cd` | Why rule exists. Read only when rule looks arbitrary |
| Appendices: related work | `52b746d1-a228` | `2d9b40fe-e1cb` | Background. Rarely needed |

## Reading a tab

**Check cached export first.** Look for `ls ~/.cache/agl-spec/`. File name carries doc revision, e.g. `language-specification@rev2.md`. Use cache when rev matches doc's current rev; cheap `read` of doc ref shows current rev. Read only needed sections by heading: `rg -n '^#' <file>`, then `sed -n '<a>,<b>p' <file>`.

**Refresh cache: export tab.** One call returns whole tab, code blocks included:

1. `export( container = {"kind":"project","id":"d50f8a85-d032-4a62-9ebb-97393746a0d5"}, file = "<tab id>", format = "markdown" )`. May need loading tool via ToolSearch first. Result too large for inline; harness saves to file.
2. `python3 .claude/scripts/spec-export.py <saved file>`. Decodes result into `~/.cache/agl-spec/<tab>@rev<N>.md`. Cache sits outside scratchpad so next session can use it.

**Read one rule:**
- `read` body node with `payload = {"kind":"search","text":"E0310"}`.
- Partial prose `read` convertible with `.claude/scripts/spec-md.py`. Prefer export for anything bigger than one section: hand-converting XML is where content gets lost.

**Site copy.** `docs/spec/` = tab copied for site readers, one page per section. Never edit by hand. After doc changes and a slice lands that relies on new text: export, `spec-export.py`, then `python3 .claude/scripts/spec-site.py ~/.cache/agl-spec/language-specification@rev<N>.md`, paste printed `nav` lines into `mkdocs.yml` if section list changed, commit as `docs(spec): …`.

Doc ids, decision ids, section numbers stable. Cite as `DOC-SPEC 7`, `IMP-12`, `INV-5`.
In code, module doc may name spec section it implements ("spec section 1"). Other ids
(`IMP-*`, `D-*`, `L-*`) belong in design notes, decisions, conformance case names, commit
messages. Code comment states rule itself.

## When the spec is silent, ambiguous or wrong

- **Silent or ambiguous.** Pick reading that keeps every invariant. Pin with conformance case, add row to `docs/decisions.md` (`L-`, `P-`, `T-` or similar prefix per area).
- **Self-contradictory, or example doesn't parse.** Spec defect (W-2). Record in `docs/decisions.md` under relevant area, open GitHub issue labelled `ruling` (see `agl-slice` → *Tracking work in issues*), name it in report to user.
- **Breaks invariant.** Stop, ask user.
- **Never edit doc** unless user asks. Doc belongs to user; its "Open items" section (DOC-SPEC 16) theirs to rule.

Doc changes. Before relying on rule read in earlier session, re-check: read tab with `{"kind":"view","sinceRev":<rev>}`, or read in full.