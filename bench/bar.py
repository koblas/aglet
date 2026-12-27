#!/usr/bin/env python3
"""Shows how far built AGL stands from Go, against the bar of the speed gate.

    bar.py RESULTS.json

Reads a result file of bench/run.py and prints markdown: for each program the
bar counts, AGL's wall time over Go's and AGL's peak memory over Go's, then
the geometric mean of each and the worst program. The lines (BK-124, BK-125
and BK-128 in docs/decisions.md):

| Measure | At most |
| --- | --- |
| geometric mean of the time ratios | 1.25 |
| worst time ratio of one program | 2.0 |
| geometric mean of the peak memory ratios | 1.5 |

A server (net-pong) is measured by the time per request, one over requests
per second, at 50 and at 1,000 clients. It is one program of the set, so the
geometric mean of its two ratios counts once in the mean; the worst program
is judged on each of the two. Its memory is the highest over all its loads.
Its Go side is `go`, one goroutine per connection.

The programs outside the set are kernels: shown below it, counted nowhere.
In an A/B run the AGL side is `b`, the change.

It reports and does not judge: it exits 0 wherever the numbers stand, and 2
when the file has no Go results. What makes a run unfit to be the gate's is
printed as a note: a program missing or failing, a Go program under half a
second, a server load missing, fewer than five rounds or four cores.
"""

import argparse
import json
import math
import sys

# The set changes only by a ruling (BK-125).
PROGRAMS = ["word-count", "strings", "sort", "jsonl", "exprs", "inventory", "lru", "dijkstra",
            "file-io", "net-pong", "tasks", "select-fan-in", "pipeline", "par-map"]
SERVER_LOADS = [("c50", "50 clients"), ("c1000", "1,000 clients")]
MEAN, WORST, MEMORY = 1.25, 2.0, 1.5
LEAST_GO_S = 0.5
LEAST_CORES = 4
LEAST_ROUNDS = 5


def geomean(xs):
    return math.exp(sum(math.log(x) for x in xs) / len(xs))


def timings(agl, go):
    """What the time of one benchmark is judged on: (note, AGL text, Go text, ratio)."""
    if "wall_s" in agl and "wall_s" in go:
        a, g = agl["wall_s"], go["wall_s"]
        return [("", f"{a:.3f} s", f"{g:.3f} s", a / g)]
    out = []
    for load, text in SERVER_LOADS:
        a, g = agl.get(f"rps_{load}"), go.get(f"rps_{load}")
        if a and g:
            out.append((text, f"{1e6 / a:.2f} µs/request", f"{1e6 / g:.2f} µs/request", g / a))
    return out


def memory(agl, go):
    """Peak memory: (AGL text, Go text, ratio), or dashes and None."""
    a, g = agl.get("rss_mib"), go.get("rss_mib")
    if not a or not g:
        return "-", "-", None
    return f"{a:.0f} MiB", f"{g:.0f} MiB", a / g


def rows_of(names, agl, go):
    """Table rows, and per measured program its time ratios and memory ratio."""
    rows, times, mems = [], {}, {}
    for n in names:
        a, g = agl.get(n, {}), go.get(n, {})
        got = [] if "error" in a or "error" in g else timings(a, g)
        if not got:
            rows.append(f"| {n} | - | - | - | - | - | - |")
            continue
        times[n] = [r for *_, r in got]
        am, gm, mem = memory(a, g)
        if mem:
            mems[n] = mem
        for i, (note, at, gt, r) in enumerate(got):
            label = f"{n}, {note}" if note else n
            m = [am, gm, f"{mem:.2f}x" if mem else "-"] if i == 0 else ["", "", ""]
            rows.append("| " + " | ".join([label, at, gt, f"{r:.2f}x", *m]) + " |")
    return rows, times, mems


def against(value, line):
    # Three decimals, so that 1.254 does not read as 1.25 and over it.
    return f"{value:.3f}x, {'within' if value <= line else 'over'} the line of {line:g}x"


def notes_of(doc, times, mems, go):
    """Why this run could not be the gate's."""
    notes = []
    for what, have in (("time", times), ("memory", mems)):
        missing = [n for n in PROGRAMS if n not in have]
        if missing:
            notes.append(f"No {what} ratio for {', '.join(missing)}: the mean leaves them out.")
    short = [f"{n} ({go[n]['wall_s']:.2f} s)" for n in PROGRAMS
             if n in times and go[n].get("wall_s", LEAST_GO_S) < LEAST_GO_S]
    if short:
        notes.append(f"The Go program runs for less than {LEAST_GO_S} s: {', '.join(short)}.")
    for n in PROGRAMS:
        if n in times and "wall_s" not in go[n] and len(times[n]) < len(SERVER_LOADS):
            notes.append(f"{n} lacks one of its loads: its ratio is of the other alone.")
    runs = doc["meta"].get("runs") or 0
    if runs < LEAST_ROUNDS:
        notes.append(f"Each program ran {runs} times; the bar is on the median of {LEAST_ROUNDS} rounds.")
    cores = doc["meta"]["host"].get("cpus") or 0
    if cores < LEAST_CORES:
        notes.append(f"The machine has {cores} cores; the bar is measured on at least {LEAST_CORES}.")
    return notes


def report(doc):
    res = doc["results"]
    agl, go = res.get("b") or res["a"], res["go"]
    head = ["| program | AGL | Go | time, AGL / Go | AGL peak memory | Go peak memory | memory, AGL / Go |",
            "| --- | ---: | ---: | ---: | ---: | ---: | ---: |"]
    rows, times, mems = rows_of(PROGRAMS, agl, go)
    out = ["\n".join(head + rows)]
    lines = []
    if times:
        worst = max(times, key=lambda n: max(times[n]))
        lines += [f"- Time, geometric mean of {len(times)} programs: "
                  f"{against(geomean([geomean(r) for r in times.values()]), MEAN)}",
                  f"- Time, worst program: `{worst}` at {against(max(times[worst]), WORST)}"]
    if mems:
        top = max(mems, key=mems.get)
        lines += [f"- Peak memory, geometric mean of {len(mems)} programs: "
                  f"{against(geomean(list(mems.values())), MEMORY)}",
                  f"- Peak memory, worst program: `{top}` at {mems[top]:.2f}x (no line)"]
    cpu = doc["meta"]["host"].get("cpu")
    if cpu:
        lines.append(f"- Measured on: {cpu}")
    out.append("\n".join(lines))
    notes = notes_of(doc, times, mems, go)
    if notes:
        out.append("Not a gate run:\n\n" + "\n".join(f"- {n}" for n in notes))
    kernels = sorted(n for n in agl if n not in PROGRAMS)
    if kernels:
        out.append("Outside the bar:\n\n" + "\n".join(head + rows_of(kernels, agl, go)[0]))
    return "\n\n".join(p for p in out if p)


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("results")
    args = ap.parse_args()
    with open(args.results) as fh:
        doc = json.load(fh)
    if "go" not in doc["results"]:
        print(f"{args.results}: no Go results; run bench/run.py without --no-go", file=sys.stderr)
        return 2
    print(report(doc))
    return 0


if __name__ == "__main__":
    sys.exit(main())
