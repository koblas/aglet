#!/usr/bin/env python3
"""Checks a GitHub issue's title and body against the shape in the agl-issue skill.

usage: .claude/scripts/issue-lint.py <kind> <title> <body-file>
  kind       defect | slice | ruling
  title      the issue title, quoted
  body-file  the markdown body, as passed to `gh issue create --body-file`

Prints one line per problem to stderr and exits 1, or prints nothing and exits 0.
Exits 2 on a usage error.

An issue has two readers. The sections above `## Pointers` are for a person who
has not seen the session: plain words, no private ids. `## Pointers` is for the
agent that picks the issue up: ids, paths and links, never copied text.
"""

import re
import sys

TITLE_MAX = 72
SUMMARY_MAX_WORDS = 60
BODY_MAX_WORDS = 300

# Sections each kind must have, in this order. Others may follow or sit between.
REQUIRED = {
    "defect": ["Summary", "Example", "Why now", "Done when", "Pointers"],
    "slice": ["Summary", "Why now", "Done when", "Pointers"],
    "ruling": ["Question", "Options", "Default", "Blocks", "Pointers"],
}

# What lets a defect past the bar for new issues, or says it came from a slice's own review.
DEFECT_REASONS = ["unsound accept", "false reject", "g1 blocker", "deferred minor"]

# A private id such as RC-8r, IV-22n, INV-8 or E0200, an issue number, or a source path.
PRIVATE = re.compile(r"\b[A-Z]{1,5}-[A-Z]?\d+[a-z]?\d*\b|\bE\d{4}\b|#\d+|\b[\w/.-]+\.(?:rs|md)\b")
ID_FIRST = re.compile(r"^\s*(?:[A-Z][A-Za-z0-9]*-[A-Za-z0-9-]*\d[a-z0-9]*|#\d+|E\d{4})\s*:")
FENCE = re.compile(r"^(```|~~~)")


def sections(body):
    """Splits a body on its `## ` headings, skipping fenced code.

    Returns (preamble, [(heading, text)]) with the headings in file order.
    """
    preamble, found, current, in_fence = [], [], None, False
    for line in body.splitlines():
        if FENCE.match(line.strip()):
            in_fence = not in_fence
        heading = None if in_fence else re.match(r"^##\s+(.+?)\s*$", line)
        if heading:
            current = (heading.group(1), [])
            found.append(current)
        elif current is None:
            preamble.append(line)
        else:
            current[1].append(line)
    return "\n".join(preamble), [(name, "\n".join(lines)) for name, lines in found]


def prose(text):
    """The text with fenced code and table rows removed, for counting words."""
    kept, in_fence = [], False
    for line in text.splitlines():
        if FENCE.match(line.strip()):
            in_fence = not in_fence
            continue
        if not in_fence and not line.lstrip().startswith("|"):
            kept.append(line)
    return "\n".join(kept)


def words(text):
    return len(re.findall(r"\S+", text))


def lint_title(title):
    problems = []
    if len(title) > TITLE_MAX:
        problems.append(f"title: {len(title)} characters, at most {TITLE_MAX}")
    if ID_FIRST.match(title):
        problems.append("title: starts with an id; say what is wrong and put the id last, in parentheses")
    if title.rstrip().endswith("."):
        problems.append("title: no trailing period")
    return problems


def lint_body(kind, body):
    problems = []
    preamble, found = sections(body)
    if preamble.strip():
        problems.append("body: text before the first `## ` heading; start with the first section")

    names = [name for name, _ in found]
    text = dict(found)
    order = [names.index(name) for name in REQUIRED[kind] if name in names]
    for name in REQUIRED[kind]:
        if name not in names:
            problems.append(f"body: no `## {name}` section")
        elif not text[name].strip():
            problems.append(f"## {name}: empty")
    if order != sorted(order):
        problems.append("body: sections out of order; expected " + ", ".join(REQUIRED[kind]))

    lead = REQUIRED[kind][0]
    if text.get(lead, "").strip():
        count = words(prose(text[lead]))
        if count > SUMMARY_MAX_WORDS:
            problems.append(f"## {lead}: {count} words, at most {SUMMARY_MAX_WORDS}")
        private = PRIVATE.search(prose(text[lead]))
        if private:
            problems.append(
                f"## {lead}: `{private.group(0)}` is an id, an issue number or a path; "
                "say it in plain words here and put the id under Pointers"
            )

    if kind == "defect" and text.get("Example", "").strip():
        example = text["Example"]
        if not re.search(r"^(```|~~~)", example, re.MULTILINE):
            problems.append("## Example: no fenced program")
        for label in ("Actual:", "Expected:"):
            if not re.search(rf"^\**{label}", example, re.MULTILINE):
                problems.append(f"## Example: no line starting `{label}`")

    if kind == "defect" and text.get("Why now", "").strip():
        if not any(reason in text["Why now"].lower() for reason in DEFECT_REASONS):
            problems.append("## Why now: name one of: " + ", ".join(DEFECT_REASONS))

    if kind in ("defect", "slice") and text.get("Done when", "").strip():
        if not re.search(r"^\s*- \[ \] \S", text["Done when"], re.MULTILINE):
            problems.append("## Done when: no `- [ ]` item; each one is something a reader can check")

    if kind == "ruling" and text.get("Options", "").strip():
        rows = [line for line in text["Options"].splitlines() if line.lstrip().startswith("|")]
        if len(rows) < 4:
            problems.append("## Options: a table with at least two options, each with what follows from it")

    upper = "\n".join(section for name, section in found if name != "Pointers")
    count = words(prose(upper))
    if count > BODY_MAX_WORDS:
        problems.append(
            f"body: {count} words above Pointers (code and tables not counted), at most {BODY_MAX_WORDS}; "
            "link the record instead of retelling it"
        )
    return problems


def lint(kind, title, body):
    return lint_title(title) + lint_body(kind, body)


def main(argv):
    if len(argv) != 4 or argv[1] not in REQUIRED:
        print("usage: issue-lint.py <defect|slice|ruling> <title> <body-file>", file=sys.stderr)
        return 2
    try:
        with open(argv[3], encoding="utf-8") as handle:
            body = handle.read()
    except OSError as error:
        print(f"issue-lint.py: {error}", file=sys.stderr)
        return 2
    problems = lint(argv[1], argv[2], body)
    for problem in problems:
        print(problem, file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
