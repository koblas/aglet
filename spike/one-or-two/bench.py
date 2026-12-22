#!/usr/bin/env python3
"""The measured run of Experiment 2 (#921); definitions in docs/design/921-*.

usage: bench.py packages|g1|long RESULTS.jsonl    (after `. ./env.sh`)

Appends one JSON object a run. A cell already in the file is skipped, so an
interrupted run resumes. Nothing runs in parallel.

Each path keeps its own check cache (#928), filled by its last run, and no two
runs see the same edit, so a warm run always has one changed file. `scratch`
is a warm tool with the check cache off; `cold` is a fresh copy of the tool
with an empty check cache.
"""

import itertools
import json
import os
import random
import shutil
import subprocess
import sys
import time
from pathlib import Path

from edit import edits

HERE = Path(__file__).resolve().parent
REPO = HERE.parent.parent
WORK = Path(os.environ["OOT_DIR"]) / "bench"
TOOL = {True: HERE / "target/interp/release/one-or-two", False: HERE / "target/release/one-or-two"}
PATHS = ["interp", "aot", "aot-incr", "jit", "jit-incr"]
RUNS = 10
random.seed(921)
EDIT = itertools.count(1)


def run(path, pkg, cache, args, temp="warm"):
    tool = TOOL[path == "interp"]
    if temp == "cold":
        fresh = WORK / f"tool-{time.time_ns()}"
        shutil.copy(tool, fresh)
        tool = fresh
    kept = {"warm": f"{cache}-check-{path}", "scratch": "", "cold": str(WORK / "check-empty")}[temp]
    if temp == "cold":
        shutil.rmtree(kept, ignore_errors=True)
    t0 = time.time_ns()
    r = subprocess.run([tool, path, "--cache", cache, *args], cwd=pkg, capture_output=True, text=True,
                       env={**os.environ, "OOT_T0": str(t0), "AGL_CACHE_DIR": kept})
    if temp == "cold":
        tool.unlink()
    if r.returncode:
        sys.exit(f"{path} {pkg} {args}: rc={r.returncode} {r.stderr[:500]}")
    lines = r.stdout.splitlines()
    return json.loads(lines[-1][1:]), [l for l in lines[:-1]]


def cells(out, done, key, pkg, cache, args, edited, paths=PATHS, temps=("warm",)):
    """Ten interleaved runs of every path at every temperature."""
    if any((*key, p, "warm", n) not in done for p in paths for n in range(RUNS)):
        for p in paths:
            edited(next(EDIT))
            run(p, pkg, cache, args)
    todo = [(p, t, n) for n in range(RUNS) for t in temps for p in paths
            if (*key, p, t, n) not in done]
    random.shuffle(todo)
    want = {}
    for path, temp, n in todo:
        edited(next(EDIT))
        ms, tests = run(path, pkg, cache, args, temp)
        if want.setdefault("tests", tests) != tests:
            sys.exit(f"{key} {path}: outcomes differ")
        rec = {"suite": key[0], "case": key[1], "sel": key[2], "path": path, "temp": temp, "n": n,
               "load": round(os.getloadavg()[0], 1), "tests": len(tests), **ms}
        out.write(json.dumps(rec) + "\n")
        out.flush()


def packages(out, done):
    for lines in (1000, 10000, 100000):
        for shape in ("plain", "templated", "modules", "wide"):
            pkg = WORK / f"{shape}-{lines}"
            subprocess.run([sys.executable, HERE / "gen.py", shape, str(lines), pkg], check=True)
            mid = len(list((pkg / "src").iterdir())) // 2
            f = pkg / "src" / f"m{mid}" / "lib.agl"
            text = f.read_text()
            for sel, only in (("affected", ["--only", f".m{mid}."]), ("all", [])):
                cache = WORK / f"cache-{shape}-{lines}-{sel}"
                for c in WORK.glob(f"{cache.name}*"):
                    shutil.rmtree(c)
                f.write_text(text)
                run("base", pkg, cache, only)
                args = [*only, "--first"]
                cells(out, done, ("packages", f"{shape}-{lines}", sel), pkg, cache, args,
                      lambda n: f.write_text(text.replace("1000001", str(1000002 + n))),
                      temps=("warm", "scratch", "cold") if sel == "affected" else ("warm",))
                cells(out, done, ("line-edit", f"{shape}-{lines}", sel), pkg, cache, args,
                      lambda n: f.write_text(text.replace(
                          "  let b = a % 1000001\n",
                          f"  let c = a % {1000002 + n}\n  let b = c % 1000001\n")),
                      paths=["aot-incr", "jit-incr"], temps=("warm",))
            f.write_text(text)


def g1(out, done):
    os.environ["OOT_SPAWN"] = "1"
    for root in sorted((REPO / "g1/tasks").glob("*/agl")):
        name = root.parent.name
        pkg, cache = WORK / name, WORK / f"cache-{name}"
        shutil.rmtree(pkg, ignore_errors=True)
        shutil.rmtree(cache, ignore_errors=True)
        shutil.copytree(root, pkg)
        run("base", pkg, cache, [])
        f, text = edits(pkg, TOOL[True])
        cells(out, done, ("g1", name, "all"), pkg, cache, [], lambda n: f.write_text(text(n)))


LONG = """module app

fn spin(steps: Int) -> Int {
  var total = 0
  for i in 0..<steps {
    total = (total + i * 3) % 1000003
  }
  return total
}
"""


def long(out, done):
    os.environ["OOT_SPAWN"] = "1"
    pkg, cache = WORK / "long", WORK / "cache-long"
    shutil.rmtree(pkg, ignore_errors=True)
    shutil.rmtree(cache, ignore_errors=True)
    (pkg / "src").mkdir(parents=True)
    (pkg / "agl.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2027"\n')
    (pkg / "src/main.agl").write_text(LONG)
    for steps in (10_000, 100_000, 1_000_000, 10_000_000):
        (pkg / "src/main_test.agl").write_text(
            f"module app\n\nfn test_spin(t: Test) {{\n  t.not_equal(spin({steps}), unwanted: -1)\n}}\n")
        run("base", pkg, cache, [])
        cells(out, done, ("long", str(steps), "all"), pkg, cache, [], lambda n: None, temps=("warm",))


def main():
    WORK.mkdir(exist_ok=True)
    os.environ["AGL_CACHE_DIR"] = ""
    results = Path(sys.argv[2]).resolve()
    done = set()
    if results.exists():
        for l in results.read_text().splitlines():
            r = json.loads(l)
            done.add((r["suite"], r["case"], r["sel"], r["path"], r["temp"], r["n"]))
    with results.open("a") as out:
        {"packages": packages, "g1": g1, "long": long}[sys.argv[1]](out, done)


main()
