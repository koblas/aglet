#!/usr/bin/env python3
"""Tables and the decision rule from results.jsonl (#921). usage: report.py [results.jsonl]"""

import json
import math
import statistics as st
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
PATHS = ["interp", "aot", "aot-incr", "jit", "jit-incr"]
SHAPES = ["plain", "templated", "modules", "wide"]
GEN = ("emit", "split", "codegen")
FIRST = ("start", "check", *GEN, "link", "first")
BUDGET = {10000: 200, 100000: 1000}

rows = [json.loads(l) for l in open(sys.argv[1] if len(sys.argv) > 1 else HERE / "results.jsonl")]
by = defaultdict(list)
for r in rows:
    by[r["suite"], r["case"], r["sel"], r["path"], r["temp"]].append(r)


def total(r, ks=FIRST):
    return sum(r.get(k, 0) for k in ks)


def med(rs, ks=FIRST):
    return st.median(total(r, ks) for r in rs)


def worst(rs, ks=FIRST):
    return max(total(r, ks) for r in rs)


def geo(xs):
    return math.exp(st.mean(map(math.log, xs)))


def table(head, body):
    print("| " + " | ".join(head) + " |")
    print("| " + " | ".join("---" for _ in head) + " |")
    for b in body:
        print("| " + " | ".join(str(x) for x in b) + " |")
    print()


def packages(sel):
    print(f"### Edit to first result, `{sel}` tests: median / worst of ten, ms\n")
    body = []
    for lines in (1000, 10000, 100000):
        for s in SHAPES:
            for t in ("warm", "scratch", "cold"):
                cells = [by["packages", f"{s}-{lines}", sel, p, t] for p in PATHS]
                if not all(cells):
                    continue
                body.append([f"{lines:,}", s, t] + [f"{med(c):.0f} / {worst(c):.0f}" for c in cells])
    table(["Lines", "Shape", "", *PATHS], body)


def phases():
    print("### Phases, warm medians in ms, `affected` tests\n")
    body = []
    for lines in (1000, 10000, 100000):
        for p in PATHS:
            for s in SHAPES:
                c = by["packages", f"{s}-{lines}", "affected", p, "warm"]
                a = by["packages", f"{s}-{lines}", "all", p, "warm"]
                body.append([f"{lines:,}", p, s] + [f"{med(c, k):.1f}" for k in
                            (("start",), ("check",), GEN, ("link",), ("first",))]
                            + [f"{med(a, GEN):.0f}", f"{st.median(max(r['rss_mb'], r['child_rss_mb']) for r in a):.0f}"])
    table(["Lines", "Path", "Shape", "Start", "Check", "Codegen", "Link or JIT", "Start and run first test",
           "Codegen, `all`", "Peak MB, `all`"], body)


def line_edit():
    print("### An edit that adds a line, warm: codegen ms (functions regenerated)\n")
    body = []
    for lines in (1000, 10000, 100000):
        for s in SHAPES:
            row = [f"{lines:,}", s]
            for sel in ("affected", "all"):
                for suite in ("packages", "line-edit"):
                    c = by[suite, f"{s}-{lines}", sel, "jit-incr", "warm"]
                    row.append(f"{med(c, GEN):.1f} ({st.median(r['patched'] for r in c):.0f})")
            body.append(row)
    table(["Lines", "Shape", "affected, literal", "affected, line", "all, literal", "all, line"], body)


def tasks():
    return sorted({r["case"] for r in rows if r["suite"] == "g1"})


READINGS = {
    "edit to first result": lambda r: total(r),
    "edit to last result": lambda r: total(r, (*FIRST, "rest")),
    "test run time alone": lambda r: r["first"] + r["rest"],
    "run time alone, process start taken out": lambda r: max(
        r["first_again"] - r["spawn_alone"], 0.01) if "spawn_alone" in r else r["first"],
}


def g1(temp="warm"):
    ts = tasks()
    print(f"### G1 tasks, {temp}: edit to first result, median / worst ms\n")
    body = []
    for t in ts:
        cs = [by["g1", t, "all", p, temp] for p in PATHS]
        body.append([t, cs[0][0]["tests"]] + [f"{med(c):.0f} / {worst(c):.0f}" for c in cs])
    table(["Task", "Tests", *PATHS], body)
    ratios = {}
    for name, sel in (("01 to 24", ts[:24]), ("25 to 32", ts[24:])):
        print(f"Times the interpreter's, geometric mean over tasks {name}, {temp}:\n")
        body = []
        for reading, f in READINGS.items():
            row = [reading]
            for p in PATHS[1:]:
                g = geo([st.median(map(f, by["g1", t, "all", p, temp])) / st.median(map(f, by["g1", t, "all", "interp", temp])) for t in sel])
                ratios[name, reading, p] = g
                row.append(f"{g:.2f}")
            body.append(row)
        table(["Reading", *PATHS[1:]], body)
    print("Phases over tasks 01 to 24, warm: mean of medians, ms\n")
    ks = [("start",), ("check",), GEN, ("link",), ("first",), ("rest",)]
    table(["Path", "Start", "Check", "Codegen", "Link or JIT", "First test", "Other tests"],
          [[p] + [f"{st.mean(med(by['g1', t, 'all', p, temp], k) for t in ts[:24]):.1f}" for k in ks] for p in PATHS])
    return ratios


def long():
    print("### One long test, warm medians in ms\n")
    body = []
    for n in ("10000", "100000", "1000000", "10000000"):
        cs = [by["long", n, "all", p, "warm"] for p in PATHS]
        body.append([f"{int(n):,}"] + [f"{med(c, ('first',)):.1f} / {med(c):.0f}" for c in cs])
    table(["Steps", *(f"{p}: run / edit to result" for p in PATHS)], body)


def rule(ratios, temp="warm"):
    print(f"### The rule, {temp}\n")
    body = []
    for p in PATHS:
        ok = {}
        for lines, b in BUDGET.items():
            ms = [med(by["packages", f"{s}-{lines}", "affected", p, temp]) for s in SHAPES]
            ok[lines] = (max(ms) <= b, max(ms))
        r = 1.0 if p == "interp" else ratios["01 to 24", "edit to first result", p]
        both = all(o for o, _ in ok.values())
        out = "one is enough" if both and r <= 2 else "two are needed" if not both or r > 5 else "undecided"
        body.append([p, *(f"{m:.0f} ({'meets' if o else 'misses'} {BUDGET[l]})" for l, (o, m) in ok.items()), f"{r:.2f}",
                     "-" if p == "interp" else out])
    table(["Path", "10,000 lines, slowest shape", "100,000 lines, slowest shape", "G1 ratio", "Outcome"], body)


loads = [r["load"] for r in rows]
print(f"{len(rows)} runs; load average median {st.median(loads):.0f}, range {min(loads):.0f} to {max(loads):.0f}\n")
packages("affected")
packages("all")
phases()
line_edit()
ratios = g1()
long()
rule(ratios)
if any(r["temp"] == "scratch" for r in rows):
    rule(ratios, "scratch")
