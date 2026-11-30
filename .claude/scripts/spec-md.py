#!/usr/bin/env python3
"""Turn Claude Docs `read` results for a tab into markdown on stdout.

usage: spec-md.py <saved read result> [<more results> ...]

Each argument is a file the harness saved from a Claude Docs `read` of a tab's
body node: a JSON object whose data.xml holds the tab. Give the pages of a
partial read (`complete='false'`) in order; a `<gap>` that a later page fills is
dropped, and any gap left unfilled is printed as a marker so the hole shows.
"""

import json
import sys
import xml.etree.ElementTree as ET


def load(path):
    raw = open(path, encoding="utf-8").read()
    data, _ = json.JSONDecoder().raw_decode(raw)
    return ET.fromstring(data["data"]["xml"])


def inline(el):
    out = []
    for c in el:
        if c.tag == "text":
            t = "".join(c.itertext())
            if c.find("code") is not None:
                t = f"`{t}`"
            if c.find("bold") is not None:
                t = f"**{t}**"
            if c.find("italic") is not None:
                t = f"_{t}_"
            out.append(t)
        elif c.tag in ("link", "a"):
            out.append(f"[{inline(c)}]({c.get('href', '')})")
        else:
            out.append(inline(c))
    return "".join(out)


def cell_text(cell):
    return " ".join(inline(p) for p in cell if p.tag == "paragraph").replace("|", "\\|")


def blocks(el, depth, out):
    for c in el:
        if c.tag == "paragraph":
            h = c.get("heading")
            out.append(("#" * int(h) + " " if h else "") + inline(c))
            out.append("")
        elif c.tag == "list":
            ordered = c.get("kind") == "ordered"
            for i, li in enumerate(c, 1):
                bullet = f"{i}." if ordered else "-"
                first = True
                for p in li:
                    if p.tag == "paragraph" and first:
                        out.append("  " * depth + f"{bullet} {inline(p)}")
                        first = False
                    elif p.tag == "paragraph":
                        out.append("  " * (depth + 1) + inline(p))
                    else:
                        blocks([p], depth + 1, out)
            out.append("")
        elif c.tag == "table":
            rows = [[cell_text(cell) for cell in r] for r in c]
            for i, r in enumerate(rows):
                out.append("| " + " | ".join(r) + " |")
                if i == 0:
                    out.append("|" + " --- |" * len(r))
            out.append("")
        elif c.tag == "codeBlock":
            out.append("```" + (c.get("language") or ""))
            out.append("".join(c.itertext()))
            out.append("```")
            out.append("")
        elif c.tag == "gap":
            out.append(f"<!-- gap: {c.get('blocks')} blocks not read, from {c.get('from')} -->")
            out.append("")
        else:
            blocks(c, depth, out)


def main(paths):
    if not paths:
        sys.exit(__doc__)
    roots = [load(p) for p in paths]
    merged = []
    for i, root in enumerate(roots):
        children = list(root)
        # Leading gap in a later page covers what earlier pages already read.
        if i > 0 and children and children[0].tag == "gap":
            children = children[1:]
        # Trailing gap that the next page starts from is filled by it.
        if i + 1 < len(roots) and children and children[-1].tag == "gap":
            children = children[:-1]
        merged.extend(children)
    out = []
    blocks(merged, 0, out)
    print("\n".join(out))


if __name__ == "__main__":
    main(sys.argv[1:])
