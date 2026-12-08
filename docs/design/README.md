# Design notes

One note per slice that adds a module, a data structure or a cross-crate API, or that settles
a choice the spec leaves open. The workflow is in `.claude/skills/agl-slice/SKILL.md`. Name
each note `NNN-<slug>.md`, where `NNN` is the number of the GitHub issue the slice starts from
(`341-<slug>.md` for #341), and keep it to about a page. Notes 001 to 069 were numbered in
sequence, before slices ran in parallel; they keep their names, and issue numbers start above
them, so the two never clash. `spec-reviewer` reviews the note
before any code is written.

Conformance cases were renumbered to four digits by decision C-4 (`034` became `0034`, `192`
became `1092`). Paths such as `check/1092` in older notes were rewritten; a bare three-digit case
number in a review record predates C-4.

## Template

```markdown
# NNN: <slice name>

**Implements:** DOC-SPEC <sections>. **Pitfalls:** IMP-<n>, … **Status:** draft | reviewed | built

## Scope
What this slice delivers, and what it leaves to later slices (name them).

## Design
The data types and their invariants, the main functions, and where each lives (crate or module).

## Errors and recovery
Each diagnostic this slice can emit, what the stage produces after it, and the cascades it must not emit.

## Spec gaps
Each question the spec leaves open, the reading chosen, and why that reading keeps the invariants.
Each one becomes a row in docs/decisions.md.

## Conformance plan
| Case | Accepts / rejects | Pins |
| --- | --- | --- |

## Seen, not filed
One line per out-of-slice finding below the issue bar (agl-slice, *Tracking work in issues*):
what it is and the smallest input that shows it. No issue is opened for these.
```
