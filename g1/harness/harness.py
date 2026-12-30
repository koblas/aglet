#!/usr/bin/env python3
"""G1 harness (#589): run a model on the G1 task set and score it.

    harness.py run      [--lang agl,go] [--runs 3] [--model ID|claude-code[:ID]] [--seed N] [--out DIR] [task ...]
    harness.py replay   RUN.json [--out DIR]
    harness.py summary  DIR
    harness.py publish  RUN_DIR [--triage NOTE.md] [--note TEXT]
    harness.py compare  [--all] RUN_ID_OR_DIR ...

`run` writes one JSON file per run and `summary.md` / `summary.json` to DIR,
by default $AGL_BENCH_DIR/<run-id>/ (else ~/.cache/aglet-bench/runs/<run-id>/).
`publish` puts a run in the aglet-bench repo; `compare` prints markdown over
ledgers. Both are in bench.py.
The loop, what a round is and what is recorded are in g1/harness/README.md.
"""

import argparse
import concurrent.futures
import datetime
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402
from models import (  # noqa: E402
    DEFAULT_MODEL,
    ClaudeCodeModel,
    ClaudeModel,
    ModelError,
    ReplayModel,
    turn,
    write_files,
)

G1 = Path(__file__).resolve().parent.parent
REPO = G1.parent
TASKS = G1 / "tasks"
DEFAULT_AGL = REPO / "target" / "release" / "agl"

MAX_ROUNDS = 8  # ruled on #585
TOOL_CALLS_PER_ROUND = 40  # bounds one model turn; not a ruled number
OUTPUT_LIMIT = 20_000  # characters of one tool's output shown to the model
FILE_LIMIT = 200_000  # bytes of one file the model may write
TIMEOUT = {"check": 60, "test": 120, "run": 30, "other": 60}

# Given files: copied into the workspace and restored in the scoring copy.
GIVEN = {"agl": ["agl.toml"], "go": ["go.mod", "world.go"]}
HIDDEN = {"agl": ("src/hidden_test.agl", "src/hidden_test.agl"), "go": ("hidden_test.go", "hidden_test.go")}
TEST_FILE = {"agl": re.compile(r"_test\.agl$"), "go": re.compile(r"_test\.go$")}
HEADING = {"agl": "AGL", "go": "Go"}

SYSTEM = {
    "agl": """\
You are writing a solution in AGL, a new programming language. Its reference \
is below, between <agl-guide> tags, with a list of topics that `agl_explain` \
prints. You have no other documentation, no internet, and no other AGL source.

Your workspace is an AGL package: `agl.toml` is at its root and your code goes \
in `src/`, in `module app`. You may write tests of your own in files ending in \
`_test.agl`. Use the tools to write files and to run the toolchain.

When you think the task is done, end your turn without calling a tool. The \
harness then runs `agl check --json` and `agl test` and shows you the output. \
You have up to {rounds} such rounds; the task ends early once both pass. The \
task is scored afterwards by hidden tests that call the declarations in the \
task's AGL block.

<agl-guide>
{guide}
</agl-guide>
""",
    "go": """\
You are writing a solution in Go.

Your workspace is a Go module: `go.mod` (module g1task) is at its root and your \
code goes in package g1task at the root. A given `world.go`, if there is one, \
holds the interfaces your code is handed; do not change it. You may write tests \
of your own in files ending in `_test.go`. Use the tools to write files and to \
run the toolchain.

When you think the task is done, end your turn without calling a tool. The \
harness then runs `go vet ./...` and `go test ./...` and shows you the output. \
You have up to {rounds} such rounds; the task ends early once both pass. The \
task is scored afterwards by hidden tests that call the declarations in the \
task's Go block.
""",
}


def _tool(name, description, props=None, required=()):
    return {
        "name": name,
        "description": description,
        "input_schema": {
            "type": "object",
            "properties": props or {},
            "required": list(required),
            "additionalProperties": False,
        },
    }


FILE_TOOLS = [
    _tool(
        "write_file",
        "Create or replace a file in the workspace. `path` is relative to the workspace root.",
        {"path": {"type": "string"}, "content": {"type": "string"}},
        ["path", "content"],
    ),
    _tool("read_file", "Read a file of the workspace.", {"path": {"type": "string"}}, ["path"]),
    _tool("list_files", "List the files of the workspace."),
]

TOOLS = {
    "agl": FILE_TOOLS
    + [
        _tool("agl_check", "Run `agl check --json` on the package: one JSON diagnostic per line."),
        _tool("agl_fix", "Run `agl fix`: apply the safe fixes of the package's diagnostics."),
        _tool("agl_fmt", "Run `agl fmt src`: rewrite the files under src/ into canonical form."),
        _tool(
            "agl_test",
            "Run `agl test`. `filter`, if given, runs only the tests whose qualified name contains it.",
            {"filter": {"type": "string"}},
        ),
        _tool("agl_run", "Run `agl run`: run `main` in the interpreter with the real Io."),
        _tool(
            "agl_explain",
            "Run `agl explain CODE`: the rule, an example and the fix for one diagnostic, or a topic that the guide lists.",
            {"code": {"type": "string"}},
            ["code"],
        ),
    ],
    "go": FILE_TOOLS
    + [
        _tool("go_vet", "Run `go vet ./...`."),
        _tool(
            "go_test",
            "Run `go test ./...`. `run`, if given, is passed as `-run`.",
            {"run": {"type": "string"}},
        ),
    ],
}


class ToolError(Exception):
    pass


# --- task material -----------------------------------------------------------


def task_dirs(filters):
    tasks = sorted(p for p in TASKS.iterdir() if p.is_dir())
    return [t for t in tasks if not filters or any(f in t.name for f in filters)]


def strip_prompt(prompt, lang):
    """The prompt with the other language's `## ` section removed."""
    other = HEADING["go" if lang == "agl" else "agl"]
    return re.sub(rf"^## {other}\n.*?(?=^## |\Z)", "", prompt, flags=re.M | re.S).rstrip() + "\n"


def sha256(text):
    return hashlib.sha256(text.encode()).hexdigest()


# --- processes ---------------------------------------------------------------


class Env:
    """Tool paths and the scrubbed environment every subprocess runs in.

    Model-written code runs under `agl run` and `go test`, so the environment
    holds nothing but what the toolchains need: no API key, no user HOME.
    """

    def __init__(self, agl, root):
        self.agl = str(agl)
        self.root = Path(root)
        home = self.root / "home"
        tmp = self.root / "tmp"
        for d in (home, tmp):
            d.mkdir(parents=True, exist_ok=True)
        self.vars = {
            "PATH": os.environ.get("PATH", "/usr/bin:/bin"),
            "HOME": str(home),
            "TMPDIR": str(tmp),
            "GOCACHE": str(self.root / "gocache"),
            "GOPATH": str(self.root / "gopath"),
            "GOFLAGS": "-mod=mod",
            "GOTOOLCHAIN": "local",
            "LANG": "C.UTF-8",
        }

    def run(self, argv, cwd, kind):
        start = time.monotonic()
        try:
            p = subprocess.run(
                argv,
                cwd=cwd,
                env=self.vars,
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                errors="replace",
                timeout=TIMEOUT.get(kind, TIMEOUT["other"]),
            )
            rc, out, timed_out = p.returncode, p.stdout + p.stderr, False
        except subprocess.TimeoutExpired as e:
            out = (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
            rc, timed_out = None, True
            out += f"\n[timed out after {TIMEOUT.get(kind, TIMEOUT['other'])} s]"
        return {"rc": rc, "out": out, "wall_s": round(time.monotonic() - start, 4), "timed_out": timed_out}


def commands(lang, env, seed):
    """Tool name → (kind, argv builder). Arguments are validated, never paths."""
    if lang == "agl":
        a = env.agl

        def test(inp):
            argv = [a, "test", "--seed", str(seed)]
            f = inp.get("filter")
            if f:
                if f.startswith("-"):
                    raise ToolError("a filter cannot start with `-`")
                argv.append(f)
            return argv

        def explain(inp):
            code = inp.get("code", "")
            if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,79}", code):
                raise ToolError("a diagnostic code is letters, digits and `-`, such as type-value-mismatch")
            return [a, "explain", code]

        return {
            "agl_check": ("check", lambda i: [a, "check", "--json"]),
            "agl_fix": ("other", lambda i: [a, "fix"]),
            "agl_fmt": ("other", lambda i: [a, "fmt", "src"]),
            "agl_test": ("test", test),
            "agl_run": ("run", lambda i: [a, "run"]),
            "agl_explain": ("other", explain),
        }

    def gotest(inp):
        argv = ["go", "test", "-count=1", f"-timeout={TIMEOUT['test'] - 10}s"]
        r = inp.get("run")
        if r:
            argv += ["-run", r]
        return argv + ["./..."]

    return {"go_vet": ("check", lambda i: ["go", "vet", "./..."]), "go_test": ("test", gotest)}


DIAG_JSON = re.compile(r'^\{.*"code":"([^"]+)"')
DIAG_TEXT = re.compile(r"\berror\[([a-z0-9-]+)\]")
GO_DIAG = re.compile(r"^(?:vet: )?\S+\.go:\d+:\d+: ", re.M)


def diag_codes(lang, out):
    """Diagnostic names in one tool output. Go has no names: each line is `go`."""
    if lang == "go":
        return ["go"] * len(GO_DIAG.findall(out))
    codes = []
    for line in out.splitlines():
        m = DIAG_JSON.match(line) or DIAG_TEXT.search(line)
        if m:
            codes.append(m.group(1))
    return codes


# --- workspace ---------------------------------------------------------------


def safe_path(ws, rel, write_lang=None):
    """The file `rel` names inside the workspace. `write_lang`: the path is to be written, in that language's run."""
    if not isinstance(rel, str) or not rel or rel.startswith("/") or "\\" in rel:
        raise ToolError("path must be relative to the workspace root")
    parts = Path(rel).parts
    if ".." in parts or any(p.startswith(".") and p != "." for p in parts):
        raise ToolError("path may not contain `..` or hidden names")
    p = (ws / rel).resolve()
    root = ws.resolve()
    if root not in p.parents:
        raise ToolError("path is outside the workspace")
    if write_lang is not None:
        # A given file sets what the run is judged under (INV-12, #675). Compared without
        # case: on a case-insensitive file system `AGL.toml` is the same file.
        name = p.relative_to(root).as_posix().casefold()
        for g in GIVEN[write_lang]:
            if name == g.casefold():
                raise ToolError(f"{g} is protected: it is given with the task and cannot be written")
    return p


def list_files(ws):
    return sorted(p.relative_to(ws).as_posix() for p in ws.rglob("*") if p.is_file() and not p.is_symlink())


def prepare_workspace(task, lang, root):
    ws = Path(tempfile.mkdtemp(prefix=f"ws-{task.name}-{lang}-", dir=root))
    if REPO.resolve() in ws.resolve().parents:
        raise SystemExit(f"workspace {ws} is inside the repository; set --scratch outside it")
    src = task / lang
    for g in GIVEN[lang]:
        if (src / g).exists():
            shutil.copy2(src / g, ws / g)
    if lang == "agl":
        (ws / "src").mkdir()
    (ws / "prompt.md").write_text(strip_prompt((task / "prompt.md").read_text(), lang))
    return ws


def score(task, lang, ws, env, seed, root):
    """Run the hidden tests on a copy of the workspace. The model never sees this."""
    sc = Path(tempfile.mkdtemp(prefix=f"score-{task.name}-{lang}-", dir=root))
    try:
        for rel in list_files(ws):
            if not TEST_FILE[lang].search(rel):
                (sc / rel).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ws / rel, sc / rel)
        for g in GIVEN[lang]:
            if (task / lang / g).exists():
                shutil.copy2(task / lang / g, sc / g)
        src, dst = HIDDEN[lang]
        (sc / dst).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(task / lang / src, sc / dst)
        if lang == "agl":
            r = env.run([env.agl, "test", "--seed", str(seed)], sc, "test")
            m = re.search(r"(\d+) passed, (\d+) failed", r["out"])
            passed = r["rc"] == 0 and bool(m) and int(m.group(1)) > 0 and m.group(2) == "0"
        else:
            r = env.run(["go", "test", "-count=1", f"-timeout={TIMEOUT['test'] - 10}s", "./..."], sc, "test")
            passed = r["rc"] == 0
        return {"passed": passed, "wall_s": r["wall_s"], "timed_out": r["timed_out"], "tail": r["out"][-2000:]}
    finally:
        shutil.rmtree(sc, ignore_errors=True)


# --- the loop ----------------------------------------------------------------


def clip(out):
    if len(out) <= OUTPUT_LIMIT:
        return out
    return out[:OUTPUT_LIMIT] + f"\n[output truncated: {len(out) - OUTPUT_LIMIT} more characters]"


def invocation(lang, name, kind, argv, r):
    """The record of one command run: what the summary counts (codes, timings)."""
    return {
        "tool": name,
        "kind": kind,
        "argv": [Path(argv[0]).name] + argv[1:],
        "rc": r["rc"],
        "wall_s": r["wall_s"],
        "timed_out": r["timed_out"],
        "codes": diag_codes(lang, r["out"]),
    }


TOOL_LIMIT_TEXT = "tool-call limit for this round reached; end your turn"


def call_tool(ws, lang, env, cmds, name, inp, record):
    """Run one tool call of the model; each command run goes to `record`. Returns (text, is_error)."""
    try:
        if name == "write_file":
            content = inp.get("content")
            if not isinstance(content, str) or len(content.encode()) > FILE_LIMIT:
                raise ToolError(f"content must be a string of at most {FILE_LIMIT} bytes")
            p = safe_path(ws, inp.get("path"), write_lang=lang)
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(content)
            return f"wrote {inp['path']} ({len(content)} characters)", False
        if name == "read_file":
            p = safe_path(ws, inp.get("path"))
            if not p.is_file():
                raise ToolError(f"no file {inp.get('path')}")
            return clip(p.read_text(errors="replace")), False
        if name == "list_files":
            return "\n".join(list_files(ws)), False
        if name in cmds:
            kind, build = cmds[name]
            argv = build(inp)
            r = env.run(argv, ws, kind)
            record(invocation(lang, name, kind, argv, r))
            return clip(f"exit status: {r['rc']}\n{r['out']}"), False
        raise ToolError(f"no tool named {name}")
    except ToolError as e:
        return str(e), True


def run_task(task, lang, model, env, *, seed, run_index, root, guide, max_rounds=MAX_ROUNDS):
    ws = prepare_workspace(task, lang, root)
    prompt = (ws / "prompt.md").read_text()
    system = SYSTEM[lang].format(rounds=max_rounds, guide=guide)
    tools = TOOLS[lang]
    cmds = commands(lang, env, seed)
    messages = [{"role": "user", "content": prompt}]
    invocations, rounds, usage = [], [], {}
    served = []  # per assistant message: stop_reason and the model that answered
    stop, first_pass, error = "round_limit", None, None
    started = time.monotonic()

    def invoke(name, inp, source, rnd):
        kind, build = cmds[name]
        argv = build(inp)
        r = env.run(argv, ws, kind)
        invocations.append(dict(invocation(lang, name, kind, argv, r), round=rnd, source=source))
        return r

    def record(rnd):
        return lambda inv: invocations.append(dict(inv, round=rnd, source="model"))

    def add_usage(u):
        for k, v in (u or {}).items():
            if isinstance(v, bool) or not isinstance(v, (int, float)):
                continue
            usage[k] = round(usage.get(k, 0) + v, 6) if isinstance(v, float) else usage.get(k, 0) + v

    def api_round(rnd):
        """One round with a model that answers one request at a time: the harness runs each tool call."""
        calls, turns = 0, 0
        pending = []  # tool_result blocks owed to the model
        while True:
            if pending:
                messages.append({"role": "user", "content": pending})
                pending = []
            resp = model.respond(system, messages, tools)
            turns += 1
            add_usage(resp.get("usage"))
            messages.append({"role": "assistant", "content": resp["content"]})
            served.append({"stop_reason": resp["stop_reason"], "model": resp.get("model")})
            uses = [b for b in resp["content"] if b.get("type") == "tool_use"]
            if resp["stop_reason"] == "refusal":
                return calls, turns, True, []
            if resp["stop_reason"] == "tool_use" and uses and calls < TOOL_CALLS_PER_ROUND:
                for b in uses:
                    calls += 1
                    if calls > TOOL_CALLS_PER_ROUND:
                        text, err = TOOL_LIMIT_TEXT, True
                    else:
                        text, err = call_tool(ws, lang, env, cmds, b["name"], b.get("input") or {}, record(rnd))
                    pending.append({"type": "tool_result", "tool_use_id": b["id"], "content": text, "is_error": err})
                continue
            # The turn is over: owe a result for any call that did not run.
            owed = [
                {"type": "tool_result", "tool_use_id": b["id"], "content": "not run: the round ended", "is_error": True}
                for b in uses
            ]
            return calls, turns, False, owed

    def agentic_round(rnd):
        """One round with a model that runs its own tool loop (`claude -p`). The harness's tools are
        served to it by tools_mcp.py, which reports every command it ran."""
        last = messages[-1]["content"]
        text = last if isinstance(last, str) else "\n\n".join(b["text"] for b in last if b.get("type") == "text")
        out = model.turn(text)
        add_usage(out.get("usage"))
        messages.extend(out["messages"])
        served.extend(out["served"])
        for inv in out["invocations"]:
            record(rnd)(inv)
        return out["tool_calls"], out["requests"], out["stop_reason"] == "refusal", []

    agentic = getattr(model, "agentic", False)
    try:
        if agentic:
            model.start(system=system, ws=ws, lang=lang, env=env, seed=seed, tools=[t["name"] for t in tools])
        for rnd in range(1, max_rounds + 1):
            calls, turns, refused, owed = (agentic_round if agentic else api_round)(rnd)
            if refused:
                stop = "refusal"
                rounds.append({"round": rnd, "model_requests": turns, "tool_calls": calls})
                break

            check_tool, test_tool = ("agl_check", "agl_test") if lang == "agl" else ("go_vet", "go_test")
            c = invoke(check_tool, {}, "harness", rnd)
            t = invoke(test_tool, {}, "harness", rnd)
            hidden = score(task, lang, ws, env, seed, root)
            if hidden["passed"] and first_pass is None:
                first_pass = rnd
            green = c["rc"] == 0 and t["rc"] == 0
            rounds.append(
                {
                    "round": rnd,
                    "model_requests": turns,
                    "tool_calls": calls,
                    "check_rc": c["rc"],
                    "test_rc": t["rc"],
                    "visible_green": green,
                    "hidden": hidden,
                }
            )
            label = "agl check --json" if lang == "agl" else "go vet ./..."
            tlabel = "agl test" if lang == "agl" else "go test ./..."
            feedback = (
                f"Round {rnd} of {max_rounds}.\n\n$ {label}\nexit status: {c['rc']}\n{clip(c['out'])}\n"
                f"$ {tlabel}\nexit status: {t['rc']}\n{clip(t['out'])}"
            )
            if green:
                stop = "green"
                break
            if rnd < max_rounds:
                messages.append({"role": "user", "content": owed + [{"type": "text", "text": feedback}]})
    except ModelError as e:
        stop, error = "model_error", str(e)
    finally:
        if agentic:
            model.close()
        files = list_files(ws)
        shutil.rmtree(ws, ignore_errors=True)

    last_hidden = next((r["hidden"] for r in reversed(rounds) if "hidden" in r), None)
    diags = {}
    for i in invocations:
        if i["kind"] == "check":
            for c in i["codes"]:
                diags[c] = diags.get(c, 0) + 1
    return {
        "schema": 1,
        "task": task.name,
        "lang": lang,
        "run_index": run_index,
        "seed": seed,
        "success": bool(last_hidden and last_hidden["passed"]),
        "stop": stop,
        "error": error,
        "rounds_used": len(rounds),
        "first_hidden_pass_round": first_pass,
        "diagnostics": dict(sorted(diags.items(), key=lambda kv: (-kv[1], kv[0]))),
        "timings": {
            "recheck_s": [i["wall_s"] for i in invocations if i["kind"] == "check"],
            "test_s": [i["wall_s"] for i in invocations if i["kind"] == "test"],
            "note": "test_s is a full-package test run: agl has no test cache yet, so every run is the affected-test run",
        },
        "wall_s": round(time.monotonic() - started, 3),
        "rounds": rounds,
        "invocations": invocations,
        "final_files": files,
        "usage": usage,
        "prompt_sha256": sha256(prompt),
        "system_sha256": sha256(system),
        "transcript": {"system": system, "messages": annotate(messages, served)},
    }


def annotate(messages, served):
    """The conversation for the record: each assistant message also names its stop reason and model."""
    out, it = [], iter(served)
    for m in messages:
        out.append(dict(m, **next(it)) if m["role"] == "assistant" else m)
    return out


# --- provenance and summary --------------------------------------------------


def provenance(env, guide):
    def out(argv):
        try:
            return subprocess.run(argv, capture_output=True, text=True, cwd=REPO, timeout=30).stdout.strip()
        except (OSError, subprocess.SubprocessError):
            return None

    return {
        "agl": env.agl,
        "agl_version": out([env.agl, "--version"]),
        "repo_commit": out(["git", "rev-parse", "HEAD"]),
        "repo_dirty": bool(out(["git", "status", "--porcelain"])),
        "go_version": out(["go", "version"]),
        "guide_sha256": sha256(guide),
        "max_rounds": MAX_ROUNDS,
        "tool_calls_per_round": TOOL_CALLS_PER_ROUND,
        "timeouts_s": TIMEOUT,
    }


def median(xs):
    xs = sorted(xs)
    if not xs:
        return None
    n = len(xs)
    return xs[n // 2] if n % 2 else (xs[n // 2 - 1] + xs[n // 2]) / 2


def summarize(records):
    """Per task and language: successes, majority; per language: rate; AGL/Go ratio; timings."""
    by = {}
    for r in records:
        by.setdefault((r["task"], r["lang"]), []).append(r)
    tasks, langs = {}, {}
    for (task, lang), rs in sorted(by.items()):
        ok = sum(r["success"] for r in rs)
        majority = ok * 2 > len(rs)
        tasks.setdefault(task, {})[lang] = {
            "runs": len(rs),
            "successes": ok,
            "majority": majority,
            "mean_rounds": round(sum(r["rounds_used"] for r in rs) / len(rs), 2),
            "errors": sum(r["stop"] == "model_error" for r in rs),
        }
        L = langs.setdefault(lang, {"tasks": 0, "tasks_passed": 0, "recheck_s": [], "test_s": [], "diagnostics": {}})
        L["tasks"] += 1
        L["tasks_passed"] += majority
        for r in rs:
            L["recheck_s"] += r["timings"]["recheck_s"]
            L["test_s"] += r["timings"]["test_s"]
            for c, n in r["diagnostics"].items():
                L["diagnostics"][c] = L["diagnostics"].get(c, 0) + n
    for lang, L in langs.items():
        L["rate"] = L["tasks_passed"] / L["tasks"] if L["tasks"] else None
        for k, line in (("recheck_s", 1.0), ("test_s", 10.0)):
            xs = L.pop(k)
            L[k.replace("_s", "")] = {
                "count": len(xs),
                "median_s": median(xs),
                "max_s": max(xs) if xs else None,
                # The 1 s and 10 s lines of #585 are AGL's; Go is shown for comparison.
                "over_line": sum(x > line for x in xs) if lang == "agl" else None,
                "line_s": line if lang == "agl" else None,
            }
        L["diagnostics"] = dict(sorted(L["diagnostics"].items(), key=lambda kv: (-kv[1], kv[0])))
    ratio = verdict = None
    if "agl" in langs and "go" in langs and langs["go"]["rate"]:
        ratio = langs["agl"]["rate"] / langs["go"]["rate"]
        verdict = "pass" if ratio >= 0.8 else "stop" if ratio < 0.5 else "between"
    return {"tasks": tasks, "langs": langs, "agl_over_go": ratio, "verdict": verdict}


def summary_md(s):
    langs = sorted(s["langs"])
    lines = ["# G1 run summary", "", "| Task | " + " | ".join(langs) + " |", "| --- |" + " --- |" * len(langs)]
    for task, by in s["tasks"].items():
        cells = []
        for lang in langs:
            t = by.get(lang)
            cells.append(
                "" if not t else f"{'✓' if t['majority'] else '✗'} {t['successes']}/{t['runs']}, {t['mean_rounds']} rounds"
            )
        lines.append(f"| {task} | " + " | ".join(cells) + " |")
    lines += ["", "| Language | Tasks passed | Rate | Re-check median / max (> 1 s) | Test median / max (> 10 s) |"]
    lines.append("| --- | --- | --- | --- | --- |")
    for lang in langs:
        L = s["langs"][lang]

        def f(t):
            if not t["count"]:
                return "n/a"
            if t["over_line"] is None:
                return f"{t['median_s']:.3f} / {t['max_s']:.3f} s (no line)"
            return f"{t['median_s']:.3f} / {t['max_s']:.3f} s ({t['over_line']} of {t['count']})"

        lines.append(
            f"| {lang} | {L['tasks_passed']}/{L['tasks']} | {L['rate']:.0%} | {f(L['recheck'])} | {f(L['test'])} |"
        )
    if s["agl_over_go"] is not None:
        lines += ["", f"AGL / Go: **{s['agl_over_go']:.0%}** (pass ≥ 80%, stop < 50%): **{s['verdict']}**."]
    if "agl" in s["langs"]:
        top = list(s["langs"]["agl"]["diagnostics"].items())[:15]
        if top:
            lines += ["", "Most frequent AGL diagnostics:", ""] + [f"- `{c}`: {n}" for c, n in top]
    return "\n".join(lines) + "\n"


def write_summary(out):
    records = [json.loads(p.read_text()) for p in sorted(out.glob("*-run*.json"))]
    s = summarize(records)
    (out / "summary.json").write_text(json.dumps(s, indent=2) + "\n")
    (out / "summary.md").write_text(summary_md(s))
    return s


# --- CLI ---------------------------------------------------------------------


def guide_text(env):
    r = env.run([env.agl, "guide"], REPO, "other")
    if r["rc"] != 0:
        raise SystemExit(f"agl guide failed:\n{r['out']}")
    return r["out"]


def execute(jobs, model_for, env, guide, out, parallel, meta):
    def one(job):
        task, lang, i, seed = job
        rec = run_task(task, lang, model_for(job), env, seed=seed, run_index=i, root=env.root, guide=guide)
        rec["model"] = model_for(job).describe()
        rec["harness"] = meta
        (out / f"{task.name}-{lang}-run{i}.json").write_text(json.dumps(rec, indent=1) + "\n")
        print(f"{task.name} {lang} run{i}: {'ok' if rec['success'] else 'FAIL'} "
              f"({rec['stop']}, {rec['rounds_used']} rounds, {rec['wall_s']:.1f} s)", flush=True)
        return rec

    with concurrent.futures.ThreadPoolExecutor(max_workers=parallel) as ex:
        return list(ex.map(one, jobs))


def reference_model(task, lang):
    """A stub that writes the reference solution in one round: checks the pipeline without a key."""
    pattern = harness_solution[lang]
    src = task / lang
    files = {
        f.relative_to(src).as_posix(): f.read_text()
        for f in sorted(src.rglob("*"))
        if f.is_file() and pattern.match(f.relative_to(src).as_posix())
    }
    return ReplayModel(turn(*write_files(files)), model_id="stub:reference")


# The reference solution's files, as in g1/check.py.
harness_solution = {
    "agl": re.compile(r"^src/(?!.*_test\.agl$).*\.agl$"),
    "go": re.compile(r"^(?!.*_test\.go$)(?!world\.go$).*\.go$"),
}


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    for name in ("run", "replay"):
        p = sub.add_parser(name)
        p.add_argument("--agl", default=str(DEFAULT_AGL))
        p.add_argument("--out", type=Path)
        p.add_argument("--scratch", help="where workspaces go (default: a new temp dir)")
        p.add_argument("--jobs", type=int, default=1, help="runs at once; timings are noisier above 1")
    run = sub.choices["run"]
    run.add_argument("--lang", default="agl,go")
    run.add_argument("--runs", type=int, default=3)
    run.add_argument(
        "--model",
        default=DEFAULT_MODEL,
        help="a Claude model id (Messages API); claude-code or claude-code:ID (the local `claude -p`, "
        f"default {DEFAULT_MODEL}); or stub:reference (no model)",
    )
    run.add_argument("--effort", default="high")
    run.add_argument("--fallbacks", choices=["default"], help="server-side refusal fallback (off: a fallback is a different model)")
    run.add_argument("--seed", type=int, default=0, help="run i of a task uses seed+i for `agl test --seed`")
    run.add_argument("tasks", nargs="*")
    sub.choices["replay"].add_argument("record", type=Path)
    sm = sub.add_parser("summary")
    sm.add_argument("dir", type=Path)
    pb = sub.add_parser("publish", help="ledger, tarball and Release in the aglet-bench repo ($AGL_BENCH_REPO)")
    pb.add_argument("dir", type=Path)
    pb.add_argument("--triage", type=Path, help="the run's triage note, committed as triage/<run-id>.md")
    pb.add_argument("--note", help="marks a run that is not a measurement (stub, aborted): compare leaves it out")
    cp = sub.add_parser("compare", help="markdown over ledgers: run ids, ledger files or run folders")
    cp.add_argument("runs", nargs="+")
    cp.add_argument("--all", action="store_true", help="keep runs whose ledger is marked excluded")
    a = ap.parse_args(argv)

    if a.cmd == "summary":
        print(summary_md(write_summary(a.dir)), end="")
        return 0
    if a.cmd == "publish":
        bench.publish(a.dir, triage=a.triage, note=a.note)
        return 0
    if a.cmd == "compare":
        print(bench.compare([bench.load(r) for r in a.runs], include_excluded=a.all), end="")
        return 0
    if not Path(a.agl).exists():
        raise SystemExit(f"no agl binary at {a.agl}: run `cargo build --release -p agl` or pass --agl")
    root = Path(a.scratch or tempfile.mkdtemp(prefix="g1-harness-"))
    env = Env(Path(a.agl).resolve(), root)
    guide = guide_text(env)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = a.out or bench.runs_dir() / f"{stamp}-{a.cmd}"
    out.mkdir(parents=True, exist_ok=True)
    meta = provenance(env, guide)

    if a.cmd == "replay":
        rec = json.loads(a.record.read_text())
        if rec.get("model", {}).get("kind") == "claude-code":
            raise SystemExit("a claude-code run cannot be replayed: its tool calls ran inside `claude -p`")
        task = TASKS / rec["task"]
        jobs = [(task, rec["lang"], rec["run_index"], rec["seed"])]
        model = ReplayModel.from_record(rec)
        execute(jobs, lambda j: model, env, guide, out, 1, meta)
    else:
        langs = [x for x in a.lang.split(",") if x]
        jobs = [(t, lang, i, a.seed + i) for t in task_dirs(a.tasks) for lang in langs for i in range(a.runs)]
        fallbacks = a.fallbacks
        models = {}

        def model_for(job):
            # One model per job: each run is a fresh conversation.
            key = job[:3]
            if key not in models:
                if a.model == "stub:reference":
                    models[key] = reference_model(job[0], job[1])
                elif a.model == "claude-code" or a.model.startswith("claude-code:"):
                    cc_id = a.model.partition(":")[2] or DEFAULT_MODEL
                    models[key] = ClaudeCodeModel(cc_id, a.effort, tool_calls=TOOL_CALLS_PER_ROUND)
                else:
                    models[key] = ClaudeModel(a.model, a.effort, fallbacks=fallbacks)
            return models[key]

        execute(jobs, model_for, env, guide, out, a.jobs, meta)
    print(summary_md(write_summary(out)), end="")
    print(f"\nresults: {out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
