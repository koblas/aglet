#!/usr/bin/env python3
"""Judges an A/B run of bench/net-pong/run.sh: is `b` a regression on `a`?

    compare.py RESULTS.tsv [--rps-drop 0.30] [--calls-rise 0.10]

RESULTS.tsv is what `run.sh` writes with TSV=path, with servers `a` (the
base) and `b` (the change). Prints a markdown table, one row per load, and
exits 1 when any load regressed:

- host calls per request (COUNT=1) rose by more than --calls-rise, plus 0.1
  for rounding. This count barely moves with the machine's load, so it is
  the sharp test.
- requests per second fell by more than --rps-drop. Shared CI runners are
  noisy, so this bound is loose and catches only large losses.
"""

import argparse
import csv
import sys


def load(path):
    rows = {}
    with open(path, newline="") as f:
        for r in csv.DictReader(f, delimiter="\t"):
            rows[(r["server"], r["clients"], r["pipeline"])] = r
    return rows


def num(v):
    try:
        return float(v)
    except (TypeError, ValueError):
        return None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("tsv")
    ap.add_argument("--rps-drop", type=float, default=0.30)
    ap.add_argument("--calls-rise", type=float, default=0.10)
    args = ap.parse_args()

    rows = load(args.tsv)
    loads = sorted({k[1:] for k in rows if k[0] == "a"}, key=lambda k: (int(k[0]), int(k[1])))
    if not loads or not all(("b",) + k in rows for k in loads):
        print(f"{args.tsv}: needs rows for servers a and b at the same loads", file=sys.stderr)
        return 2

    out = [
        "| clients | pipeline | base rps | change rps | rps | base calls/req | change calls/req | verdict |",
        "| ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    bad = False
    for k in loads:
        a, b = rows[("a",) + k], rows[("b",) + k]
        ra, rb = num(a["rps"]), num(b["rps"])
        ca, cb = num(a["calls"]), num(b["calls"])
        why = []
        if not ra or not rb:
            why.append("no result")
        elif rb < ra * (1 - args.rps_drop):
            why.append(f"rps fell over {args.rps_drop:.0%}")
        if ca is not None and cb is not None and cb > ca * (1 + args.calls_rise) + 0.1:
            why.append(f"calls rose over {args.calls_rise:.0%}")
        bad |= bool(why)
        change = f"{(rb - ra) / ra:+.0%}" if ra and rb else "-"
        out.append(
            f"| {k[0]} | {k[1]} | {a['rps']} | {b['rps']} | {change} | {a['calls']} | {b['calls']} "
            f"| {'REGRESSION: ' + ', '.join(why) if why else 'ok'} |"
        )
    print("\n".join(out))
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
