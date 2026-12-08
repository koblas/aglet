#!/usr/bin/env python3
"""G1 timing probe: re-check and test times on the reference solutions, no model.

For every task, in a scratch copy of its reference AGL package (solution plus
hidden tests), runs `agl check` and `agl test` --iterations times each. The
first run is reported as cold, the rest as warm (median and max). The lines
are 1 s for a re-check and 10 s for the affected tests (#585): measured and
reported, not gating. agl has no test cache yet, so the affected-test run is
the full package `agl test`.

    probe.py [--agl PATH] [--iterations 5] [--go] [--json FILE] [task-filter ...]

Use a release build (the default) for numbers worth reporting.
"""

import argparse
import json
import shutil
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402

LINES = {"check": 1.0, "test": 10.0}


def measure(env, argv_for, work, n):
    out = {}
    for kind in ("check", "test"):
        times, rcs = [], set()
        for _ in range(n):
            r = env.run(argv_for[kind], work, kind)
            times.append(r["wall_s"])
            rcs.add(r["rc"])
        warm = sorted(times[1:]) or times
        out[kind] = {
            "cold_s": times[0],
            "warm_median_s": harness.median(warm),
            "max_s": max(times),
            "over_line": max(times) > LINES[kind],
            "rc": sorted(rc for rc in rcs if rc is not None) or None,
        }
    return out


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--agl", default=str(harness.DEFAULT_AGL))
    ap.add_argument("--iterations", type=int, default=5)
    ap.add_argument("--go", action="store_true", help="also time go vet / go test, for comparison")
    ap.add_argument("--json", type=Path)
    ap.add_argument("filters", nargs="*")
    a = ap.parse_args(argv)
    if not Path(a.agl).exists():
        raise SystemExit(f"no agl binary at {a.agl}: run `cargo build --release -p agl` or pass --agl")
    root = Path(tempfile.mkdtemp(prefix="g1-probe-"))
    env = harness.Env(Path(a.agl).resolve(), root)
    langs = ["agl"] + (["go"] if a.go else [])
    rows = []
    try:
        for task in harness.task_dirs(a.filters):
            row = {"task": task.name}
            for lang in langs:
                work = root / f"{task.name}-{lang}"
                shutil.copytree(task / lang, work)
                if lang == "agl":
                    argv_for = {"check": [env.agl, "check"], "test": [env.agl, "test"]}
                else:
                    argv_for = {"check": ["go", "vet", "./..."], "test": ["go", "test", "-count=1", "./..."]}
                row[lang] = measure(env, argv_for, work, a.iterations)
            rows.append(row)
            print(f"{task.name}: check {row['agl']['check']['warm_median_s']:.3f} s, "
                  f"test {row['agl']['test']['warm_median_s']:.3f} s", file=sys.stderr, flush=True)
    finally:
        shutil.rmtree(root, ignore_errors=True)

    meta = harness.provenance(env, "")
    meta.pop("guide_sha256")
    report = {"iterations": a.iterations, "lines_s": LINES, "harness": meta, "tasks": rows}
    if a.json:
        a.json.write_text(json.dumps(report, indent=1) + "\n")

    def cell(m):
        flag = " **over**" if m["over_line"] else ""
        return f"{m['cold_s']:.3f} / {m['warm_median_s']:.3f} / {m['max_s']:.3f}{flag}"

    head = "| Task | agl check (cold / warm median / max, s) | agl test (cold / warm median / max, s) |"
    if a.go:
        head += " go vet (s) | go test (s) |"
    print(head)
    print("| --- | --- | --- |" + (" --- | --- |" if a.go else ""))
    for r in rows:
        line = f"| {r['task']} | {cell(r['agl']['check'])} | {cell(r['agl']['test'])} |"
        if a.go:
            line += f" {r['go']['check']['warm_median_s']:.3f} | {r['go']['test']['warm_median_s']:.3f} |"
        print(line)
    for kind, line in LINES.items():
        worst = max(rows, key=lambda r: r["agl"][kind]["max_s"])
        over = [r["task"] for r in rows if r["agl"][kind]["over_line"]]
        print(f"\n{kind}: worst {worst['task']} at {worst['agl'][kind]['max_s']:.3f} s; "
              f"{len(over)} of {len(rows)} over the {line:g} s line{': ' + ', '.join(over) if over else ''}")
    failed = [r["task"] for r in rows if any(r["agl"][k]["rc"] != [0] for k in LINES)]
    if failed:
        print(f"\nnot clean (a reference solution failed check or test): {', '.join(failed)}")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
