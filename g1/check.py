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

The argument-label experiment (#672) adds, with the experiment build of
`agl` (`--features experiment`):

  variants  `g1/variants/` is what `g1/variants.py` generates, and under each
            rule (a, b, c) the reference passes its hidden test and the
            prompt's signature block, as that variant's run shows it, passes
            the stub check.
  guides    `g1/guide/guide-{a,b,c}.md` are what `g1/build_guide.py` builds,
            and every `agl` fence in each holds under its rule.

usage: g1/check.py [--agl PATH] [--agl-experiment PATH | --no-variants] [--only ref|stub] [task-filter ...]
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
sys.path.insert(0, str(ROOT))
import build_guide  # noqa: E402
import variants  # noqa: E402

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


def check_agl(task: Path, agl: str, mode: str, scratch: Path, variant=None):
    """`variant`: check the task as the label experiment's run of that variant stages it."""
    work = scratch / "agl"
    src = variants.package_dir(task, variant) if variant else task / "agl"
    prompt = build_guide.render_prompt((task / "prompt.md").read_text(), variant, agl if variant else None)
    if mode == "ref":
        copy_tree(src, work, lambda r: True)
    else:
        copy_tree(src, work, lambda r: not AGL_SOLUTION.match(r))
    if variant:
        toml = work / "agl.toml"
        toml.write_text(variants.manifest(toml.read_text(), variants.RULE[variant]))
    if mode != "ref":
        sig = block(prompt, "AGL", "agl")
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
    ap.add_argument("--agl-experiment", default=str(variants.EXPERIMENT_AGL), help="an agl built with `--features experiment`")
    ap.add_argument("--no-variants", action="store_true", help="skip the label experiment's variants and guides")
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
    if not a.no_variants:
        failed += check_experiment(tasks, a.agl_experiment, modes, a.filters, a.verbose)
    print(f"{len(tasks)} tasks, {failed} failed")
    return 1 if failed else 0


def check_experiment(tasks, agl, modes, filters, verbose):
    """The label experiment's derived files and guides. Returns the number of failures."""
    agl = str(Path(agl).resolve())
    variants.require_experiment(agl)
    failed = variants.generate(agl, filters, check=True, report=lambda line: print(line) if "ok" not in line.split()[-1:] else None)
    print(f"variants {'ok' if not failed else 'FAIL: run g1/variants.py'}")
    for v in sorted(variants.RULE):
        left_out = variants.excluded(v)
        for task in tasks:
            if task.name in left_out:
                print(f"{task.name} agl:{v} left out: {left_out[task.name]}")
                continue
            for mode in modes:
                with tempfile.TemporaryDirectory() as tmp:
                    try:
                        ok, why = check_agl(task, agl, mode, Path(tmp), v)
                    except ValueError as e:
                        ok, why = False, str(e)
                print(f"{task.name} agl:{v} {mode} {'ok' if ok else 'FAIL'}")
                if not ok:
                    failed += 1
                    if verbose:
                        print("    " + why.strip().replace("\n", "\n    ")[:4000])
    try:
        built = build_guide.build_all(agl)
        problems = []
        for v, text in built.items():
            f = build_guide.GUIDE / f"guide-{v}.md"
            if not f.exists() or f.read_text() != text:
                problems.append(f"{f.name} is stale: run g1/build_guide.py")
            problems += build_guide.check(text, v, agl)
    except build_guide.GuideError as e:
        problems = [str(e)]
    for p in problems:
        print(p if verbose else p.splitlines()[0])
    print(f"guides {'ok' if not problems else 'FAIL'}")
    return failed + len(problems)


if __name__ == "__main__":
    sys.exit(main())
