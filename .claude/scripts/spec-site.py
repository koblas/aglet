#!/usr/bin/env python3
"""Write the site's copy of the language specification, docs/spec/, from an export.

usage: spec-site.py <language-specification@revN.md> [<date, e.g. "2 January 2027">]

The argument is the file `spec-export.py` wrote: the "Language specification"
tab as markdown. The Claude doc stays the place the specification is edited;
docs/spec/ is a copy for readers of the site, which links to nothing outside
itself. Never edit docs/spec/ by hand: change the doc, export it, run this.

One page per top-level section, `docs/spec/NN-<slug>.md`, and an index. The
text is the export's, with three mechanical changes and no others:

- the heading of a section becomes its page's H1;
- "this tab" reads "this specification", since a page is not a tab;
- a code fence with no language gets `text`, so the site does not guess one.

Prints the `nav` lines for mkdocs.yml.
"""

import datetime
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT = os.path.join(ROOT, "docs", "spec")

BANNER = """!!! note "Draft 0.1, revision {rev}, copied {date}"
    This page is a copy of the specification's text and is not edited here.
    The specification states the language; aglet does not build all of it
    yet. [Status](../status.md) lists what is built, and each page under
    [The language in brief](../language/index.md) has a "Not built yet"
    section where aglet is behind.
"""

INDEX = """# Language specification

The specification defines version 0.1 of AGL: its syntax, its rules, the
standard library, the diagnostics and the tools. It is normative. Where a page
of this site and the specification differ, the specification is right about
the language, and `agl` is right about what is built.

{banner}
## Sections

| Section | Covers |
| --- | --- |
{rows}

## Reading it

- It is a draft, and it changes. The revision above is the one this copy was
  made from.
- It refers to "the brief": the design brief that came before it. The brief
  is not part of this site. Where the two differ the specification wins, so
  nothing in it depends on the brief.
- "The user" in section 16 is the owner of the language, who rules on each
  open question.
- A number after `#`, such as #705, is an issue in
  [koblas/aglet](https://github.com/koblas/aglet/issues).
- For a first reading, [A tour of AGL](../tour/index.md) and
  [The language in brief](../language/index.md) cover the same ground with
  programs that run.
"""


def slug(title):
    return re.sub(r"[^a-z0-9]+", "-", title.lower()).strip("-")


def sections(text):
    """Split at `## N. Title` lines that are outside a code fence."""
    out, cur, fenced = [], None, False
    for line in text.split("\n"):
        if line.startswith("```"):
            if not fenced and line.strip() == "```":
                line = "```text"
            fenced = not fenced
        m = None if fenced else re.match(r"## (\d+)\. (.+)$", line)
        if m:
            cur = [int(m.group(1)), m.group(2).strip(), []]
            out.append(cur)
        elif cur is not None:
            cur[2].append(line)
    return out


def first_sentence(body):
    for line in body:
        line = line.strip()
        if line and not line.startswith(("|", "-", "`", "#", "!")):
            m = re.match(r"(.+?[.:])(\s|$)", line)
            s = m.group(1) if m else line
            return s.rstrip(":.").replace("|", "\\|")
    return ""


def main(argv):
    if not argv:
        sys.exit(__doc__)
    path = argv[0]
    m = re.search(r"@rev(\d+)", os.path.basename(path))
    if not m:
        sys.exit("the file name must carry the revision, as spec-export.py writes it")
    rev = m.group(1)
    date = argv[1] if len(argv) > 1 else datetime.date.today().strftime("%-d %B %Y")
    text = open(path, encoding="utf-8").read()
    text = text.replace("This tab", "This specification").replace("this tab", "this specification")
    secs = sections(text)
    if [s[0] for s in secs] != list(range(len(secs))):
        sys.exit(f"sections are not numbered 0..n in order: {[s[0] for s in secs]}")
    banner = BANNER.format(rev=rev, date=date)
    os.makedirs(OUT, exist_ok=True)
    for name in os.listdir(OUT):
        if name.endswith(".md"):
            os.remove(os.path.join(OUT, name))
    rows, nav = [], ["  - Specification:", "      - spec/index.md"]
    for n, title, body in secs:
        name = f"{n:02d}-{slug(title)}.md"
        page = f"# {n}. {title}\n\n{banner}\n" + "\n".join(body).strip("\n") + "\n"
        open(os.path.join(OUT, name), "w", encoding="utf-8").write(page)
        rows.append(f"| [{n}. {title}]({name}) | {first_sentence(body)} |")
        nav.append(f'      - "{n}. {title}": spec/{name}')
    index = INDEX.format(banner=banner, rows="\n".join(rows))
    open(os.path.join(OUT, "index.md"), "w", encoding="utf-8").write(index)
    print("\n".join(nav))


if __name__ == "__main__":
    main(sys.argv[1:])
