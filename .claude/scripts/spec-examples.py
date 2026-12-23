#!/usr/bin/env python3
"""Extract the AGL examples from the cached spec export into conformance/spec-examples/.

usage: spec-examples.py [<spec.md>]

Without an argument, reads the newest ~/.cache/agl-spec/language-specification@rev*.md.
Writes NNN.agl for each AGL fenced block (and each `type ...` snippet in a
table cell) plus manifest.json: {"NNN": {"section", "line", "entry"}}, where
entry is the parser entry point: file, items or stmts. Prints each block it
skips, with the reason. Review the git diff after a run.
"""

import json
import re
import sys
from pathlib import Path

ITEM_START = re.compile(
    r"^(pub\b|type\b|interface\b|impl\b|fn\s+(?:[A-Z]\w*(?:<[^()]*>)?\.)?[a-z_]\w*|"
    r"let\s+(?:[A-Z]\w*\.)?[a-z_]\w*\s*:|"
    r"bench\b|foreign\b|opaque\b|resource\b)"
)
# Sections whose blocks are signature listings, not source (gap 4).
LISTING_SECTIONS = ("11.", "13.")


def newest_spec() -> Path:
    def rev(p: Path) -> int:
        m = re.search(r"@rev(\d+)", p.name)
        return int(m.group(1)) if m else -1

    found = sorted(
        (Path.home() / ".cache/agl-spec").glob("language-specification@rev*.md"), key=rev
    )
    if not found:
        sys.exit("spec-examples: no cached spec under ~/.cache/agl-spec")
    return found[-1]


def skip_reason(block: str, section: str) -> str | None:
    lines = [l for l in block.split("\n") if l.strip()]
    first = lines[0]
    if section.startswith(LISTING_SECTIONS):
        return "signature listing (gap 4)"
    if re.match(r"^error(\[(E\d+|[a-z]+(-[a-z]+)+)\])?[: ]", first):
        return "diagnostic output"
    if first.startswith("// Every ") and section.startswith("4."):
        return "signature listing (gap 4)"
    if first == "// Test":
        return "signature listing (gap 4)"
    if re.search(r"^\s+(traps|reaches)\b", block, re.M):
        return "api.agli listing (gap 4)"
    if first.startswith("{") and '"' in block:
        return "JSON"
    if re.match(r"^\S+/$", first):
        return "directory tree"
    if all(re.fullmatch(r"[A-Za-z]+(\s+[A-Za-z]+)*", l) for l in lines):
        return "reserved-word list"
    if re.match(r"^[+\-*/%=<>!&|?.,:;()\[\]{}]", first) and not first.startswith("//"):
        if first.startswith("["):
            return "TOML"
        return "operator table"
    if sum(1 for l in lines if re.match(r"^\w+\s+= .*\s\.$|^\s+\| .*\.$", l)) >= 3:
        return "EBNF"
    if re.match(r"^\[[\w.]+\]$", first):
        return "TOML"
    return None


def agl_part(block: str) -> str | None:
    """A TOML-then-AGL block: the AGL after a `// package x: file.agl` line."""
    if not block.startswith("#"):
        return None
    m = re.search(r"^// package \S+: \S+\.agl\n", block, re.M)
    return block[m.end():] if m else None


def entry_for(block: str) -> str:
    for line in block.split("\n"):
        s = line.strip()
        if not s or (s.startswith("//") and not s.startswith("///")):
            continue
        if s.startswith("module"):
            return "file"
        if s.startswith("///") or ITEM_START.match(s):
            return "items"
        return "stmts"
    return "stmts"


def placeholders(block: str, where: str) -> str:
    block = re.sub(r"\{\s*\.\.\.\s*\}", "{ todo }", block)
    block = re.sub(r"^(\s*)\.\.\.\s*$", r"\1todo", block, flags=re.M)
    if "..." in block:
        print(f"  WARNING {where}: a `...` is not a whole body; kept as written")
    return block


def main() -> None:
    spec = Path(sys.argv[1]) if len(sys.argv) > 1 else newest_spec()
    root = Path(
        __import__("subprocess")
        .check_output(["git", "rev-parse", "--show-toplevel"], text=True)
        .strip()
    )
    out = root / "conformance/spec-examples"
    out.mkdir(parents=True, exist_ok=True)
    for old in out.glob("*.agl"):
        old.unlink()

    text = spec.read_text().split("\n")
    section = ""
    blocks: list[tuple[str, int, str]] = []  # section, first content line, text
    i = 0
    while i < len(text):
        line = text[i]
        if line.startswith("```"):
            start = i + 1
            j = start
            while j < len(text) and not text[j].startswith("```"):
                j += 1
            blocks.append((section, start + 1, "\n".join(text[start:j])))
            i = j + 1
            continue
        if line.startswith("## "):
            section = line[3:].strip()
        elif line.startswith("|"):
            for m in re.finditer(r"`(type [^`]+)`", line):
                blocks.append((section, i + 1, m.group(1)))
        i += 1

    manifest: dict[str, dict] = {}
    for sec, line_no, block in blocks:
        where = f"{sec} line {line_no}"
        part = agl_part(block)
        if part is not None:
            block = part
        else:
            why = skip_reason(block, sec)
            if why:
                print(f"skip  {where}: {why}")
                continue
        block = placeholders(block, where)
        n = f"{len(manifest) + 1:03d}"
        (out / f"{n}.agl").write_text(block.rstrip("\n") + "\n")
        manifest[n] = {"section": sec, "line": line_no, "entry": entry_for(block)}
    (out / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")

    counts: dict[str, int] = {}
    for m in manifest.values():
        counts[m["entry"]] = counts.get(m["entry"], 0) + 1
    print(f"wrote {len(manifest)} examples from {spec.name}: {counts}")


if __name__ == "__main__":
    main()
