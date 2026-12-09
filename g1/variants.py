#!/usr/bin/env python3
"""Derive the argument-label variants of the G1 tasks (#672, design note 672).

The experiment measures three call rules. Each task is written once, under
today's rule, in `g1/tasks/<task>/agl/`. This script derives the other two:

    a  today   the task's own files; only the manifest gains the key
    b  always  g1/variants/b/<task>/agl/
    c  first   g1/variants/c/<task>/agl/

A derived package is the task's package with `[bootstrap.experiment] labels`
set in `agl.toml`, then `agl fix`, then `agl fmt` (the converter pinned by
`crates/agl/tests/fix_suite.rs`). It is kept only when `agl check` is clean
and the reference passes its hidden test under its rule; a task that cannot
be expressed in a variant is listed in `g1/variants/<v>/EXCLUDED` with the
reason, and is left out of that variant's runs and counts. `g1/tasks` is
never written.

usage: g1/variants.py [--agl PATH] [--check] [task-filter ...]

`--check` writes nothing and exits 1 when the committed files differ from
what would be generated. It needs the experiment build of `agl`:

    cargo build --release -p agl --features experiment --target-dir target/experiment
"""

import argparse
import filecmp
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

G1 = Path(__file__).resolve().parent
REPO = G1.parent
TASKS = G1 / "tasks"
VARIANTS = G1 / "variants"
EXPERIMENT_AGL = REPO / "target" / "experiment" / "release" / "agl"
BUILD = ["cargo", "build", "--release", "--locked", "-p", "agl", "--features", "experiment",
         "--target-dir", "target/experiment"]

# Variant letter -> the manifest's `labels` value (decision XP-1).
RULE = {"a": "today", "b": "always", "c": "first"}
DERIVED = ("b", "c")


def manifest(text, rule):
    """`agl.toml` text with the experiment table set to `rule`."""
    base = text.split("[bootstrap.experiment]")[0].rstrip("\n")
    return f'{base}\n\n[bootstrap.experiment]\nlabels = "{rule}"\n'


def run(argv, cwd):
    p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True, stdin=subprocess.DEVNULL)
    return p.returncode, p.stdout + p.stderr


def require_experiment(agl):
    """Stop unless `agl` is a build that reads `[bootstrap.experiment]`."""
    if not Path(agl).exists():
        raise SystemExit(f"no experiment build of agl at {agl}: run `{' '.join(BUILD)}`")
    with tempfile.TemporaryDirectory() as tmp:
        pkg = Path(tmp)
        (pkg / "src").mkdir()
        (pkg / "agl.toml").write_text(manifest('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2027"\n', "today"))
        (pkg / "src" / "main.agl").write_text("module app\n")
        rc, out = run([str(agl), "check"], pkg)
    if rc != 0:
        raise SystemExit(f"{agl} does not read [bootstrap.experiment] (built without `--features experiment`?):\n{out}")


def convert(pkg, agl, rule):
    """Rewrite the package at `pkg` into `rule`'s call form, in place.

    Returns "" when the result checks clean under `rule`, else why not.
    """
    toml = pkg / "agl.toml"
    toml.write_text(manifest(toml.read_text(), rule))
    run([str(agl), "fix"], pkg)
    rc, out = run([str(agl), "fmt", "src"], pkg)
    if rc != 0:
        return "agl fmt failed\n" + out
    rc, out = run([str(agl), "check"], pkg)
    return "" if rc == 0 else "agl check is not clean after agl fix\n" + out


def derive(task, variant, agl, dst):
    """Build `task`'s package for `variant` at `dst`. Returns "" or the reason it cannot be expressed."""
    shutil.copytree(task / "agl", dst)
    why = convert(dst, agl, RULE[variant])
    if why:
        return why
    rc, out = run([str(agl), "test"], dst)
    return "" if rc == 0 else "the reference fails its hidden test under this rule\n" + out


def excluded(variant):
    """Tasks left out of `variant`: name -> first line of the reason."""
    f = VARIANTS / variant / "EXCLUDED"
    if variant == "a" or not f.exists():
        return {}
    return dict(line.split(": ", 1) for line in f.read_text().splitlines() if line)


def package_dir(task, variant):
    """Where `task`'s AGL package for `variant` lives. A's is the task's own."""
    return task / "agl" if variant == "a" else VARIANTS / variant / task.name / "agl"


def same_tree(a, b):
    if not a.is_dir() or not b.is_dir():
        return False
    c = filecmp.dircmp(a, b)
    if c.left_only or c.right_only or c.funny_files:
        return False
    _, diff, errs = filecmp.cmpfiles(a, b, c.common_files, shallow=False)
    return not diff and not errs and all(same_tree(a / d, b / d) for d in c.common_dirs)


def generate(agl, filters=(), check=False, report=print):
    """Generate (or with `check`, compare) every derived package. Returns the number of problems."""
    require_experiment(agl)
    tasks = sorted(p for p in TASKS.iterdir() if p.is_dir())
    partial = bool(filters)
    tasks = [t for t in tasks if not filters or any(f in t.name for f in filters)]
    problems = 0
    for v in DERIVED:
        out = {}
        for task in tasks:
            with tempfile.TemporaryDirectory() as tmp:
                built = Path(tmp) / "agl"
                why = derive(task, v, agl, built)
                dst = package_dir(task, v)
                if why:
                    out[task.name] = why.splitlines()[0]
                    stale = dst.exists()
                    if check and stale:
                        problems += 1
                    elif stale:
                        shutil.rmtree(dst.parent)
                    report(f"{task.name} {v} EXCLUDED: {why.strip()[:2000]}")
                    continue
                if check:
                    ok = same_tree(built, dst)
                    problems += not ok
                    report(f"{task.name} {v} {'ok' if ok else 'STALE: run g1/variants.py'}")
                else:
                    if dst.exists():
                        shutil.rmtree(dst)
                    dst.parent.mkdir(parents=True, exist_ok=True)
                    shutil.copytree(built, dst)
                    report(f"{task.name} {v} written")
        listed = excluded(v)
        if partial:
            listed_here = {k: w for k, w in listed.items() if any(t.name == k for t in tasks)}
            if check and listed_here != out:
                problems += 1
                report(f"variant {v}: EXCLUDED is stale for the tasks named")
            continue
        f = VARIANTS / v / "EXCLUDED"
        if check:
            if listed != out:
                problems += 1
                report(f"variant {v}: EXCLUDED is stale: run g1/variants.py")
            names = {t.name for t in tasks}
            for d in sorted(p for p in (VARIANTS / v).iterdir() if p.is_dir()) if (VARIANTS / v).is_dir() else []:
                if d.name not in names:
                    problems += 1
                    report(f"variant {v}: {d.name} has no task in g1/tasks")
        elif out:
            f.parent.mkdir(parents=True, exist_ok=True)
            f.write_text("".join(f"{k}: {w}\n" for k, w in sorted(out.items())))
        elif f.exists():
            f.unlink()
    return problems


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--agl", default=str(EXPERIMENT_AGL), help="an agl built with `--features experiment`")
    ap.add_argument("--check", action="store_true", help="write nothing; exit 1 if the committed files are stale")
    ap.add_argument("filters", nargs="*")
    a = ap.parse_args()
    problems = generate(Path(a.agl).resolve(), a.filters, a.check)
    print(f"{problems} problems" if a.check else "done")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
