#!/usr/bin/env python3
"""Judges benchmark results from bench/run.py: did the change regress?

    compare.py RESULTS.json                 a against b in one A/B run
    compare.py HEAD.json --base BASE.json   a of BASE against a of HEAD

Prints a markdown table, one row per benchmark and metric that moved, and
exits 1 when any regressed past its bound:

| Metric | Regressed when the change is |
| --- | --- |
| CPU seconds (cpu benchmarks) | over 15% higher |
| peak memory | over 20% and 2 MiB higher |
| requests per second (server) | over 30% lower |
| host calls per request (server) | over 10% and 0.1 higher |
| any benchmark | failing, whether or not the base passed |

A base that fails where the change passes leaves nothing to compare: the table
says so, and it is not judged.

`agl build` and `agl check` seconds never fail the comparison: each is timed
once, so one slow moment on a shared runner is enough to move it. The table
marks one `slower` when it is over 25% and 0.1 s higher. Wall time and the
server's p50 and p99 latency are shown and never judged.

The medians are judged. The `rounds` columns give the lowest and highest
round behind each: in an A/B run, ranges that do not meet are a steady
difference, and ranges that overlap may be noise. They are empty for a
metric measured once (`agl build`, `agl check`) and for results saved
without their rounds.

CPU time, not wall time, is judged: it moves less with a shared runner's
load. Two results from separate runs (--base) are judged the same way but
are noisier than an A/B run on one machine. A metric only one side has, such
as a load added since the base ran, is not judged. When one side holds plain
builds and the other release builds, a line under the table says so.
"""

import argparse
import json
import sys

# metric: (higher is worse, relative bound, absolute floor, format)
RULES = {
    "cpu_s": (True, 0.15, 0.0, "{:.3f} s"),
    "rss_mib": (True, 0.20, 2.0, "{:.1f} MiB"),
    "rps_c1": (False, 0.30, 0.0, "{:,.0f}"),
    "rps_c50": (False, 0.30, 0.0, "{:,.0f}"),
    "rps_c50p16": (False, 0.30, 0.0, "{:,.0f}"),
    "rps_c400": (False, 0.30, 0.0, "{:,.0f}"),
    "rps_c1000": (False, 0.30, 0.0, "{:,.0f}"),
    "rps_c50idle400": (False, 0.30, 0.0, "{:,.0f}"),
    "calls_c1": (True, 0.10, 0.1, "{:.2f}"),
    "calls_c50": (True, 0.10, 0.1, "{:.2f}"),
    "calls_c50p16": (True, 0.10, 0.1, "{:.2f}"),
    "calls_c400": (True, 0.10, 0.1, "{:.2f}"),
    "calls_c1000": (True, 0.10, 0.1, "{:.2f}"),
    "calls_c50idle400": (True, 0.10, 0.1, "{:.2f}"),
}
# metric: (relative bound, absolute floor, format). Marked in the table when
# higher than both, never a regression.
REPORTED = {
    "build_s": (0.25, 0.1, "{:.2f} s"),
    "check_s": (0.25, 0.1, "{:.2f} s"),
}
# Shown for context, never judged.
SHOWN = {
    "wall_s": "{:.3f} s",
    "p50_ms_c50": "{:.2f} ms",
    "p99_ms_c50": "{:.2f} ms",
    "p50_ms_c1000": "{:.2f} ms",
    "p99_ms_c1000": "{:.2f} ms",
}


def extent(r, metric, fmt):
    """The lowest and highest round of `metric`, or "" when there are none to compare."""
    vals = r.get("rounds", {}).get(metric, [])
    if len(vals) < 2:
        return ""
    return f"{fmt.format(min(vals)).split()[0]} to {fmt.format(max(vals)).split()[0]}"


def reason(r):
    """The start of `r`'s error, on one line of a table cell."""
    return " ".join(r["error"].split())[:120].replace("|", "\\|")


def judge(base, head):
    """Rows (benchmark, metric, base, head, change, base rounds, head rounds,
    verdict) and whether any regressed."""
    rows, bad = [], False
    for name in sorted(set(base) | set(head)):
        b, h = base.get(name), head.get(name)
        if h is None or "error" in h:
            if h is None and "error" in b:
                continue
            was = "new" if b is None else "error" if "error" in b else "ok"
            why = reason(h) if h else "missing"
            rows.append((name, "-", was, "error", "", "", "", f"REGRESSION: {why}"))
            bad = True
            continue
        if b is None:
            rows.append((name, "-", "new", "ok", "", "", "", "ok"))
            continue
        if "error" in b:
            rows.append((name, "-", "error", "ok", "", "", "", f"not judged, the base failed: {reason(b)}"))
            continue
        for metric in [*RULES, *REPORTED, *SHOWN]:
            if metric not in b or metric not in h:
                continue
            bv, hv = b[metric], h[metric]
            change = (hv - bv) / bv if bv else 0.0
            verdict = "ok"
            if metric in RULES:
                worse_up, rel, floor, fmt = RULES[metric]
                if worse_up and hv > bv * (1 + rel) and hv - bv > floor:
                    verdict = f"REGRESSION: over {rel:.0%} higher"
                elif not worse_up and hv < bv * (1 - rel):
                    verdict = f"REGRESSION: over {rel:.0%} lower"
                bad |= verdict != "ok"
            elif metric in REPORTED:
                rel, floor, fmt = REPORTED[metric]
                if hv > bv * (1 + rel) and hv - bv > floor:
                    verdict = f"slower: over {rel:.0%} higher, not judged"
            else:
                fmt = SHOWN[metric]
            rows.append((name, metric, fmt.format(bv), fmt.format(hv), f"{change:+.0%}",
                         extent(b, metric, fmt), extent(h, metric, fmt), verdict))
    return rows, bad


def mode(doc, label):
    """How `label`'s programs were built; results from before `--release` do not say."""
    return doc["meta"].get("build", {}).get(label, "plain")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("results")
    ap.add_argument("--base", help="results of the base, run separately")
    ap.add_argument("--all", action="store_true", help="show every metric, not only those that moved")
    args = ap.parse_args()

    head_doc = json.load(open(args.results))
    if args.base:
        base_doc = json.load(open(args.base))
        base = base_doc["results"].get("a", {})
        head = head_doc["results"].get("a", {})
        modes = mode(base_doc, "a"), mode(head_doc, "a")
    else:
        res = head_doc["results"]
        if "b" not in res:
            print(f"{args.results}: no `b` results; pass --base", file=sys.stderr)
            return 2
        base, head = res["a"], res["b"]
        modes = mode(head_doc, "a"), mode(head_doc, "b")

    rows, bad = judge(base, head)
    shown = [r for r in rows if args.all or r[-1] != "ok" or abs(float(r[4].rstrip("%") or 0)) >= 5]
    print("| benchmark | metric | base | change | diff | base rounds | change rounds | verdict |")
    print("| --- | --- | ---: | ---: | ---: | --- | --- | --- |")
    for r in shown:
        print("| " + " | ".join(r) + " |")
    if not shown:
        print("| (all) | | | | | | | nothing moved by 5% or more |")
    cpu = head_doc["meta"].get("host", {}).get("cpu")
    if cpu:
        print(f"\nMeasured on: {cpu}.")
    if modes[0] != modes[1]:
        print(f"\nThe base's programs are {modes[0]} builds and the change's are {modes[1]} builds.")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
