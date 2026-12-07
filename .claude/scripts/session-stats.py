#!/usr/bin/env python3
"""Measure how this repo's Claude Code sessions, CI runs and issues spend effort.

usage: session-stats.py [sessions] [--since DATE] [--until DATE] [--project NAME] [--json]
       session-stats.py ci      [--limit N]
       session-stats.py issues

sessions  Reads the session transcripts under ~/.claude/projects for this repo
          and its worktrees: tokens, calls, context size, tool mix, gate
          failures, merge conflicts and issue commands. Only records stamped
          in [--since, --until) count (ISO dates, UTC), so a session that runs
          across a boundary is split between the two periods.
ci        Durations and results of recent GitHub Actions runs, through `gh`.
issues    Counts, labels and body sizes of the repo's issues, through `gh`.

Run it for two periods and compare; one period alone says little. The
agl-efficiency skill says how to read the numbers.
"""

import argparse
import collections
import datetime as dt
import glob
import json
import os
import re
import statistics
import subprocess
import sys

Counter = collections.Counter


def repo_name():
    """The main checkout's directory name, also from inside a worktree."""
    common = subprocess.run(
        ["git", "rev-parse", "--path-format=absolute", "--git-common-dir"],
        capture_output=True, text=True, check=True,
    ).stdout.strip()
    return os.path.basename(os.path.dirname(common))


def transcript_files(name):
    base = os.path.expanduser("~/.claude/projects")
    dirs = glob.glob(f"{base}/*-{name}") + glob.glob(f"{base}/*-{name}--claude-worktrees-*")
    main, sub = [], []
    for d in dirs:
        main += glob.glob(f"{d}/*.jsonl")
        sub += glob.glob(f"{d}/*/subagents/*.jsonl")
    return main, sub


def text_of(content):
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "\n".join(x.get("text", "") for x in content if isinstance(x, dict))
    return ""


BASH_KINDS = [
    ("verify.sh", r"verify\.sh"),
    ("cargo build", r"cargo\s+build"),
    ("cargo clippy", r"cargo\s+clippy"),
    ("cargo test/nextest", r"cargo\s+(test|nextest)"),
    ("bless (UPDATE_EXPECT)", r"UPDATE_EXPECT"),
    ("edit: python rewrite", r"python3? - ?<<"),
    ("edit: cat > file", r"cat\s*>+\s*\S+\s*<<"),
    ("edit: sed -i / perl -pi", r"sed -i|perl -pi"),
    ("read: grep/rg/sed -n/cat", r"(^|[;&|]\s*)(grep|rg|sed -n|cat|head|tail)\s"),
    ("git diff", r"git\s+diff"),
    ("git merge/rebase", r"git\s+(merge|rebase)"),
    ("gh issue view", r"gh issue view"),
    ("gh issue list", r"gh issue list"),
    ("gh issue create", r"gh issue create"),
    ("gh label list", r"gh label list"),
    ("gh pr checks", r"gh pr checks"),
    ("next-case.sh", r"next-case\.sh"),
]
BASH_KINDS = [(k, re.compile(p, re.M)) for k, p in BASH_KINDS]


def read_session(path, since=None, until=None):
    """One transcript -> the facts the report needs. Usage is counted once per message id."""
    s = dict(start=None, usage={}, first_ctx=None, tools=Counter(), bash=Counter(),
             result_chars=Counter(), skills=Counter(), agents=Counter(), compacts=0,
             verify=[], streaks=[], conflicts=[], issue_views=Counter())
    uses, streak, first_call_seen = {}, 0, False
    with open(path, errors="replace") as fh:
        for line in fh:
            try:
                d = json.loads(line)
            except ValueError:
                continue
            kind, msg = d.get("type"), d.get("message") or {}
            ts = d.get("timestamp")
            if ts and ((since and ts < since) or (until and ts >= until)):
                # Outside the period. Remember that the session's first call
                # was, so its first-call context is not taken from mid-session.
                first_call_seen = first_call_seen or (kind == "assistant" and "usage" in msg)
                continue
            if s["start"] is None and ts:
                s["start"] = ts
            if kind == "system" and "compact" in str(d.get("subtype", "")):
                s["compacts"] += 1
            elif kind == "assistant":
                u = msg.get("usage")
                if u and msg.get("id"):
                    row = (msg.get("model") or "?", u.get("input_tokens", 0),
                           u.get("cache_creation_input_tokens", 0),
                           u.get("cache_read_input_tokens", 0), u.get("output_tokens", 0))
                    if not first_call_seen:
                        s["first_ctx"] = sum(row[1:4])
                        first_call_seen = True
                    s["usage"][msg["id"]] = row
                for c in msg.get("content") or []:
                    if not (isinstance(c, dict) and c.get("type") == "tool_use"):
                        continue
                    name, inp = c["name"], c.get("input") or {}
                    s["tools"][name] += 1
                    kinds = []
                    if name == "Bash":
                        cmd = inp.get("command", "")
                        kinds = [k for k, rx in BASH_KINDS if rx.search(cmd)]
                        if any(k.startswith("edit:") for k in kinds):
                            kinds = [k for k in kinds if not k.startswith("read:")]
                        for k in kinds:
                            s["bash"][k] += 1
                        for n in re.findall(r"gh issue view\s+(\d+)", cmd):
                            s["issue_views"][n] += 1
                    elif name == "Skill":
                        s["skills"][str(inp.get("skill"))] += 1
                    elif name == "Agent":
                        s["agents"][inp.get("subagent_type") or "general"] += 1
                    uses[c["id"]] = (name, kinds)
            elif kind == "user" and isinstance(msg.get("content"), list):
                for c in msg["content"]:
                    if not (isinstance(c, dict) and c.get("type") == "tool_result"):
                        continue
                    name, kinds = uses.get(c.get("tool_use_id"), ("?", []))
                    text = text_of(c.get("content"))
                    for k in kinds or ["other Bash" if name == "Bash" else name]:
                        s["result_chars"][k] += len(text)
                    if name != "Bash":
                        continue
                    if "verify.sh" in kinds:
                        rcs = dict(re.findall(r"^(\w+) rc=(\d+)", text, re.M))
                        if rcs:
                            s["verify"].append(rcs)
                    if "cargo test/nextest" in kinds or "verify.sh" in kinds:
                        if re.search(r"FAILED|rc=[1-9]|^error", text, re.M):
                            streak += 1
                        elif streak:
                            s["streaks"].append(streak)
                            streak = 0
                    if "CONFLICT (" in text:
                        s["conflicts"].append(sorted(set(
                            re.findall(r"CONFLICT \([^)]*\): .*? in (\S+)", text))))
    return s



def median(xs):
    return int(statistics.median(xs)) if xs else 0


def summarise(main, sub):
    def tokens(group):
        t = Counter()
        for s in group:
            for model, i, cw, cr, out in s["usage"].values():
                t[model, "fresh"] += i
                t[model, "cache_write"] += cw
                t[model, "cache_read"] += cr
                t[model, "out"] += out
        models = sorted({m for m, _ in t})
        return {m: {k: t[m, k] for k in ("fresh", "cache_write", "cache_read", "out")} for m in models}

    def total(key, group):
        c = Counter()
        for s in group:
            c.update(s[key])
        return c

    everyone = main + sub
    ctx = [i + cw + cr for s in main for _, i, cw, cr, _ in s["usage"].values()]
    calls_per = [len(s["usage"]) for s in main]
    verify = [v for s in everyone for v in s["verify"]]
    failed = [v for v in verify if any(rc != "0" for rc in v.values())]
    streaks = [x for s in everyone for x in s["streaks"]]
    views = [n for s in everyone for n in s["issue_views"].values()]
    starts = sorted(s["start"] for s in everyone)
    return {
        "period": [starts[0][:10], starts[-1][:10]] if starts else [],
        "sessions": len(main),
        "subagent_runs": len(sub),
        "tokens_main": tokens(main),
        "tokens_subagents": tokens(sub),
        "main_calls": len(ctx),
        "main_context_read_total": sum(ctx),
        "main_avg_context_per_call": sum(ctx) // max(len(ctx), 1),
        "main_calls_over_200k_share": round(sum(c > 200_000 for c in ctx) / max(len(ctx), 1), 3),
        "median_calls_per_session": median(calls_per),
        "sessions_peaking_over_300k": sum(
            max((i + cw + cr for _, i, cw, cr, _ in s["usage"].values()), default=0) > 300_000
            for s in main),
        "compactions": sum(s["compacts"] for s in main),
        "first_call_context_median_main": median([s["first_ctx"] for s in main if s["first_ctx"]]),
        "first_call_context_median_subagent": median([s["first_ctx"] for s in sub if s["first_ctx"]]),
        "tools": dict(total("tools", everyone).most_common(12)),
        "bash_kinds": dict(total("bash", everyone).most_common()),
        "result_chars": dict(total("result_chars", everyone).most_common(12)),
        "skills": dict(total("skills", everyone).most_common()),
        "agents": dict(total("agents", everyone).most_common()),
        "gate_runs": len(verify),
        "gate_failed": len(failed),
        "gate_failed_by_step": dict(Counter(k for v in failed for k, rc in v.items() if rc != "0")),
        "fail_streaks": len(streaks),
        "fail_streak_mean": round(statistics.mean(streaks), 2) if streaks else 0,
        "conflict_events": sum(len(s["conflicts"]) for s in everyone),
        "conflict_files": dict(Counter(
            f for s in everyone for c in s["conflicts"] for f in c).most_common(8)),
        "issue_views": sum(views),
        "issue_repeat_views": sum(n - 1 for n in views),
    }


def millions(n):
    return f"{n / 1e6:.1f}M"


def print_sessions(r):
    if not r["sessions"] and not r["subagent_runs"]:
        print("no sessions in that period")
        return
    print(f"period {r['period'][0]} .. {r['period'][1]}: "
          f"{r['sessions']} sessions, {r['subagent_runs']} subagent runs")
    print("\nTOKENS (fresh / cache write / cache read / out)")
    for label, key in (("main", "tokens_main"), ("subagents", "tokens_subagents")):
        for model, t in r[key].items():
            if sum(t.values()) < 100_000:
                continue
            print(f"  {label:9} {model:20} {millions(t['fresh']):>8} {millions(t['cache_write']):>8} "
                  f"{millions(t['cache_read']):>9} {millions(t['out']):>7}")
    print("\nMAIN-SESSION CONTEXT")
    print(f"  calls                         {r['main_calls']}")
    print(f"  context read, all calls       {millions(r['main_context_read_total'])}")
    print(f"  average context per call      {r['main_avg_context_per_call']}")
    print(f"  calls above 200k              {r['main_calls_over_200k_share']:.0%}")
    print(f"  median calls per session      {r['median_calls_per_session']}")
    print(f"  sessions peaking over 300k    {r['sessions_peaking_over_300k']} of {r['sessions']}")
    print(f"  compactions                   {r['compactions']}")
    print(f"  first-call context (median)   main {r['first_call_context_median_main']}, "
          f"subagent {r['first_call_context_median_subagent']}")
    for title, key in (("TOOLS", "tools"), ("BASH COMMANDS BY KIND", "bash_kinds"),
                       ("TOOL RESULT SIZE (chars)", "result_chars"),
                       ("SKILLS", "skills"), ("SUBAGENTS", "agents")):
        print(f"\n{title}")
        for k, v in r[key].items():
            print(f"  {k:32} {v}")
    print("\nGATE (verify.sh)")
    print(f"  runs {r['gate_runs']}, failed {r['gate_failed']}, by step {r['gate_failed_by_step']}")
    print(f"  fail-then-fix streaks {r['fail_streaks']}, mean length {r['fail_streak_mean']}")
    print("\nMERGE CONFLICTS")
    print(f"  events {r['conflict_events']} against {r['bash_kinds'].get('git merge/rebase', 0)} "
          f"merge/rebase commands; files {r['conflict_files']}")
    print("\nISSUES")
    print(f"  views {r['issue_views']} ({r['issue_repeat_views']} repeats in one session)")


def cmd_sessions(args):
    name = args.project or repo_name()
    main_files, sub_files = transcript_files(name)
    if not main_files:
        sys.exit(f"session-stats.py: no transcripts for '{name}' under ~/.claude/projects")
    read = lambda files: [s for s in (read_session(f, args.since, args.until) for f in files) if s["usage"]]
    main, sub = read(main_files), read(sub_files)
    report = summarise(main, sub)
    if args.json:
        json.dump(report, sys.stdout, indent=1)
        print()
    else:
        print_sessions(report)


def gh_json(*argv):
    out = subprocess.run(["gh", *argv], capture_output=True, text=True)
    if out.returncode != 0:
        sys.exit(f"session-stats.py: gh {' '.join(argv[:2])} failed: {out.stderr.strip()}")
    return json.loads(out.stdout)


def cmd_ci(args):
    runs = gh_json("run", "list", "--limit", str(args.limit), "--json",
                   "workflowName,conclusion,event,createdAt,updatedAt,startedAt,headBranch")
    if not runs:
        print("no runs")
        return
    stamp = lambda s: dt.datetime.fromisoformat(s.replace("Z", "+00:00"))
    groups = collections.defaultdict(list)
    for x in runs:
        secs = (stamp(x["updatedAt"]) - stamp(x["startedAt"])).total_seconds()
        groups[x["workflowName"], x["event"]].append((secs, x["conclusion"] or "running", x["headBranch"]))
    print(f"{len(runs)} runs, {runs[-1]['createdAt'][:10]} .. {runs[0]['createdAt'][:10]}")
    print(f"{'workflow':16} {'event':13} {'n':>4} {'median':>7} {'p90':>6} {'max':>6}  results")
    for (wf, ev), rows in sorted(groups.items()):
        d = sorted(s for s, _, _ in rows)
        results = dict(Counter(c for _, c, _ in rows))
        print(f"{wf:16} {ev:13} {len(d):>4} {d[len(d) // 2]:>6.0f}s {d[int(len(d) * .9)]:>5.0f}s "
              f"{d[-1]:>5.0f}s  {results}")
    bad = [(wf, ev, b) for (wf, ev), rows in groups.items() for _, c, b in rows if c == "failure"]
    print(f"\nfailures: {len(bad)}")
    for wf, ev, branch in bad:
        print(f"  {wf} ({ev}) on {branch}")
    print("\n`action_required` runs belong to the release-please pull request and never start.")


def cmd_issues(_args):
    issues = gh_json("issue", "list", "--state", "all", "--limit", "2000",
                     "--json", "number,state,labels,body,comments")
    bodies = sorted(len(i["body"] or "") for i in issues)
    print(f"{len(issues)} issues: {dict(Counter(i['state'] for i in issues))}")
    labels = Counter((i["state"], l["name"]) for i in issues for l in i["labels"])
    for state in ("OPEN", "CLOSED"):
        row = ", ".join(f"{name} {n}" for (st, name), n in labels.most_common() if st == state)
        print(f"  {state.lower():6} by label: {row}")
    if bodies:
        print(f"  body chars: median {bodies[len(bodies) // 2]}, p90 {bodies[int(len(bodies) * .9)]}, "
              f"max {bodies[-1]}, total {sum(bodies)}")
    print(f"  comments: {sum(len(i['comments']) for i in issues)}")
    print(f"  with no label: {sum(not i['labels'] for i in issues)}")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd")
    s = sub.add_parser("sessions")
    for parser in (p, s):
        parser.add_argument("--since", help="ISO date or time, UTC, inclusive")
        parser.add_argument("--until", help="ISO date or time, UTC, exclusive")
        parser.add_argument("--project", help="repo directory name (default: this repo)")
        parser.add_argument("--json", action="store_true", help="print the report as JSON")
    c = sub.add_parser("ci")
    c.add_argument("--limit", type=int, default=400)
    sub.add_parser("issues")
    args = p.parse_args()
    {"ci": cmd_ci, "issues": cmd_issues}.get(args.cmd, cmd_sessions)(args)


if __name__ == "__main__":
    main()
