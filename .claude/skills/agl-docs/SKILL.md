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
| Look up a word | Keyword reference | `docs/language/keywords.md` | One H3 per word, id `kw-<word>`: what it does and where it may appear, whole-program example, the habit it is not, its diagnostics, link to feature page. `docs_keywords.rs` fails on a missing, stray or thin section |
| Use a command | Command page | `docs/toolchain/<cmd>.md` | H1 `` `agl <cmd>` ``; lead, Synopsis, example, Arguments and flags, Exit status, With `--json`, Not built yet, See also. `docs_commands.rs` fails on a missing page, flag, subcommand section or nav entry |
| Fix an error | Diagnostic page | `docs/toolchain/diagnostics/<area>.md` | Generated from code registry, one H2 per name, anchor = name. Never edit by hand: change registry text, then `UPDATE_EXPECT=1 cargo test -p agl-syntax --test docs_diagnostics`. Feature pages link `../toolchain/diagnostics/<area>.md#<name>` |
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
  fence ```` ```text title="agl check" ````.
- `crates/agl/tests/docs_output.rs` re-runs every page: fence titled `AGL` or `AGL, rejected`
  that starts with `module` = `src/main.agl` of a new package; fence titled with a path = that
  file; `text` fence titled `agl <args>` = that command run in the package, output compared
  with fence body. So output fence title is the exact command, never `Output` or `$ agl …`
  inside the body.
- What the page cannot show goes in hidden directives, HTML comments on own line
  (`<!-- agl: file src/main_test.agl -->`, `replace`, `insert`, `delete`, `save`, `restore`,
  `new`, `exit 1`, `run check`, `skip <reason>`). Full list and syntax: module doc of the
  test. A "change it" step described in prose needs `replace`/`insert`/`delete` plus `exit 1`
  before its output fence. Program shown without output needs `run check`.
- Fence title is split on spaces: write an argument without them (`Line->Int`). Command that
  prints nothing: empty `text` fence with `exit 0`.
- `skip` only for output that differs run to run; give the reason. Never to get past a failure.
- A page that compares nothing fails unless listed in the test's `PROSE_ONLY`.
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
- Every keyword, contextual word and attribute has descriptive documentation: a section in
  `keywords.md`, and a section with example on its feature page when it is a construct. A word
  met only in a table row or in pasted output is not documented. New word in lexer → both.
- New command or flag: its command page and `docs/toolchain/json.md` in the same change.
- New feature page: row in `docs/language/index.md` table, line in `docs/tour/13-next.md`, link from its tour lesson and back.
- Link text to a page = that page's H1.

## 6. Check

```bash
cargo test -p agl-syntax --test docs_examples --test docs_diagnostics --test docs_keywords
DOCS_PAGE=language/ranges.md cargo test -p agl --test docs_output   # one page while writing
cargo test -p agl --test docs_output --test docs_commands
docs
```

Second = strict site build in devenv shell; fails on broken link. Then `verify.sh` before
commit. Report: pages changed, page type of each, every snippet's `agl` command and exit
status.

## Finding out page is wrong

`docs_output` fails after compiler change → page is stale: run the program, paste new output,
fix prose that no longer holds. No blessing for pages. Page disagrees with `agl` → `agl` wins, fix page. `agl` disagrees with spec → not a docs
fix: `agl-spec`, *When the spec is silent, ambiguous or wrong*.
