#!/usr/bin/env python3
"""Plant each mistake in the AGL and Go versions of tariff, and see which tools stop it.

usage: run.py --agl AGL --nilaway NILAWAY [--only TEXT] [--out FILE]

A tool stops a mistake when it reports something that it does not report on the version without the mistake.
Whatever no tool stops is run on g3/reference/sample too, to show that it is a fault and the same one in both.
"""

import argparse
import collections
import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

from mistakes import GO_PROFILE, MISTAKES

HERE = Path(__file__).resolve().parent
G3 = HERE.parents[1] / "g3"
WITH_WORKERS = ["./internal/source", "./internal/load", "./internal/app"]
RACE_ROUNDS = 100


def apply(root: Path, edits) -> None:
    for name, old, new in edits:
        path = root / name
        text = path.read_text()
        if text.count(old) != 1:
            # An edit may meet text that an earlier edit of the mistake added, so the last one counts.
            at = text.rfind(old)
            if at < 0:
                raise SystemExit(f"{name}: {old!r} is not there")
            path.write_text(text[:at] + new + text[at + len(old):])
        else:
            path.write_text(text.replace(old, new))


def call(argv, cwd, timeout=300):
    got = subprocess.run([str(a) for a in argv], cwd=cwd, capture_output=True, text=True, timeout=timeout,
                         env={**os.environ, "GOFLAGS": "-trimpath"})
    return got.returncode, got.stdout + got.stderr


def bag(lines):
    """Findings without their place, so that a finding that only moved is not a new one."""
    return collections.Counter(re.sub(r"\S+\.(go|agl):\d+(:\d+)?:?", "", line).strip() for line in lines)


def samples(program) -> list[str]:
    """The commands of sample/ whose result is wrong."""
    _, text = call([sys.executable, G3 / "reference/check.py", program], G3)
    return sorted(set(re.findall(r"^([a-z]+/[\w-]+|[a-z]+(?=: files))", text, re.M)))


def run_agl(ws: Path, agl: Path) -> dict:
    code, text = call([agl, "--json", "check", "."], ws)
    found = {}
    if code:
        codes = re.findall(r'"code":\s*"([^"]+)"', text)
        return {"check": sorted(set(codes)) or [text[:200]]}
    code, text = call([agl, "test"], ws)
    if code:
        found["tests"] = re.findall(r"^FAIL\w*\s+(\S+)", text, re.M) or [text[-300:]]
    code, text = call([agl, "build", "--release"], ws)
    if code:
        raise SystemExit(text)
    found["samples"] = samples(ws / "target/tariff")
    return found


def run_go(ws: Path, nilaway: Path) -> dict:
    code, text = call(["go", "build", "-o", "tariff", "./cmd/tariff"], ws)
    if code:
        return {"build": [text[:300]]}
    found = {}
    code, text = call(["go", "test", "-race", "./..."], ws)
    if not code:
        # One round finds a race only by luck, so the packages with workers get more.
        code, text = call(["go", "test", "-race", f"-count={RACE_ROUNDS}", *WITH_WORKERS], ws)
    if code:
        found["race" if "DATA RACE" in text else "tests"] = (
            sorted(set(re.findall(r"^\s*--- FAIL: (\S+)", text, re.M))) or [text[-300:]])
    _, text = call(["golangci-lint", "run", "-c", HERE / "golangci.yml", "--output.json.path=stdout",
                    "--show-stats=false", "./..."], ws)
    issues = json.loads(text[text.index("{"):text.rindex("}") + 1])["Issues"] or []
    found["lint"] = [f"{i['FromLinter']}: {i['Text']}" for i in issues]
    _, text = call([nilaway, "-include-pkgs=tariff", "-pretty-print=false", "./..."], ws)
    found["nilaway"] = [" ".join(block.split()) for block in text.split("\n\n")
                        if "Potential nil panic" in block and "_test.go" not in block.strip().split(" ")[0]]
    found["samples"] = samples(ws / "tariff")
    return found


def main() -> None:
    p = argparse.ArgumentParser()
    p.add_argument("--agl", type=Path, required=True)
    p.add_argument("--nilaway", type=Path, required=True)
    p.add_argument("--only", default="")
    p.add_argument("--out", type=Path)
    a = p.parse_args()
    a.agl, a.nilaway = a.agl.resolve(), a.nilaway.resolve()

    with tempfile.TemporaryDirectory(prefix="g4-pilot-") as scratch:
        root = Path(scratch)

        def one(name, lang, edits):
            ws = root / name / lang
            shutil.copytree(G3 / lang, ws, ignore=shutil.ignore_patterns("target"))
            if lang == "agl":
                apply(ws / "src", edits)
                return run_agl(ws, a.agl)
            apply(ws / "internal", GO_PROFILE)
            apply(ws / "internal", edits)
            return run_go(ws, a.nilaway)

        picked = [m for m in MISTAKES if a.only in m[0]]
        with concurrent.futures.ThreadPoolExecutor(3) as pool:
            jobs = {("base", lang): pool.submit(one, "base", lang, []) for lang in ("agl", "go")}
            for name, _, _, agl_edits, go_edits in picked:
                jobs[name, "agl"] = pool.submit(one, name, "agl", agl_edits)
                jobs[name, "go"] = pool.submit(one, name, "go", go_edits)
            done = {key: job.result() for key, job in jobs.items()}

    base = done["base", "go"]
    noise = {tool: len(base[tool]) for tool in ("lint", "nilaway")}
    if done["base", "agl"] != {"samples": []} or base["samples"] or set(base) - {"lint", "nilaway", "samples"}:
        raise SystemExit(f"the version without a mistake is not clean: {done['base', 'agl']} {base}")
    results = []
    for name, kind, what, *_ in picked:
        go = done[name, "go"]
        for tool in ("lint", "nilaway"):
            new = sorted((bag(go.get(tool, [])) - bag(base[tool])).elements())
            go.pop(tool, None)
            if new:
                go[tool] = new
        results.append({"id": name, "kind": kind, "what": what, "agl": done[name, "agl"], "go": go})
    out = {"findings on the version without a mistake": noise, "results": results}
    if a.out:
        a.out.write_text(json.dumps(out, indent=1) + "\n")

    def by(found):
        return ", ".join(tool for tool in found if tool != "samples") or "-"

    print("| Mistake | Kind | AGL stops it with | Go stops it with | Wrong samples, AGL and Go |\n| --- | --- | --- | --- | --- |")
    for r in results:
        wrong = " and ".join(str(len(r[x]["samples"])) if "samples" in r[x] else "not run" for x in ("agl", "go"))
        print(f"| {r['id']} | {r['kind']} | {by(r['agl'])} | {by(r['go'])} | {wrong} |")
    for lang in ("agl", "go"):
        print(f"{lang}: {sum(by(r[lang]) != '-' for r in results)} of {len(results)}")
    print("Go findings without a mistake:", noise)


if __name__ == "__main__":
    main()
