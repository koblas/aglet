#!/usr/bin/env python3
"""Run a version of `tariff` against sample/ and report every difference.

usage: check.py [--jobs N] PROGRAM [ARG ...]

PROGRAM and its ARGs are the start of each command line, for example
`check.py target/tariff` or `check.py agl run --`. Each input is copied to a
scratch directory first, so nothing is written below sample/. Exits 1 when
any command differs. SPEC.md, "Checks", describes the files.
"""

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

SAMPLE = Path(__file__).resolve().parent / "sample"


def error_line(stderr: str) -> str:
    lines = [line for line in stderr.splitlines() if line.startswith("error: ")]
    return "".join(f"{line}\n" for line in lines)


def tree(root: Path) -> dict[str, str]:
    files = (p for p in sorted(root.rglob("*")) if p.is_file())
    return {str(p.relative_to(root)): p.read_text() for p in files}


def check_input(program: list[str], extra: list[str], source: Path, scratch: Path) -> tuple[int, list[str]]:
    shutil.copytree(source, scratch, ignore=shutil.ignore_patterns("expected", "commands.txt"))
    expected = source / "expected"
    wrong = []
    commands = (source / "commands.txt").read_text().splitlines()
    for command in commands:
        status, name, arguments = command.split(" ", 2)
        words = [str(scratch) if w == "{}" else w.replace("_", " ") for w in arguments.split(" ")]
        got = subprocess.run([*program, *words, *extra], capture_output=True, text=True, timeout=120)
        label = f"{source.name}/{name}"
        if got.returncode != int(status):
            wrong.append(f"{label}: exit status {got.returncode}, want {status}")
        if got.stdout != (expected / name).read_text():
            wrong.append(f"{label}: standard output differs")
        if status != "0" and error_line(got.stderr) != (expected / name).with_suffix(".err").read_text():
            wrong.append(f"{label}: error line differs: {error_line(got.stderr)!r}")
    if tree(scratch / "out") != tree(expected / "out"):
        wrong.append(f"{source.name}: files below out/ differ")
    return len(commands), wrong


def main() -> int:
    args = sys.argv[1:]
    extra: list[str] = []
    if args[:1] == ["--jobs"] and len(args) > 1:
        extra, args = args[:2], args[2:]
    if not args or args[0].startswith("--"):
        print(__doc__, file=sys.stderr)
        return 2
    count, wrong = 0, []
    with tempfile.TemporaryDirectory() as scratch:
        for source in sorted(p for p in SAMPLE.iterdir() if p.is_dir()):
            ran, found = check_input(args, extra, source, Path(scratch) / source.name)
            count += ran
            wrong += found
    for line in wrong:
        print(line)
    print(f"{count} commands, {len(wrong)} differences")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
