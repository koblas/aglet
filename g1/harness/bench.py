"""G1 results outside the repo: the ledger, `publish` and `compare`.

A run's raw folder (one JSON per task, language and seed) stays on disk, by
default under ~/.cache/aglet-bench/runs/. `publish` turns it into a small
ledger file and a tarball and puts both in the aglet-bench repo: the ledger
in its tree, the tarball as a Release asset. `compare` reads ledgers and prints
markdown. Layout and usage are in g1/harness/README.md.
"""

import datetime
import hashlib
import io
import json
import os
import re
import subprocess
import tarfile
import tempfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent.parent
FORMAT_CODE = "format-file-not-canonical"
RECORD = re.compile(r"^(?P<stem>.+)-run\d+\.json$")
LEDGER_SCHEMA = 1


# --- where things live ---------------------------------------------------------


def runs_dir():
    """Parent folder of raw runs: $AGL_BENCH_DIR, else ~/.cache/aglet-bench/runs."""
    d = os.environ.get("AGL_BENCH_DIR")
    return Path(d).expanduser() if d else Path.home() / ".cache" / "aglet-bench" / "runs"


def bench_repo():
    """The aglet-bench clone: $AGL_BENCH_REPO, else `aglet-bench` next to the main aglet checkout."""
    d = os.environ.get("AGL_BENCH_REPO")
    if d:
        return Path(d).expanduser()
    common = git(["rev-parse", "--path-format=absolute", "--git-common-dir"], REPO)
    main = Path(common).parent if common else REPO
    return main.parent / "aglet-bench"


def git(args, cwd):
    try:
        p = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return None
    return p.stdout.strip() if p.returncode == 0 else None


# --- the ledger ------------------------------------------------------------------


def records(run_dir):
    """(language label, record) for each run JSON. The label comes from the file name, so a
    variant run such as `agl-a` keeps its variant."""
    out = []
    for p in sorted(Path(run_dir).glob("*-run*.json")):
        m = RECORD.match(p.name)
        if not m:
            continue
        rec = json.loads(p.read_text())
        stem = m["stem"]
        lang = stem[len(rec["task"]) + 1 :] if stem.startswith(rec["task"] + "-") else rec["lang"]
        out.append((lang, rec))
    return out


def tool_calls(rec):
    if "tool_calls" in rec:
        return rec["tool_calls"]
    return sum(r.get("tool_calls") or 0 for r in rec.get("rounds", []))


def row(lang, rec):
    u = rec.get("usage") or {}
    tokens_in = sum(u.get(k) or 0 for k in ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens"))
    cost = u.get("cost_usd")
    return {
        "task": rec["task"],
        "lang": lang,
        "seed": rec["seed"],
        "run": rec["run_index"],
        "ok": bool(rec["success"]),
        "stop": rec.get("stop"),
        "rounds": rec.get("rounds_used"),
        "tools": tool_calls(rec),
        "in": tokens_in,
        "out": u.get("output_tokens") or 0,
        "cost": round(cost, 6) if cost is not None else None,
        "wall": round(rec["wall_s"], 1) if rec.get("wall_s") is not None else None,
        "diags": rec.get("diagnostics") or {},
    }


def short(h):
    return h[:16]


def task_set(recs):
    """Task ids and a hash of each task's prompts (one per language, from the records)."""
    prompts = {}
    for lang, r in recs:
        prompts.setdefault(r["task"], {})[lang] = r.get("prompt_sha256") or ""
    tasks = {t: short(hashlib.sha256(json.dumps(by, sort_keys=True).encode()).hexdigest()) for t, by in sorted(prompts.items())}
    return {"hash": short(hashlib.sha256(json.dumps(tasks, sort_keys=True).encode()).hexdigest()), "tasks": tasks}


def run_date(run_id):
    m = re.match(r"(\d{8})-(\d{6})", run_id)
    if not m:
        return None
    return datetime.datetime.strptime(m[1] + m[2], "%Y%m%d%H%M%S").isoformat()


def harness_version(commit, repo=REPO):
    """The last commit that touched g1/harness at the run's commit: old runs carry no version."""
    return git(["log", "-1", "--format=%H", commit, "--", "g1/harness"], repo) if commit else None


def build_ledger(run_dir, run_id=None, tarball=None, repo=REPO, note=None):
    """The ledger for one run folder. `tarball` is {"url", "sha256", "bytes"} once there is one.
    A `note` marks a run that is not a measurement (a stub pre-check, an aborted run): its meta
    gets `note` and `excluded`, and `compare` leaves it out by default."""
    run_dir = Path(run_dir)
    run_id = run_id or run_dir.name
    recs = records(run_dir)
    if not recs:
        raise SystemExit(f"no run records (<task>-<lang>-run<i>.json) in {run_dir}")
    h = recs[0][1].get("harness") or {}
    m = recs[0][1].get("model") or {}
    runs = {}
    for lang, r in recs:
        runs[lang] = max(runs.get(lang, 0), r["run_index"] + 1)
    commit = h.get("repo_commit")
    meta = {
        "schema": LEDGER_SCHEMA,
        "run_id": run_id,
        "date": run_date(run_id),
        "compiler_commit": commit,
        "repo_dirty": h.get("repo_dirty"),
        "commits": sorted({(r.get("harness") or {}).get("repo_commit") for _, r in recs} - {None}),
        "guide_sha256": h.get("guide_sha256"),
        "task_set": task_set(recs),
        "harness_version": harness_version(commit, repo),
        "backend": m.get("kind"),
        "model": m.get("id"),
        "effort": m.get("effort"),
        "runs_per_task": runs,
        "tarball": tarball,
    }
    if note:
        meta["note"], meta["excluded"] = note, True
    rows = sorted((row(lang, r) for lang, r in recs), key=lambda x: (x["task"], x["lang"], x["run"]))
    return {"meta": meta, "rows": rows}


# Row fields in file order. `in` counts every input token, cached ones included.
COLUMNS = ["task", "lang", "seed", "run", "ok", "stop", "rounds", "tools", "in", "out", "cost", "wall", "diags"]


def dump_ledger(ledger):
    """Indented meta, then one compact array per row under `columns`: about 100 bytes a row,
    and a diff reads row by row."""
    meta = json.dumps(ledger["meta"], indent=1, sort_keys=True)
    rows = ",\n".join(
        "  " + json.dumps([r[c] for c in COLUMNS], separators=(",", ":"), ensure_ascii=False) for r in ledger["rows"]
    )
    return (
        '{\n "meta": ' + meta.replace("\n", "\n ") + ",\n"
        f' "columns": {json.dumps(COLUMNS)},\n'
        ' "rows": [\n' + rows + "\n ]\n}\n"
    )


def parse_ledger(text):
    raw = json.loads(text)
    cols = raw["columns"]
    return {"meta": raw["meta"], "rows": [dict(zip(cols, r)) for r in raw["rows"]]}


# --- the tarball -------------------------------------------------------------------


def make_tarball(run_dir, dest):
    """<run-id>.tar.zst, built the same way every time so its sha256 is stable."""
    run_dir = Path(run_dir)
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w", format=tarfile.PAX_FORMAT) as tar:
        for p in sorted(run_dir.rglob("*")):
            if not p.is_file():
                continue
            info = tarfile.TarInfo(f"{run_dir.name}/{p.relative_to(run_dir).as_posix()}")
            data = p.read_bytes()
            info.size, info.mtime, info.mode = len(data), 0, 0o644
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            tar.addfile(info, io.BytesIO(data))
    out = Path(dest) / f"{run_dir.name}.tar.zst"
    subprocess.run(["zstd", "-q", "-19", "-T0", "-f", "-o", str(out)], input=buf.getvalue(), check=True)
    return out


def file_sha256(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


# --- publish -------------------------------------------------------------------------


def sh(argv, cwd=None, check=True):
    p = subprocess.run(argv, cwd=cwd, capture_output=True, text=True)
    if check and p.returncode != 0:
        raise SystemExit(f"{' '.join(argv[:3])} failed:\n{p.stderr.strip()}")
    return p


def publish(run_dir, triage=None, repo_dir=None, note=None, log=print):
    """Release asset, then ledger (and triage note) committed and pushed. Safe to rerun."""
    run_dir = Path(run_dir).resolve()
    run_id = run_dir.name
    repo_dir = Path(repo_dir or bench_repo())
    if not (repo_dir / ".git").exists():
        raise SystemExit(f"no aglet-bench clone at {repo_dir}: clone it there or set AGL_BENCH_REPO")
    slug = sh(["gh", "repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"], repo_dir).stdout.strip()
    tag, asset = f"g1-{run_id}", f"{run_id}.tar.zst"
    url = f"https://github.com/{slug}/releases/download/{tag}/{asset}"
    sh(["git", "pull", "-q", "--ff-only"], repo_dir)

    ledger_path = repo_dir / "ledger" / f"{run_id}.json"
    old_meta = parse_ledger(ledger_path.read_text())["meta"] if ledger_path.exists() else {}
    old = old_meta.get("tarball")
    note = note or old_meta.get("note")
    view = sh(["gh", "release", "view", tag, "-R", slug, "--json", "assets"], check=False)
    assets = {a["name"]: a for a in json.loads(view.stdout)["assets"]} if view.returncode == 0 else {}
    if asset in assets and old and old.get("url") == url:
        tarball = old
        log(f"release {tag}: {asset} already there")
    else:
        with tempfile.TemporaryDirectory() as tmp:
            tb = make_tarball(run_dir, tmp)
            tarball = {"url": url, "sha256": file_sha256(tb), "bytes": tb.stat().st_size}
            if view.returncode != 0:
                notes = f"Raw G1 run {run_id}: one JSON per task, language and seed. Ledger: ledger/{run_id}.json."
                sh(["gh", "release", "create", tag, str(tb), "-R", slug, "--title", f"G1 run {run_id}", "--notes", notes])
                log(f"release {tag}: created with {asset}")
            elif asset not in assets:
                sh(["gh", "release", "upload", tag, str(tb), "-R", slug])
                log(f"release {tag}: uploaded {asset}")
            else:
                log(f"release {tag}: {asset} already there; ledger records this build's sha256")

    ledger_path.parent.mkdir(exist_ok=True)
    ledger_path.write_text(dump_ledger(build_ledger(run_dir, run_id, tarball, note=note)))
    paths = [ledger_path.relative_to(repo_dir).as_posix()]
    if triage:
        t = repo_dir / "triage" / f"{run_id}.md"
        t.parent.mkdir(exist_ok=True)
        t.write_text(Path(triage).read_text())
        paths.append(t.relative_to(repo_dir).as_posix())
    sh(["git", "add", *paths], repo_dir)
    if sh(["git", "diff", "--cached", "--quiet"], repo_dir, check=False).returncode == 0:
        log("ledger: unchanged, nothing to commit")
    else:
        sh(["git", "commit", "-q", "-m", f"Add G1 run {run_id}"], repo_dir)
        sh(["git", "push", "-q"], repo_dir)
        log(f"ledger: committed and pushed {', '.join(paths)}")
    return ledger_path


# --- compare -------------------------------------------------------------------------


def load(spec, repo_dir=None):
    """A ledger from a run id (looked up in the bench clone), a ledger file, or a raw run folder."""
    p = Path(spec).expanduser()
    if p.is_dir():
        return build_ledger(p)
    if p.is_file():
        return parse_ledger(p.read_text())
    for cand in (Path(repo_dir or bench_repo()) / "ledger" / f"{spec}.json", runs_dir() / spec):
        if cand.is_file():
            return parse_ledger(cand.read_text())
        if cand.is_dir():
            return build_ledger(cand)
    raise SystemExit(f"no ledger or run folder for {spec}")


def median(xs):
    xs = sorted(xs)
    if not xs:
        return None
    n = len(xs)
    return xs[n // 2] if n % 2 else (xs[n // 2 - 1] + xs[n // 2]) / 2


def num(x):
    if x is None:
        return "–"
    return f"{x:g}" if isinstance(x, (int, float)) else str(x)


def money(x):
    return "–" if x is None else f"${x:.2f}"


def diag_total(row, skip_format=False):
    return sum(n for c, n in row["diags"].items() if not (skip_format and c == FORMAT_CODE))


def lang_stats(rows):
    costs = [r["cost"] for r in rows if r["cost"] is not None]
    return {
        "runs": len(rows),
        "passed": sum(r["ok"] for r in rows),
        "tools_median": median([r["tools"] for r in rows]),
        "tools_max": max((r["tools"] for r in rows), default=None),
        "out_median": median([r["out"] for r in rows]),
        "cost": sum(costs) if costs else None,
    }


def outliers(rows):
    """Rows whose tool calls or diagnostics pass 2× their language's median. The diagnostics
    median is floored at 1, so a run with one or two diagnostics among clean ones is not flagged."""
    out = []
    by = {}
    for r in rows:
        by.setdefault(r["lang"], []).append(r)
    for lang, rs in sorted(by.items()):
        mt = median([r["tools"] for r in rs])
        md = max(median([diag_total(r) for r in rs]), 1)
        for r in rs:
            why = []
            if r["tools"] > 2 * mt:
                why.append(f"{r['tools']} tool calls (median {num(mt)})")
            if diag_total(r) > 2 * md:
                why.append(f"{diag_total(r)} diagnostics (median {num(md)})")
            if why:
                out.append((r, why))
    return out


def commits_between(a, b, repo=REPO):
    if not a or not b:
        return None
    if git(["cat-file", "-e", f"{a}^{{commit}}"], repo) is None or git(["cat-file", "-e", f"{b}^{{commit}}"], repo) is None:
        return None
    log = git(["log", "--format=%h %s", f"{a}..{b}"], repo)
    return [line for line in log.splitlines() if line] if log is not None else None


def fingerprint(a, b, repo=REPO):
    ma, mb = a["meta"], b["meta"]
    lines = [f"### {ma['run_id']} → {mb['run_id']}", ""]
    ca, cb = ma.get("compiler_commit"), mb.get("compiler_commit")
    commits = commits_between(ca, cb, repo)
    if ca == cb:
        lines.append(f"- Compiler: same commit `{(ca or '?')[:8]}`.")
    elif commits is None:
        lines.append(f"- Compiler: `{(ca or '?')[:8]}` → `{(cb or '?')[:8]}`, commits between unknown (not in this clone).")
    else:
        lines.append(f"- Compiler: `{ca[:8]}` → `{cb[:8]}`, {len(commits)} commits:")
        lines += [f"  - {c}" for c in commits[:40]]
        if len(commits) > 40:
            lines.append(f"  - … and {len(commits) - 40} more")
    same = ma.get("guide_sha256") == mb.get("guide_sha256")
    lines.append(f"- Guide: {'unchanged' if same else 'changed'} (`{(mb.get('guide_sha256') or '?')[:12]}`).")
    ta, tb = ma["task_set"]["tasks"], mb["task_set"]["tasks"]
    if ta == tb:
        lines.append("- Task set: unchanged.")
    else:
        added = sorted(set(tb) - set(ta))
        removed = sorted(set(ta) - set(tb))
        changed = sorted(t for t in set(ta) & set(tb) if ta[t] != tb[t])
        parts = [f"{len(added)} added" + (f" ({', '.join(added)})" if added else ""),
                 f"{len(removed)} removed" + (f" ({', '.join(removed)})" if removed else ""),
                 f"{len(changed)} prompts changed" + (f" ({', '.join(changed)})" if changed else "")]
        lines.append("- Task set: changed: " + "; ".join(parts) + ".")
    for k, label in (("backend", "Backend"), ("model", "Model"), ("effort", "Effort"), ("harness_version", "Harness")):
        va, vb = ma.get(k), mb.get(k)
        if va != vb:
            fa, fb = (str(va)[:8], str(vb)[:8]) if k == "harness_version" else (va, vb)
            lines.append(f"- {label}: changed, `{fa}` → `{fb}`.")
        else:
            lines.append(f"- {label}: unchanged (`{str(va)[:8] if k == 'harness_version' else va}`).")
    if ma.get("runs_per_task") != mb.get("runs_per_task"):
        lines.append(f"- Runs per task: {ma.get('runs_per_task')} → {mb.get('runs_per_task')}.")
    return lines


def compare(ledgers, repo=REPO, top=15, include_excluded=False):
    skipped = [] if include_excluded else [lg["meta"] for lg in ledgers if lg["meta"].get("excluded")]
    ledgers = [lg for lg in ledgers if include_excluded or not lg["meta"].get("excluded")]
    if not ledgers:
        raise SystemExit("every run given is excluded (a stub or aborted run): pass --all to compare them")
    ids = [lg["meta"]["run_id"] for lg in ledgers]
    task_sets = [{r["task"] for r in lg["rows"]} for lg in ledgers]
    shared = set.intersection(*task_sets)
    langs = sorted({r["lang"] for lg in ledgers for r in lg["rows"]}, key=lambda x: (x == "go", x))
    out = ["# G1 compare", "", "Runs: " + ", ".join(f"`{i}`" for i in ids) + ".", ""]
    for m in skipped:
        out.append(f"Left out, excluded: `{m['run_id']}` ({m.get('note')}); `--all` keeps it.")
    out.append(f"Shared tasks: {len(shared)}.")
    for i, ts in zip(ids, task_sets):
        left = sorted(ts - shared)
        if left:
            out.append(f"Left out of `{i}`: {len(left)} ({', '.join(left)}).")
    out.append("")

    sel = [[r for r in lg["rows"] if r["task"] in shared] for lg in ledgers]

    out += ["## Per language, shared tasks", ""]
    out.append("| Run | Lang | Passed | Tool calls median / max | Output tokens median | Cost | Cost / Go |")
    out.append("| --- | --- | --- | --- | --- | --- | --- |")
    for i, rows in zip(ids, sel):
        stats = {lang: lang_stats([r for r in rows if r["lang"] == lang]) for lang in langs}
        go = stats.get("go", {}).get("cost")
        for lang in langs:
            s = stats[lang]
            if not s["runs"]:
                continue
            ratio = f"{s['cost'] / go:.2f}" if go and s["cost"] is not None and lang != "go" else "–"
            out.append(f"| `{i}` | {lang} | {s['passed']}/{s['runs']} | {num(s['tools_median'])} / {num(s['tools_max'])} "
                       f"| {num(s['out_median'])} | {money(s['cost'])} | {ratio} |")
    out.append("")

    out_of = [[r for r in lg["rows"] if r["task"] not in shared] for lg in ledgers]
    if any(out_of):
        out += ["## Tasks outside the shared set", ""]
        out.append("| Run | Lang | Tasks | Passed | Tool calls median / max | Cost | Cost / Go |")
        out.append("| --- | --- | --- | --- | --- | --- | --- |")
        for i, rows in zip(ids, out_of):
            if not rows:
                continue
            go = lang_stats([r for r in rows if r["lang"] == "go"])["cost"]
            for lang in langs:
                rs = [r for r in rows if r["lang"] == lang]
                if not rs:
                    continue
                s = lang_stats(rs)
                ratio = f"{s['cost'] / go:.2f}" if go and s["cost"] is not None and lang != "go" else "–"
                out.append(f"| `{i}` | {lang} | {len({r['task'] for r in rs})} | {s['passed']}/{s['runs']} "
                           f"| {num(s['tools_median'])} / {num(s['tools_max'])} | {money(s['cost'])} | {ratio} |")
        out.append("")

    out += ["## Diagnostics, shared tasks", ""]
    for lang in langs:
        totals = []
        for rows in sel:
            t = {}
            for r in rows:
                if r["lang"] == lang:
                    for c, n in r["diags"].items():
                        t[c] = t.get(c, 0) + n
            totals.append(t)
        codes = sorted(set().union(*totals), key=lambda c: (-totals[-1].get(c, 0), c))
        if not codes:
            continue
        out += [f"### {lang}", ""]
        out.append("| Code | " + " | ".join(f"`{i}`" for i in ids) + " | Δ last |")
        out.append("| --- |" + " --- |" * (len(ids) + 1))
        for c in codes:
            vals = [t.get(c, 0) for t in totals]
            out.append(f"| `{c}` | " + " | ".join(map(str, vals)) + f" | {delta(vals)} |")
        for label, skip in (("**Total**", False), (f"**Total without `{FORMAT_CODE}`**", True)):
            vals = [sum(n for c, n in t.items() if not (skip and c == FORMAT_CODE)) for t in totals]
            out.append(f"| {label} | " + " | ".join(map(str, vals)) + f" | {delta(vals)} |")
        out.append("")

    if len(ledgers) > 1:
        moves = []
        for lang in langs:
            per = []
            for rows in sel[-2:]:
                t = {}
                for r in rows:
                    if r["lang"] == lang:
                        for c, n in r["diags"].items():
                            t[(r["task"], c)] = t.get((r["task"], c), 0) + n
                per.append(t)
            for k in set(per[0]) | set(per[1]):
                a, b = per[0].get(k, 0), per[1].get(k, 0)
                if a != b:
                    moves.append((abs(b - a), lang, k[0], k[1], a, b))
        if moves:
            moves.sort(key=lambda m: (-m[0], m[1], m[2], m[3]))
            out += [f"## Biggest diagnostic moves by task, `{ids[-2]}` → `{ids[-1]}`", ""]
            out += ["| Lang | Task | Code | Before | After |", "| --- | --- | --- | --- | --- |"]
            out += [f"| {m[1]} | {m[2]} | `{m[3]}` | {m[4]} | {m[5]} |" for m in moves[:top]]
            out.append("")

    out += ["## Outliers (more than 2× the language median, all tasks of each run)", ""]
    for i, lg in zip(ids, ledgers):
        found = outliers(lg["rows"])
        out.append(f"- `{i}`: " + ("none" if not found else ""))
        for r, why in found:
            out.append(f"  - {r['lang']} {r['task']} seed {r['seed']}: {'; '.join(why)}")
    out.append("")

    if len(ledgers) > 1:
        out += ["## Fingerprint", ""]
        for a, b in zip(ledgers, ledgers[1:]):
            out += fingerprint(a, b, repo) + [""]
    return "\n".join(out).rstrip() + "\n"


def delta(vals):
    if len(vals) < 2:
        return "–"
    d = vals[-1] - vals[-2]
    return f"{d:+d}" if d else "0"
