#!/usr/bin/env python3
"""Check the proposed diagnostic names in docs/diagnostic-names.md.

The rule is DOC-SPEC 14, "Diagnostic names": a name is area, subject,
problem, in three or four lowercase words joined by hyphens. The area comes
from a closed list. A name has four words only when the subject has two
words or the problem is negated with `not`, never both. Foreign idioms
(old codes E0020 to E0049) are the exception: `foreign` and then two or
three words naming the construct.

Checks, on every row of the mapping table:
  - shape: words of [a-z0-9]+ joined by single hyphens
  - length: three or four words
  - area: first word in the closed list (`foreign` for an idiom)
  - four-word rule: `not` only as the third word of a four-word name
  - uniqueness: one name, one cause (two rows may share a name only when
    their cause text is the same, which marks a deliberate merge)
  - coverage: every name in the registry (crates/agl-syntax/src/codes.rs)
    has a row, and every row with an emission site names a registered name

Warns (does not fail) when the last word is outside the problem
vocabulary, and lists those words with their counts.

Usage: check-diag-names.py [docs/diagnostic-names.md]
Exit status 0 when every check passes, 1 otherwise.
"""

import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

AREAS = {
    "lex", "format", "syntax", "match", "name", "import", "type", "call",
    "closure", "capability", "resource", "task", "select", "contract",
    "test", "package", "foreign",
}
PROBLEMS = {
    "missing", "unused", "duplicate", "mismatch", "invalid", "unreachable",
    "forbidden", "stale", "ambiguous",
}
WORD = re.compile(r"^[a-z0-9]+$")
HEADER = "| Old code | Cause | Proposed name | Emitted from | In spec? |"


def is_idiom(code):
    m = re.fullmatch(r"E(\d{4})", code)
    return bool(m) and 20 <= int(m.group(1)) <= 49


def check_name(code, name):
    """The rule violations of one name, as a list of strings."""
    errs = []
    words = name.split("-")
    if not all(WORD.match(w) for w in words):
        return [f"bad shape (words must be [a-z0-9]+ joined by '-')"]
    if not 3 <= len(words) <= 4:
        errs.append(f"{len(words)} words; a name has three or four")
    if is_idiom(code):
        if words[0] != "foreign":
            errs.append("a foreign idiom's name starts with `foreign`")
        return errs
    if words[0] not in AREAS:
        errs.append(f"area `{words[0]}` is not in the closed list")
    nots = [i for i, w in enumerate(words) if w == "not"]
    if len(words) == 3 and nots:
        errs.append("`not` in a three-word name")
    if len(words) == 4 and nots and nots != [2]:
        errs.append("`not` may appear only as the third word of a four-word name")
    return errs


def read_table(path):
    rows = []
    in_table = False
    for n, line in enumerate(path.read_text().splitlines(), 1):
        if line.strip() == HEADER:
            in_table = True
            continue
        if not in_table:
            continue
        if not line.startswith("|"):
            if rows:
                break
            continue
        if set(line.replace("|", "").strip()) <= set("-: "):
            continue
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]
        if len(cells) != 5:
            rows.append((n, None, None, None, f"expected 5 cells, found {len(cells)}"))
            continue
        code, cause, name, _, _ = cells
        rows.append((n, code, cause, name.strip("`"), cells[3]))
    return rows


def registry_names(root):
    src = (root / "crates/agl-syntax/src/codes.rs").read_text()
    return set(re.findall(r'^ {4}"([a-z0-9-]+)", (?:true|false),$', src, re.M))


def main():
    root = Path(__file__).resolve().parents[2]
    doc = Path(sys.argv[1]) if len(sys.argv) > 1 else root / "docs/diagnostic-names.md"
    rows = read_table(doc)
    if not rows:
        print(f"no mapping table found in {doc} (header {HEADER!r})")
        return 1

    errors = []
    causes = defaultdict(set)
    codes = set()
    last_words = Counter()
    implemented = set()
    for n, code, cause, name, extra in rows:
        if code is None:
            errors.append(f"line {n}: {extra}")
            continue
        if extra != "(not implemented)":
            implemented.add(name)
        codes.add(code)
        for e in check_name(code, name):
            errors.append(f"line {n}: {code} `{name}`: {e}")
        causes[name].add(cause)
        if not is_idiom(code):
            w = name.split("-")
            last_words[("not " if len(w) == 4 and w[2] == "not" else "") + w[-1]] += 1

    for name, cs in sorted(causes.items()):
        if len(cs) > 1:
            errors.append(f"`{name}` names {len(cs)} different causes: one name, one cause")

    registered = registry_names(root)
    for name in sorted(registered - set(causes)):
        errors.append(f"`{name}` is in the registry but has no row")
    for name in sorted(implemented - registered):
        errors.append(f"`{name}` has an emission site but is not in the registry")

    names = len(causes)
    idioms = sum(1 for _, c, _, _, _ in rows if c and is_idiom(c))
    print(f"rows: {len(rows)}  codes: {len(codes)}  distinct names: {names}  idiom rows: {idioms}")
    negated = {w: k for w, k in last_words.items() if w.startswith("not ")}
    outside = {w: k for w, k in last_words.items() if w not in PROBLEMS and w not in negated}
    inside = sum(k for w, k in last_words.items() if w in PROBLEMS)
    print(f"problem in the vocabulary: {inside} rows; negated: {sum(negated.values())} rows; "
          f"outside the vocabulary: {sum(outside.values())} rows")
    if outside:
        print("warning: last words outside the vocabulary: " + ", ".join(
            f"{w} ({k})" for w, k in sorted(outside.items(), key=lambda x: (-x[1], x[0]))))
    for e in errors:
        print(f"error: {e}")
    print("rc=1" if errors else "ok")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
