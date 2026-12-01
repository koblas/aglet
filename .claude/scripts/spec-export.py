#!/usr/bin/env python3
"""Decode a saved Claude Docs `export` result (format: markdown) into a .md file.

usage: spec-export.py <saved export result> [<out.md>]

The default output is ~/.cache/agl-spec/<tab name>@rev<rev>.md, a place the next
session can also read: the session scratchpad is per-session, and a copy in the
repo would drift from the live doc. Prints the path written and the doc revision.
"""

import base64
import json
import os
import re
import sys


def main(argv):
    if not argv:
        sys.exit(__doc__)
    raw = open(argv[0], encoding="utf-8").read()
    result, _ = json.JSONDecoder().raw_decode(raw)
    # Some harnesses save the tool result as a list of content blocks; the
    # export itself is the JSON text of the block that holds "data".
    if isinstance(result, list):
        for block in result:
            text = block.get("text", "") if isinstance(block, dict) else ""
            if '"data"' in text:
                result, _ = json.JSONDecoder().raw_decode(text[text.index("{"):])
                break
        else:
            sys.exit("no export payload found in the saved result")
    data = result["data"]
    if data.get("format") != "markdown":
        sys.exit(f"expected a markdown export, got {data.get('format')!r}")
    text = base64.b64decode(data["bytes_b64"]).decode("utf-8")
    rev = result.get("rev", "unknown")
    if len(argv) > 1:
        out = argv[1]
    else:
        stem = re.sub(r"[^A-Za-z0-9]+", "-", data["name"].removesuffix(".md")).strip("-").lower()
        out = os.path.expanduser(f"~/.cache/agl-spec/{stem}@rev{rev}.md")
    os.makedirs(os.path.dirname(out) or ".", exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        f.write(text)
    for note in data.get("notes", []):
        print(f"note: {note}", file=sys.stderr)
    print(f"{out} (rev {rev}, {len(text)} chars)")


if __name__ == "__main__":
    main(sys.argv[1:])
