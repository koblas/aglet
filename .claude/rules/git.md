# Commit and PR titles

release-please reads every commit that lands on `main` and turns its subject into a CHANGELOG
line and a version bump (`release-please-config.json`). A title is written for the person reading
the release notes, not for the session that made it.

## Format

`type(scope)!: subject`, a Conventional Commit. release-please drops anything it cannot parse.

| Type | Changelog | Use for |
| --- | --- | --- |
| `feat` | Features | New behaviour a user of `agl` can see: syntax, a check, a diagnostic, a CLI command or flag |
| `fix` | Bug Fixes | Wrong behaviour that was already on `main` |
| `perf` | Performance | Faster or smaller, same behaviour |
| `refactor` | Refactoring | Code change with no behaviour change |
| `docs` | Documentation | User-facing docs: the docs site (`docs/` pages under `mkdocs.yml`), README |
| `test`, `build`, `ci`, `chore` | hidden | Tests, devenv and Cargo, workflows, and internal records: design notes, `docs/decisions.md`, `docs/open-items.md`, hand-offs (`chore(design): …`) |

No other types. The visible/hidden split is in `release-please-config.json`; keep this table and
the type list in `.github/workflows/pr-title.yml` in step with it. That workflow fails a PR whose
title breaks the format, the lower-case rule or the 72-character limit, or whose single commit's
subject differs from the title.

- **Scope**: the area changed, lower case: `lexer`, `parser`, `fmt`, `check`, `cli`, `diag`,
  `conformance`, `examples`, `devenv`, `design`. It prints in bold before the line. Leave it out
  only when the change spans the whole tool.
- **Subject**: imperative, lower-case first word, no trailing period, at most 72 characters for
  the whole title. Say what changed for the user: `fix(fmt): keep parens that start a refinement
  union`, not `fix(fmt): code-review fix pass`.
- **Never in the subject**: process words (`phase A`, `round-2`, `review fix pass`, `WIP`,
  `draft`), finding or decision ids on their own (`S1–S9`, `F-22`, `P-1..P-21`), design-note
  numbers. Put those in the body, where they still trace the work.

## Version bumps (pre-1.0)

With `bump-minor-pre-major` and `bump-patch-for-minor-pre-major` set, while the version is
`0.x`: `feat` and `fix` bump the patch, and a breaking change bumps the minor.

A breaking change takes `!` after the scope **and** a `BREAKING CHANGE: <what breaks and what to
do>` footer. Breaking means a program, a CLI invocation or a diagnostic code that worked before no
longer does.

## Landing on main

- **Squash-merge PRs.** The squash commit is the one changelog entry, so the PR title follows the
  rules above. GitHub uses the commit subject instead when the PR has one commit: make the two
  match. Do not merge-commit or rebase-merge: release-please would read every branch commit,
  review fix passes included.
- A slice's review fix passes belong in the same PR as the slice. A `fix` that lands on its own
  is a bug a reader of the changelog could have hit.
- A commit pushed straight to `main` is a changelog line by itself. Title it as one.
- **A bad title already on main** (release-please skips a subject it cannot parse) is fixed
  without rewriting history: edit the merged PR's body to add the entries release-please should
  use instead, one Conventional Commit per line, before the next release PR is cut:

  ```
  BEGIN_COMMIT_OVERRIDE
  feat(lexer): …
  fix(fmt): …
  END_COMMIT_OVERRIDE
  ```
- Never edit `CHANGELOG.md`, `version.txt` or `.release-please-manifest.json` by hand, and leave
  the release PR's own title (`chore(main): release …`) alone.
