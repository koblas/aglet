---
name: agl-docs
description: Writing and updating the aglet documentation site (mkdocs.yml plus docs/, not docs/design or docs/decisions.md). Gives the page types and the fixed shape of each (tour lesson, feature page, reference, diagnostic page, compare page, llms.txt), the rule that every AGL snippet and every line of compiler output comes from running agl, and the checks. Invoke when a slice changes something a reader can see (syntax, a diagnostic, a command, a flag), when asked to write or fix a page, or when a page disagrees with what agl does.
---

Site = `mkdocs.yml` + `docs/`. `docs/design/`, `docs/decisions.md`, `docs/open-items.md` are
internal records, excluded from site. Lane: Direct (`agl-slice`). Voice:
`.claude/rules/docs-voice.md`. Model page: `docs/language/ranges.md`.

## 1. Find what a reader can now see

From diff or request, list: new or changed syntax, diagnostic name or message, fix, command,
flag, exit status, limit, std item. Never write from memory or from spec alone: spec says
what AGL is, `agl` says what is built. Page states both when they differ.

## 2. Pick the page type

One reader question per page. Fact in wrong page type moves, leaves link.

| Reader wants to | Type | Where | Shape |
| --- | --- | --- | --- |
| Learn by doing | Tour lesson | `docs/tour/` | One idea. ≤2 short paragraphs → one complete program, ≤30 lines → its output → one change for reader to make, and what `agl` prints then → next lesson |
| Understand one feature | Feature page | `docs/language/<feature>.md` | Shape below |
| Look up syntax | Reference | `docs/language/grammar.md` | Notation defined once at top. Lexical rules, then syntactic. Every production name links to its definition. Production → accepted and rejected examples → constraints. No motivation |
| Fix an error | Diagnostic page | `docs/toolchain/diagnostics/` | One rejected program → real output → each fix under own heading → link to feature page. Text comes from code registry (`agl explain`), never retyped |
| Port a habit | Compare page | `docs/language/compare/` | Same program per language, fixed topic order, what AGL gives up |
| Write AGL (a model) | `docs/llms.txt` | | Before-you-write checklist → minimal program → constructs that do not exist, each with replacement → numbered common mistakes → links |

## 3. Feature page shape

Headings in this order. Drop one only when it has nothing true to say.

1. **Lead.** Rule in ≤3 sentences, before any heading. Reader who stops here knows the rule.
2. **The problem.** Concrete mistake or cost the feature removes, with the other languages
   named. No history of the design.
3. **The form.** Smallest complete program using it, then its real output.
4. **Where it appears / the rules.** Table when feature has several positions or variants,
   one row each. One H2 per variant when each needs own example.
5. **What the compiler rejects.** One H3 per diagnostic the feature owns: rejected program →
   real `agl check` output → one sentence on what to do. Order: most likely mistake first.
6. **Coming from another language.** Table: AGL form beside Go, Rust and any language whose
   habit the rule answers.
7. **Not built yet.** Only when `agl` lags spec for this feature. Each gap one line.
8. **Look it up.** `agl explain` names, specification section, related pages.

## 4. Snippets and output

- Accepted AGL: fence ```` ```rust title="AGL" ````. `docs_examples.rs` parses each. Whole
  file (starts `module`) when page shows output or positions; items only otherwise.
- Rejected AGL: fence ```` ```rust title="AGL, rejected" ````, whole file, followed by output
  fence ```` ```text title="agl check" ````. Parse test skips it, so running it is on you.
- Run every snippet as package before writing prose around it: scratch dir with `agl.toml`
  and `src/main.agl`, then `agl check`, `agl run`, `agl fix`. Single-file `agl check <file>`
  skips package checks; not enough.
- Paste output whole. Positions on page match snippet on page: reader counts lines.
- Snippet fails for reason page is not about → fix snippet, not output. First draft of AGL
  written from habit is usually rejected; that is what the run is for.
- Example names say what code does (`sum_below`, `grade`). No `foo`, no `x1`.
- Other-language snippets: fence with own title (`title="Go"`). State version when form is
  recent.

## 5. Wire it in

- `nav` in `mkdocs.yml`.
- Line in `docs/llms.txt`.
- Link from parent page (`docs/language/index.md`, `docs/toolchain/index.md`) and from each
  diagnostic's row where page owns it.
- Moved page: update every link in repo.
- `docs/status.md` only when build-order row changes state.

## 6. Check

```bash
cargo test -p agl-syntax --test docs_examples
docs
```

Second = strict site build in devenv shell; fails on broken link. Then `verify.sh` before
commit. Report: pages changed, page type of each, every snippet's `agl` command and exit
status.

## Finding out page is wrong

Page disagrees with `agl` → `agl` wins, fix page. `agl` disagrees with spec → not a docs
fix: `agl-spec`, *When the spec is silent, ambiguous or wrong*.
