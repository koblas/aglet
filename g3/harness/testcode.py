"""Which lines of a version of the program are test code. Gate 3 counts the other ones as "lines changed".

What counts is code that only a test build compiles, wherever the language keeps it:

- AGL: a `_test.agl` file, and every file under `spec/`.
- Go: a `_test.go` file, and a helper file that imports `testing`.
- Blood: a `_tests.blood` file, and a `test` block in another file.
- MoonBit: a `_test.mbt` or `_wbtest.mbt` file, and a `test` block in another file.
- Rust: an item under `#[cfg(test)]` or `#[test]`, the file of a module declared so, and `tests/`.
"""

import re

TEST_FILE = re.compile(r"_test\.(agl|go)$|^spec/.*\.agl$|^tests/.*\.rs$|_tests\.blood$|_(?:wb)?test\.mbt$")
# A `test` block at the start of a line, to the brace that closes it at the start of a line. Both languages lay code out so.
TEST_BLOCK = re.compile(r"^(?:async )?test\b[^\n]*\{(?:[^\n]*\}$|.*?^\}$)", re.M | re.S)
GO_TESTING = re.compile(r'^(?:import)?\s*(?:[\w.]+\s+)?"testing(?:/\w+)?"', re.M)
RUST_TEST = re.compile(r"#!?\[\s*(?:test|cfg\(\s*(?:test|all\(\s*test\b[^\]]*)\s*\))\s*\]")
RUST_MODULE = re.compile(r"\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+(\w+)\s*;")
# What may hold a brace that is not one: comments, strings, raw strings and characters.
RUST_TEXT = re.compile(
    r"""//[^\n]*|/\*.*?\*/|\bb?r(#*)".*?"\1|"(?:\\.|[^"\\])*"|'(?:\\(?:u\{\w+\}|x\w\w|.)|[^'\\\n])'""", re.S
)


def item_end(text, at):
    """Where the Rust item that starts at `at` ends: at its `;`, or at the `}` of its body."""
    depth = 0
    for i in range(at, len(text)):
        c = text[i]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth < 0:
                return i
            if depth == 0 and c == "}":
                return i + 1
        elif c == ";" and depth == 0:
            return i + 1
    return len(text)


def rust_items(text):
    """The numbers of the lines in test items, and the modules in other files that are declared as test code."""
    plain = RUST_TEXT.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), text)
    lines, modules = set(), set()
    for m in RUST_TEST.finditer(plain):
        inner = m[0].startswith("#!")  # `#![cfg(test)]` is about the whole file
        end = len(plain) if inner else item_end(plain, m.end())
        lines.update(range(1 if inner else plain.count("\n", 0, m.start()) + 1, plain.count("\n", 0, end) + 2))
        if module := RUST_MODULE.match(plain, m.end()):
            modules.add(module[1])
    return lines, modules


def test_lines(files):
    """The numbers, from 1, of the test lines of each file in `files`, which maps a path to its text."""
    out, whole = {}, []
    for path, text in files.items():
        every = set(range(1, text.count("\n") + 2))
        out[path] = set()
        if TEST_FILE.search(path) or (path.endswith(".go") and GO_TESTING.search(text)):
            out[path] = every
        elif path.endswith((".blood", ".mbt")):
            for m in TEST_BLOCK.finditer(text):
                out[path].update(range(text.count("\n", 0, m.start()) + 1, text.count("\n", 0, m.end()) + 2))
        elif path.endswith(".rs"):
            out[path], modules = rust_items(text)
            folder, _, name = path.removesuffix(".rs").rpartition("/")
            home = folder if name in ("lib", "main", "mod") else f"{folder}/{name}"  # where its modules' files are
            whole += [f"{home}/{module}" for module in modules]
    for path, text in files.items():
        if any(path == f"{top}.rs" or path.startswith(f"{top}/") for top in whole):
            out[path] = set(range(1, text.count("\n") + 2))
    return out


def count(patch, before, after):
    """Lines added and removed by a `git diff -U0 --no-prefix a b`: in all, and those that are not test code."""
    lines = {"added": 0, "removed": 0, "added_code": 0, "removed_code": 0}
    tests = {"removed": test_lines(before), "added": test_lines(after)}
    path, skip = {}, 0
    for row in patch.splitlines():
        if skip and row[:1] in "+-":
            skip -= 1  # a changed line, whatever it looks like
        elif row.startswith("--- "):
            path["removed"] = row[4:].rstrip("\t").removeprefix("a/")
        elif row.startswith("+++ "):
            path["added"] = row[4:].rstrip("\t").removeprefix("b/")
        elif m := re.match(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", row):
            for key, start, size in (("removed", m[1], m[2]), ("added", m[3], m[4])):
                size = int(size or 1)
                skip += size
                lines[key] += size
                if size:
                    test = tests[key][path[key]]
                    lines[f"{key}_code"] += sum(n not in test for n in range(int(start), int(start) + size))
    return lines
