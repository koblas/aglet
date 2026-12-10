#!/usr/bin/env python3
"""Check the G1 task set (g1/tasks/README.md).

For every task, in a scratch copy:

  ref   the reference solution passes: `agl check` and `agl test` in agl/,
        `go vet` and `go test` in go/.
  stub  the prompt's signature block, with every body replaced by `todo`
        (AGL) or `panic("todo")` (Go), plus the given files and the hidden
        tests, passes `agl check` / `go vet` and fails every hidden test.
        This shows the prompt names what the tests call, and that no test
        passes without a solution.

usage: g1/check.py [--agl PATH] [--only ref|stub] [task-filter ...]
Prints one line per task and language and exits 1 if any failed.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
TASKS = ROOT / "tasks"

# The reference solution's files: everything else in agl/ and go/ is either
# given to the model or a hidden test.
AGL_SOLUTION = re.compile(r"^src/(?!.*_test\.agl$).*\.agl$")
GO_SOLUTION = re.compile(r"^(?!.*_test\.go$)(?!world\.go$).*\.go$")


def block(prompt: str, heading: str, lang: str) -> str:
    m = re.search(
        rf"^## {heading}\n.*?^```{lang}\n(.*?)^```", prompt, re.M | re.S
    )
    if not m:
        raise ValueError(f"no ```{lang} block under '## {heading}'")
    return m.group(1)


def stub_lines(src: str, starts: str, body: str) -> str:
    """Give every signature that starts with `starts` the body `body`.

    A signature may be indented: a method inside an `impl` block.
    A signature ends on the first line where its parentheses balance and the
    next line is not more indented continuation of it.
    """
    out = []
    depth = None
    lines = src.splitlines()
    for i, line in enumerate(lines):
        if depth is None and line.lstrip().startswith(starts):
            depth = 0
        if depth is not None:
            depth += line.count("(") - line.count(")")
            following = lines[i + 1] if i + 1 < len(lines) else ""
            if depth == 0 and not re.match(r"\s+->", following):
                out.append(line.rstrip() + " " + body)
                depth = None
                continue
        out.append(line)
    return "\n".join(out) + "\n"


def run(cmd, cwd):
    p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def copy_tree(src: Path, dst: Path, keep):
    for f in sorted(src.rglob("*")):
        rel = f.relative_to(src).as_posix()
        if f.is_file() and keep(rel):
            (dst / rel).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(f, dst / rel)


def check_agl(task: Path, agl: str, mode: str, scratch: Path):
    work = scratch / "agl"
    if mode == "ref":
        copy_tree(task / "agl", work, lambda r: True)
    else:
        copy_tree(task / "agl", work, lambda r: not AGL_SOLUTION.match(r))
        sig = block((task / "prompt.md").read_text(), "AGL", "agl")
        (work / "src" / "solution.agl").write_text(
            "module app\n\n" + stub_lines(sig, "fn ", "{ todo }")
        )
        rc, out = run([agl, "fmt", "src"], work)
    rc, out = run([agl, "check"], work)
    if rc != 0:
        return False, "agl check failed\n" + out
    rc, out = run([agl, "test"], work)
    if mode == "ref":
        return rc == 0, out if rc else ""
    passed = re.search(r"(\d+) passed", out)
    if rc == 0 or not passed or passed.group(1) != "0":
        return False, "a hidden test passes against the stub\n" + out
    return True, ""


def check_go(task: Path, mode: str, scratch: Path):
    work = scratch / "go"
    if mode == "ref":
        copy_tree(task / "go", work, lambda r: True)
    else:
        copy_tree(task / "go", work, lambda r: not GO_SOLUTION.match(r))
        sig = block((task / "prompt.md").read_text(), "Go", "go")
        (work / "solution.go").write_text(
            "package g1task\n\n" + stub_lines(sig, "func ", '{ panic("todo") }')
        )
    env = dict(os.environ, GOFLAGS="-mod=mod", GOTOOLCHAIN="local")
    p = subprocess.run(
        ["go", "vet", "./..."], cwd=work, capture_output=True, text=True, env=env
    )
    if p.returncode != 0:
        return False, "go vet failed\n" + p.stdout + p.stderr
    p = subprocess.run(
        ["go", "test", "-count=1", "./..."], cwd=work, capture_output=True, text=True, env=env
    )
    out = p.stdout + p.stderr
    if mode == "ref":
        return p.returncode == 0, out if p.returncode else ""
    if p.returncode == 0 or re.search(r"^--- PASS", out, re.M):
        return False, "a hidden test passes against the stub\n" + out
    return True, ""


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--agl", default=str(ROOT.parent / "target" / "debug" / "agl"))
    ap.add_argument("--only", choices=["ref", "stub"])
    ap.add_argument("-v", "--verbose", action="store_true")
    ap.add_argument("filters", nargs="*")
    a = ap.parse_args()
    if shutil.which("go") is None:
        print("go is not on PATH: run inside the devenv shell", file=sys.stderr)
        return 2
    modes = [a.only] if a.only else ["ref", "stub"]
    tasks = sorted(p for p in TASKS.iterdir() if p.is_dir())
    tasks = [t for t in tasks if not a.filters or any(f in t.name for f in a.filters)]
    failed = 0
    for task in tasks:
        for mode in modes:
            for lang in ("agl", "go"):
                with tempfile.TemporaryDirectory() as tmp:
                    try:
                        if lang == "agl":
                            ok, why = check_agl(task, a.agl, mode, Path(tmp))
                        else:
                            ok, why = check_go(task, mode, Path(tmp))
                    except ValueError as e:
                        ok, why = False, str(e)
                print(f"{task.name} {lang} {mode} {'ok' if ok else 'FAIL'}")
                if not ok:
                    failed += 1
                    if a.verbose:
                        print("    " + why.strip().replace("\n", "\n    ")[:4000])
    print(f"{len(tasks)} tasks, {failed} failed")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
