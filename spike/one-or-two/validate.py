#!/usr/bin/env python3
"""Every path must give each test the interpreter's outcome (#921).

usage: validate.py    (after `. ./env.sh`; needs a release build)

Runs all G1 tasks and every conformance/test root the backend builds
through all five paths. The incremental paths start from a base build of
the unedited package and rebuild after an edit that adds a statement to
the solution's first function, so their link mixes old and new objects.
"""

import concurrent.futures as cf
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from edit import edits

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
BIN = HERE / "target/release/one-or-two"


def edit(pkg):
    found = edits(pkg, BIN)
    if found:
        f, text = found
        f.write_text(text(0))
    return found is not None


def run(path, pkg, cache):
    r = subprocess.run([BIN, path, "--cache", cache], cwd=pkg, capture_output=True, text=True, timeout=120)
    lines = [l for l in r.stdout.splitlines() if not l.startswith("#")]
    return r.returncode, lines, r.stderr.strip()[:200]


def one(root):
    with tempfile.TemporaryDirectory() as d:
        pkg, cache = Path(d) / "p", Path(d) / "c"
        shutil.copytree(root, pkg)
        rc, _, err = run("base", pkg, cache)
        if rc:
            return root, "refused", err
        for edited in (False, True):
            edit_ok = edited and edit(pkg)
            if edited and not edit_ok:
                break
            rc, want, err = run("interp", pkg, cache)
            for path in ("aot", "aot-incr", "jit", "jit-incr"):
                rc2, got, err2 = run(path, pkg, cache)
                if rc2 != rc or got != want:
                    diff = [(a, b) for a, b in zip(want, got) if a != b][:2]
                    return root, "DIFFERS", f"{path} edited={edited} rc={rc2} {diff} {err2}"
        return root, "same" if edit_ok else "same (unedited only)", len(want)


def main():
    os.environ["AGL_CACHE_DIR"] = ""
    skip = {l.split()[0] for l in (REPO / "conformance/test/build-skip").read_text().splitlines() if l and l[0] != "#"}
    roots = sorted(REPO.glob("g1/tasks/*/agl"))
    roots += [r for r in sorted((REPO / "conformance/test").iterdir()) if (r / "agl.toml").exists() and r.name not in skip]
    bad, counts, tests = 0, {}, 0
    with cf.ThreadPoolExecutor(3) as ex:
        for root, what, detail in ex.map(one, roots):
            counts[what] = counts.get(what, 0) + 1
            if what.startswith("same"):
                tests += detail
            else:
                bad += what == "DIFFERS"
                print(what, root.relative_to(REPO), detail)
    print(counts, "tests", tests)
    return bad > 0


sys.exit(main())
