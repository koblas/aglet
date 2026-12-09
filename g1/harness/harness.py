#!/usr/bin/env python3
"""G1 harness (#589): run a model on the G1 task set and score it.

    harness.py run      [--lang agl,go] [--runs 3] [--model ID|claude-code[:ID]] [--seed N] [--out DIR]
                        [--labels a|b|c] [task ...]
    harness.py replay   RUN.json [--out DIR]
    harness.py summary  DIR
    harness.py reference-tokens [--model ID] [--out FILE]

`run --labels` is the argument-label experiment (#672): AGL only, with the
experiment build of `agl`, the variant's manifest, hidden tests and guide.

`run` writes one JSON file per run and `summary.md` / `summary.json` to DIR.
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
sys.path.insert(0, str(G1))
import build_guide  # noqa: E402
import variants  # noqa: E402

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

# The label-related diagnostics the experiment counts (design note 672, the diagnostics table).
LABEL_NAMES = (
    "call-label-missing",
    "call-label-forbidden",
    "call-label-unknown",
    "call-label-mismatch",
    "call-arguments-mismatch",
    "call-bool-label-missing",
    "call-positional-type-duplicate",
)
# Under today's rule two swapped positional arguments are a type error, not a label
# diagnostic: counted beside the label names, never among them (a known skew of the note).
ARG_TYPE_NAME = "type-value-mismatch"
# The two label names that are about a declaration, not a call (today's rule only).
DECLARATION_NAMES = ("call-bool-label-missing", "call-positional-type-duplicate")

SYSTEM = {
    "agl": """\
You are writing a solution in AGL, a new programming language. Its reference \
is below, between <agl-guide> tags. You have no other documentation, no \
internet, and no other AGL source.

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
            "Run `agl explain CODE`: the rule, an example and the fix for one diagnostic.",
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

    def __init__(self, agl, root, labels=None):
        self.agl = str(agl)
        self.root = Path(root)
        self.labels = labels  # the experiment's variant, "a", "b" or "c"; None outside it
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


# --- label counting (the argument-label experiment, #672) -------------------


def diagnostics(out):
    """The diagnostics of one `agl check --json` output: (name, file, start, end), positions as (line, col)."""
    found = []
    for line in out.splitlines():
        if not line.startswith("{"):
            continue
        try:
            d = json.loads(line)
            sp = d["span"]
            found.append((d["code"], sp["file"], (sp["start"]["line"], sp["start"]["col"]), (sp["end"]["line"], sp["end"]["col"])))
        except (ValueError, KeyError, TypeError):
            continue
    return found


def code_offsets(src, start=0):
    """The offsets of `src` that are code: not in a comment or a string, but inside an f-string's `{…}`."""
    frames, i, n = [], start, len(src)  # ["str", is_f] or ["hole", brace depth]
    while i < n:
        ch = src[i]
        top = frames[-1] if frames else None
        if top and top[0] == "str":
            if ch == "\\":
                i += 2
                continue
            if ch in '"\n':
                frames.pop()
            elif ch == "{" and top[1]:
                frames.append(["hole", 1])
            i += 1
            continue
        if ch == '"':
            frames.append(["str", src[i - 1 : i] == "f"])
        elif not top and src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
            continue
        elif top and ch == "{":
            top[1] += 1
        elif top and ch == "}":
            top[1] -= 1
            if top[1] == 0:
                frames.pop()
        else:
            yield i
        i += 1


def paren_at(src, offset):
    """The offset of the `(` that encloses `offset` in AGL source, or None."""
    stack = []
    for i in code_offsets(src):
        if i >= offset:
            break
        if src[i] == "(":
            stack.append(i)
        elif src[i] == ")" and stack:
            stack.pop()
    return stack[-1] if stack else None


def callee_before(src, paren):
    """The text that is called at the `(` at `paren`: `move`, `xs.push`, `task.channel<Int>`. "" when none."""
    m = re.search(r"[A-Za-z_][\w.]*(?:<[^()\n]*>)?$", src[:paren])
    return m.group(0) if m else ""


def call_text(src, paren):
    """The call at the `(` at `paren`, callee to closing `)`, with white space squeezed: what tells two calls apart."""
    depth, i = 0, paren
    for i in code_offsets(src, paren):
        if src[i] == "(":
            depth += 1
        elif src[i] == ")":
            depth -= 1
            if depth == 0:
                break
    return " ".join((callee_before(src, paren) + src[paren : i + 1]).split())[:300]


def label_sites(ws, out):
    """What one `agl check --json` output says about calls.

    Returns (labels, arg_types). `labels` is one [name, site, call] per
    label diagnostic, where `site` is `file:line:col` of the `(` of the call
    (or declaration) it belongs to, and `call` is that call's text: several
    diagnostics of one call share a site. `arg_types` is the number of `type-value-mismatch` diagnostics whose
    span is exactly one argument of a call.
    """
    labels, arg_types, texts = [], 0, {}
    for name, file, start, end in diagnostics(out):
        if name not in LABEL_NAMES and name != ARG_TYPE_NAME:
            continue
        if file not in texts:
            try:
                texts[file] = (Path(ws) / file).read_text()
            except (OSError, ValueError):
                texts[file] = None
        src = texts[file]
        if src is None:
            if name in LABEL_NAMES:
                labels.append([name, f"{file}:{start[0]}:{start[1]}", ""])
            continue
        lines = src.splitlines(keepends=True)

        def at(pos):
            return sum(len(x) for x in lines[: pos[0] - 1]) + pos[1] - 1

        a, b = at(start), at(end)
        # `call-arguments-mismatch` spans the argument list, from its `(`.
        paren = a if src[a : a + 1] == "(" and name == "call-arguments-mismatch" else paren_at(src, a)
        if name in LABEL_NAMES:
            if paren is None:
                labels.append([name, f"{file}:{start[0]}:{start[1]}", ""])
            else:
                line = src.count("\n", 0, paren) + 1
                col = paren - (src.rfind("\n", 0, paren) + 1) + 1
                labels.append([name, f"{file}:{line}:{col}", call_text(src, paren)])
        elif paren is not None and callee_before(src, paren):
            before = src[paren + 1 : a]
            lead = before[max(before.rfind(","), 0) :].lstrip(",")
            if re.fullmatch(r"\s*(?:[A-Za-z_]\w*:\s*)?(?:mut\s+|take\s+)?", lead) and re.match(r"\s*[,)]", src[b:]):
                arg_types += 1
    return labels, arg_types


def hidden_label_only(env, sc, hidden):
    """Why a hidden test failed, when the only cause is labels in the hidden test's own calls.

    A model that renames a parameter breaks the hidden test's labeled calls
    and nothing else (design note 672, spec gap 3). Returns the names of the
    diagnostics when every diagnostic of the scoring copy is a label
    diagnostic in the hidden test file, else None. `call-label-unknown` alone
    is a renamed parameter; the other names are a moved or re-labeled one.
    """
    r = env.run([env.agl, "check", "--json"], sc, "check")
    # `agl test` runs an unformatted package, so the layout is no cause of the failure.
    found = [d for d in diagnostics(r["out"]) if d[0] != "format-file-not-canonical"]
    if not found or any(name not in LABEL_NAMES or file != hidden for name, file, _, _ in found):
        return None
    names = {}
    for name, _, _, _ in found:
        names[name] = names.get(name, 0) + 1
    return names


def label_counts(invocations):
    """One run's label measures, from its `check` invocations (the model's and the harness's).

    `diagnostics` counts every label diagnostic each check printed, by name.
    `calls` counts, per check, the distinct calls that had one, and
    `declarations` the declarations (the two names of `DECLARATION_NAMES`
    are about a parameter list, and are kept out of `calls`). A call that
    stays wrong over three checks counts three times in both, as every
    diagnostic count of the harness does; `distinct_calls` counts it once,
    telling calls apart by file and text (which survive edits elsewhere in the
    file; two calls written alike in one file count as one).
    """
    by_name = dict.fromkeys(LABEL_NAMES, 0)
    calls_by_name = dict.fromkeys(LABEL_NAMES, 0)
    calls, declarations, arg_types, distinct = 0, 0, 0, set()
    for i in invocations:
        if i["kind"] != "check" or "labels" not in i:
            continue
        sites, decls = set(), set()
        per_name = {}
        for name, site, text in i["labels"]:
            by_name[name] += 1
            per_name.setdefault(name, set()).add(site)
            if name in DECLARATION_NAMES:
                decls.add(site)
            else:
                sites.add(site)
                distinct.add((site.split(":")[0], text or site))
        calls += len(sites)
        declarations += len(decls)
        for name, ss in per_name.items():
            calls_by_name[name] += len(ss)
        arg_types += i["arg_type_mismatches"]
    return {
        "diagnostics": by_name,
        "diagnostics_total": sum(by_name.values()),
        "calls_by_name": calls_by_name,
        "calls": calls,
        "declarations": declarations,
        "distinct_calls": len(distinct),
        "arg_type_mismatches": arg_types,
    }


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


def package_dir(task, lang, labels):
    """The task's files for `lang`: under the experiment, the variant's AGL package."""
    return variants.package_dir(task, labels) if labels and lang == "agl" else task / lang


def stage_given(task, lang, labels, dst):
    """Copy the given files into `dst`. Under the experiment the manifest names the variant's rule."""
    src = package_dir(task, lang, labels)
    for g in GIVEN[lang]:
        if (src / g).exists():
            shutil.copy2(src / g, dst / g)
    if labels and lang == "agl":
        toml = dst / "agl.toml"
        toml.write_text(variants.manifest(toml.read_text(), variants.RULE[labels]))


def prepare_workspace(task, lang, root, labels=None, agl=None):
    ws = Path(tempfile.mkdtemp(prefix=f"ws-{task.name}-{lang}-", dir=root))
    if REPO.resolve() in ws.resolve().parents:
        raise SystemExit(f"workspace {ws} is inside the repository; set --scratch outside it")
    stage_given(task, lang, labels, ws)
    if lang == "agl":
        (ws / "src").mkdir()
    prompt = strip_prompt((task / "prompt.md").read_text(), lang)
    (ws / "prompt.md").write_text(build_guide.render_prompt(prompt, labels, agl) if lang == "agl" else prompt)
    return ws


def score(task, lang, ws, env, seed, root):
    """Run the hidden tests on a copy of the workspace. The model never sees this."""
    sc = Path(tempfile.mkdtemp(prefix=f"score-{task.name}-{lang}-", dir=root))
    try:
        for rel in list_files(ws):
            if not TEST_FILE[lang].search(rel):
                (sc / rel).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(ws / rel, sc / rel)
        # The given files and the hidden test are the variant's own: the task's would judge
        # a `b` or `c` run under today's rule.
        stage_given(task, lang, env.labels, sc)
        src, dst = HIDDEN[lang]
        (sc / dst).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(package_dir(task, lang, env.labels) / src, sc / dst)
        if lang == "agl":
            r = env.run([env.agl, "test", "--seed", str(seed)], sc, "test")
            m = re.search(r"(\d+) passed, (\d+) failed", r["out"])
            passed = r["rc"] == 0 and bool(m) and int(m.group(1)) > 0 and m.group(2) == "0"
        else:
            r = env.run(["go", "test", "-count=1", f"-timeout={TIMEOUT['test'] - 10}s", "./..."], sc, "test")
            passed = r["rc"] == 0
        out = {"passed": passed, "wall_s": r["wall_s"], "timed_out": r["timed_out"], "tail": r["out"][-2000:]}
        if env.labels and lang == "agl" and not passed:
            out["label_only"] = hidden_label_only(env, sc, dst)
        return out
    finally:
        shutil.rmtree(sc, ignore_errors=True)


# --- the loop ----------------------------------------------------------------


def clip(out):
    if len(out) <= OUTPUT_LIMIT:
        return out
    return out[:OUTPUT_LIMIT] + f"\n[output truncated: {len(out) - OUTPUT_LIMIT} more characters]"


def invocation(lang, name, kind, argv, r, ws=None, labels=None):
    """The record of one command run: what the summary counts (codes, timings).

    Under the experiment (`labels`), a check also records its label diagnostics
    by call: the workspace is read now, while it is what the check saw.
    """
    inv = {
        "tool": name,
        "kind": kind,
        "argv": [Path(argv[0]).name] + argv[1:],
        "rc": r["rc"],
        "wall_s": r["wall_s"],
        "timed_out": r["timed_out"],
        "codes": diag_codes(lang, r["out"]),
    }
    if labels and lang == "agl" and kind == "check" and ws is not None:
        inv["labels"], inv["arg_type_mismatches"] = label_sites(ws, r["out"])
    return inv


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
            record(invocation(lang, name, kind, argv, r, ws, env.labels))
            return clip(f"exit status: {r['rc']}\n{r['out']}"), False
        raise ToolError(f"no tool named {name}")
    except ToolError as e:
        return str(e), True


def run_task(task, lang, model, env, *, seed, run_index, root, guide, max_rounds=MAX_ROUNDS):
    ws = prepare_workspace(task, lang, root, env.labels, env.agl)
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
        invocations.append(dict(invocation(lang, name, kind, argv, r, ws, env.labels), round=rnd, source=source))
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
    experiment = {}
    if env.labels and lang == "agl":
        experiment = {
            "labels": env.labels,
            "labels_rule": variants.RULE[env.labels],
            "label_diagnostics": label_counts(invocations),
            "tool_calls": sum(r["tool_calls"] for r in rounds),
            # `agl explain` shows today's call form under every rule (a skew of the note).
            "explain_calls": sum(i["tool"] == "agl_explain" for i in invocations),
            "output_tokens": usage.get("output_tokens"),
            "hidden_label_only": last_hidden.get("label_only") if last_hidden else None,
        }
    return {
        "schema": 1,
        "task": task.name,
        "lang": lang,
        **experiment,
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
        # A run of the label experiment is its own column, `agl:a`, `agl:b` or `agl:c`.
        by.setdefault((r["task"], f"{r['lang']}:{r['labels']}" if r.get("labels") else r["lang"]), []).append(r)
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
                "over_line": sum(x > line for x in xs) if lang.startswith("agl") else None,
                "line_s": line if lang.startswith("agl") else None,
            }
        L["diagnostics"] = dict(sorted(L["diagnostics"].items(), key=lambda kv: (-kv[1], kv[0])))
    ratio = verdict = None
    if "agl" in langs and "go" in langs and langs["go"]["rate"]:
        ratio = langs["agl"]["rate"] / langs["go"]["rate"]
        verdict = "pass" if ratio >= 0.8 else "stop" if ratio < 0.5 else "between"
    out = {"tasks": tasks, "langs": langs, "agl_over_go": ratio, "verdict": verdict}
    labelled = [r for r in records if r.get("labels")]
    if labelled:
        out["labels"] = summarize_labels(labelled)
    return out


def summarize_labels(records):
    """The experiment's measures per variant (#672, Measures), and per run index for the spread between runs."""

    def measures(rs):
        by_task = {}
        for r in rs:
            by_task.setdefault(r["task"], []).append(r["success"])
        names = dict.fromkeys(LABEL_NAMES, 0)
        calls_by_name = dict.fromkeys(LABEL_NAMES, 0)
        for r in rs:
            for n, c in r["label_diagnostics"]["diagnostics"].items():
                names[n] = names.get(n, 0) + c
            for n, c in r["label_diagnostics"]["calls_by_name"].items():
                calls_by_name[n] = calls_by_name.get(n, 0) + c
        tokens = [r["output_tokens"] for r in rs if r["output_tokens"] is not None]
        failed_on_labels = [r for r in rs if not r["success"] and r.get("hidden_label_only")]
        return {
            "runs": len(rs),
            "runs_passed": sum(r["success"] for r in rs),
            "tasks": len(by_task),
            "tasks_passed": sum(sum(ok) * 2 > len(ok) for ok in by_task.values()),
            "label_diagnostics": names,
            "label_diagnostics_total": sum(names.values()),
            "label_calls_by_name": calls_by_name,
            "label_calls": sum(r["label_diagnostics"]["calls"] for r in rs),
            "label_declarations": sum(r["label_diagnostics"]["declarations"] for r in rs),
            "label_distinct_calls": sum(r["label_diagnostics"]["distinct_calls"] for r in rs),
            "arg_type_mismatches": sum(r["label_diagnostics"]["arg_type_mismatches"] for r in rs),
            "tool_calls": sum(r["tool_calls"] for r in rs),
            "explain_calls": sum(r.get("explain_calls", 0) for r in rs),
            "median_tool_calls": median([r["tool_calls"] for r in rs]),
            "rounds": sum(r["rounds_used"] for r in rs),
            "median_rounds": median([r["rounds_used"] for r in rs]),
            "output_tokens": sum(tokens) if tokens else None,
            "median_output_tokens": median(tokens),
            "failed_on_renamed_parameter": sum(set(r["hidden_label_only"]) == {"call-label-unknown"} for r in failed_on_labels),
            "failed_on_other_labels": sum(set(r["hidden_label_only"]) != {"call-label-unknown"} for r in failed_on_labels),
        }

    out = {}
    for v in sorted({r["labels"] for r in records}):
        rs = [r for r in records if r["labels"] == v]
        m = measures(rs)
        m["rule"] = variants.RULE[v]
        m["excluded_tasks"] = sorted({t for r in rs for t in r.get("harness", {}).get("excluded_tasks", [])})
        m["by_run"] = {str(i): measures([r for r in rs if r["run_index"] == i]) for i in sorted({r["run_index"] for r in rs})}
        out[v] = m
    return out


def labels_md(labels):
    vs = sorted(labels)

    def row(title, f):
        return f"| {title} | " + " | ".join(str(f(labels[v])) for v in vs) + " |"

    def n(x):
        return "n/a" if x is None else x

    lines = ["", "## Argument-label experiment (#672)", ""]
    lines += ["| Measure | " + " | ".join(f"{v} (`{labels[v]['rule']}`)" for v in vs) + " |", "| --- |" + " --- |" * len(vs)]
    lines += [
        row("Runs passed", lambda m: f"{m['runs_passed']}/{m['runs']}"),
        row("Tasks passed (majority of runs)", lambda m: f"{m['tasks_passed']}/{m['tasks']}"),
        row("Output tokens, median per run", lambda m: n(m["median_output_tokens"])),
        row("Tool calls, median per run", lambda m: n(m["median_tool_calls"])),
        row("Rounds, median per run", lambda m: n(m["median_rounds"])),
        row("Output tokens, total", lambda m: n(m["output_tokens"])),
        row("Tool calls, total", lambda m: m["tool_calls"]),
        row("Rounds, total", lambda m: m["rounds"]),
        row("Label diagnostics", lambda m: m["label_diagnostics_total"]),
        row("Calls with a label diagnostic", lambda m: m["label_calls"]),
        row("Distinct calls with a label diagnostic", lambda m: m["label_distinct_calls"]),
        row("Declarations with a label diagnostic", lambda m: m["label_declarations"]),
    ]
    for name in LABEL_NAMES:
        lines.append(row(f"`{name}`: diagnostics / calls", lambda m, k=name: f"{m['label_diagnostics'][k]} / {m['label_calls_by_name'][k]}"))
    lines += [
        row("Type mismatches at an argument (not a label diagnostic)", lambda m: m["arg_type_mismatches"]),
        row("Runs failed only on a renamed parameter", lambda m: m["failed_on_renamed_parameter"]),
        row("Runs failed only on other labels in the hidden test", lambda m: m["failed_on_other_labels"]),
        row("`agl explain` calls (its examples are in today's form)", lambda m: m["explain_calls"]),
        row("Tasks left out of the variant", lambda m: ", ".join(m["excluded_tasks"]) or "none"),
    ]
    lines += ["", "Spread between runs (per run index: median output tokens and median tool calls per task, "
              "then totals, runs passed and label diagnostics):", ""]  # fmt: skip
    for v in vs:
        for i, m in labels[v]["by_run"].items():
            lines.append(
                f"- {v} run{i}: median {n(m['median_output_tokens'])} tokens, median {n(m['median_tool_calls'])} tool calls; "
                f"{n(m['output_tokens'])} tokens, {m['tool_calls']} tool calls, "
                f"{m['runs_passed']}/{m['runs']} passed, {m['label_diagnostics_total']} label diagnostics"
            )
    lines += [
        "",
        "Diagnostics are counted over every `agl check` of a run, the model's and the harness's, so a call "
        "left wrong over several checks counts each time; the distinct line counts it once. A type mismatch "
        "at an argument is how today's rule reports two swapped positional arguments: it is listed beside the "
        "label diagnostics and is not one of them.",
    ]
    return lines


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
    if s.get("labels"):
        lines += labels_md(s["labels"])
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
    if not env.labels:
        return r["out"]
    # The experiment's guide is the committed one, and it must be what this binary builds.
    committed = build_guide.GUIDE / f"guide-{env.labels}.md"
    try:
        built = build_guide.build(env.labels, env.agl, r["out"])
    except build_guide.GuideError as e:
        raise SystemExit(f"the guide for variant {env.labels} does not build:\n{e}") from e
    if not committed.exists() or committed.read_text() != built:
        raise SystemExit(f"{committed} is stale for {env.agl}: run g1/build_guide.py")
    return built


def execute(jobs, model_for, env, guide, out, parallel, meta):
    def one(job):
        task, lang, i, seed = job
        rec = run_task(task, lang, model_for(job), env, seed=seed, run_index=i, root=env.root, guide=guide)
        rec["model"] = model_for(job).describe()
        rec["harness"] = meta
        name = f"{lang}-{rec['labels']}" if rec.get("labels") else lang
        (out / f"{task.name}-{name}-run{i}.json").write_text(json.dumps(rec, indent=1) + "\n")
        extra = ""
        if rec.get("labels"):
            d = rec["label_diagnostics"]
            extra = (f", {rec['tool_calls']} tool calls, {rec['output_tokens']} output tokens, "
                     f"{d['diagnostics_total']} label diagnostics on {d['calls']} calls, "
                     f"{d['arg_type_mismatches']} argument type mismatches")
        print(f"{task.name} {name} run{i}: {'ok' if rec['success'] else 'FAIL'} "
              f"({rec['stop']}, {rec['rounds_used']} rounds, {rec['wall_s']:.1f} s{extra})", flush=True)
        return rec

    with concurrent.futures.ThreadPoolExecutor(max_workers=parallel) as ex:
        return list(ex.map(one, jobs))


def build_experiment_agl():
    """The experiment build of `agl`, built when it is not there. Returns its path."""
    if not variants.EXPERIMENT_AGL.exists():
        print(f"building {variants.EXPERIMENT_AGL.relative_to(REPO)}: {' '.join(variants.BUILD)}", flush=True)
        if subprocess.run(variants.BUILD, cwd=REPO).returncode != 0:
            raise SystemExit("the experiment build of agl failed")
    return str(variants.EXPERIMENT_AGL)


LEXEME = re.compile(r'//[^\n]*|f?"(?:\\.|[^"\\\n])*"|[A-Za-z_]\w*|\d[\w.]*|\.\.[=<]|[-=!<>]=|->|=>|\S')
LEXEME_NAME = "g1-lexemes-1"


def reference_tokens(model_id):
    """Tokens in the reference solutions, once per variant (#672, Measures), with the tokenizer named.

    The run model's own tokenizer is the Messages API's token-count endpoint.
    When it cannot be reached (no `anthropic` package, no key, no network)
    that is recorded and the count is `g1-lexemes-1`: the harness's own split
    of the source into comments, strings, words, numbers and punctuation. It
    is not a model's tokenizer; it ranks the variants, and the triage must
    say which of the two it reports.
    """
    count, tokenizer, unreachable = None, None, None
    try:
        import anthropic  # noqa: PLC0415 - lazy, as in models.py

        client = anthropic.Anthropic()

        def api(text):
            return client.messages.count_tokens(model=model_id, messages=[{"role": "user", "content": text}]).input_tokens

        api("fn")
        count = api
        tokenizer = f"anthropic messages.count_tokens, model {model_id} (each file as one user message)"
    except Exception as e:  # noqa: BLE001 - any failure means the tokenizer is not reachable
        unreachable = f"no tokenizer for {model_id} could be reached: {type(e).__name__}: {str(e).splitlines()[0][:200] if str(e) else ''}"

        def count(text):
            return len(LEXEME.findall(text))

        tokenizer = f"{LEXEME_NAME} (the harness's lexeme count, pattern LEXEME in g1/harness/harness.py; not a model tokenizer)"
    out = {"model": model_id, "tokenizer": tokenizer, "model_tokenizer_unreachable": unreachable, "variants": {}}
    for v in sorted(variants.RULE):
        left_out = variants.excluded(v)
        sol = hid = nbytes = n = 0
        for task in task_dirs([]):
            if task.name in left_out:
                continue
            n += 1
            src = variants.package_dir(task, v)
            for f in sorted(src.rglob("*.agl")):
                rel = f.relative_to(src).as_posix()
                text = f.read_text()
                if harness_solution["agl"].match(rel):
                    sol += count(text)
                    nbytes += len(text.encode())
                elif rel == HIDDEN["agl"][0]:
                    hid += count(text)
        out["variants"][v] = {
            "rule": variants.RULE[v],
            "tasks": n,
            "excluded_tasks": sorted(left_out),
            "solution_tokens": sol,
            "solution_bytes": nbytes,
            "hidden_test_tokens": hid,
        }
    return out


def reference_tokens_md(c):
    lines = [f"Reference-solution tokens, tokenizer: {c['tokenizer']}"]
    if c["model_tokenizer_unreachable"]:
        lines.append(c["model_tokenizer_unreachable"])
    lines += ["", "| Variant | Tasks | Solution tokens | Solution bytes | Hidden-test tokens |", "| --- | --- | --- | --- | --- |"]
    for v, m in c["variants"].items():
        lines.append(f"| {v} (`{m['rule']}`) | {m['tasks']} | {m['solution_tokens']} | {m['solution_bytes']} | {m['hidden_test_tokens']} |")
    return "\n".join(lines) + "\n"


def reference_model(task, lang, labels=None):
    """A stub that writes the reference solution in one round: checks the pipeline without a key."""
    pattern = harness_solution[lang]
    src = package_dir(task, lang, labels)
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
        p.add_argument("--agl", help=f"default {DEFAULT_AGL.relative_to(REPO)}; with --labels, {variants.EXPERIMENT_AGL.relative_to(REPO)}")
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
    run.add_argument(
        "--labels",
        choices=sorted(variants.RULE),
        help="the argument-label experiment (#672): run AGL under variant a (today), b (always) or c (first), "
        "with the experiment build of agl",
    )
    run.add_argument("tasks", nargs="*")
    sub.choices["replay"].add_argument("record", type=Path)
    sm = sub.add_parser("summary")
    sm.add_argument("dir", type=Path)
    rt = sub.add_parser("reference-tokens", help="count the tokens of the reference solutions, once per variant")
    rt.add_argument("--model", default=DEFAULT_MODEL, help="the run's model: its tokenizer is used when it can be reached")
    rt.add_argument("--out", type=Path, default=variants.VARIANTS / "reference-tokens.json")
    a = ap.parse_args(argv)

    if a.cmd == "summary":
        print(summary_md(write_summary(a.dir)), end="")
        return 0
    if a.cmd == "reference-tokens":
        counts = reference_tokens(a.model)
        a.out.write_text(json.dumps(counts, indent=2) + "\n")
        print(reference_tokens_md(counts), end="")
        return 0
    labels = None
    if a.cmd == "run":
        labels = a.labels
    else:
        rec = json.loads(a.record.read_text())
        labels = rec.get("labels")
    excluded = []
    if labels:
        a.agl = a.agl or build_experiment_agl()
        variants.require_experiment(a.agl)
        excluded = sorted(variants.excluded(labels))
    a.agl = a.agl or str(DEFAULT_AGL)
    if not Path(a.agl).exists():
        raise SystemExit(f"no agl binary at {a.agl}: run `cargo build --release -p agl` or pass --agl")
    root = Path(a.scratch or tempfile.mkdtemp(prefix="g1-harness-"))
    env = Env(Path(a.agl).resolve(), root, labels)
    guide = guide_text(env)
    stamp = datetime.datetime.now().strftime("%Y%m%d-%H%M%S")
    out = a.out or G1 / "results" / f"{stamp}-{a.cmd}"
    out.mkdir(parents=True, exist_ok=True)
    meta = provenance(env, guide)
    if labels:
        meta.update(labels=labels, labels_rule=variants.RULE[labels], excluded_tasks=excluded)

    if a.cmd == "replay":
        if rec.get("model", {}).get("kind") == "claude-code":
            raise SystemExit("a claude-code run cannot be replayed: its tool calls ran inside `claude -p`")
        task = TASKS / rec["task"]
        jobs = [(task, rec["lang"], rec["run_index"], rec["seed"])]
        model = ReplayModel.from_record(rec)
        execute(jobs, lambda j: model, env, guide, out, 1, meta)
    else:
        # The experiment is AGL only: Go has no variants and runs once, without --labels.
        langs = ["agl"] if labels else [x for x in a.lang.split(",") if x]
        tasks = task_dirs(a.tasks)
        for t in tasks:
            if t.name in excluded:
                print(f"{t.name}: left out of variant {labels} ({variants.excluded(labels)[t.name]})", flush=True)
        jobs = [(t, lang, i, a.seed + i) for t in tasks if t.name not in excluded for lang in langs for i in range(a.runs)]
        fallbacks = a.fallbacks
        models = {}

        def model_for(job):
            # One model per job: each run is a fresh conversation.
            key = job[:3]
            if key not in models:
                if a.model == "stub:reference":
                    models[key] = reference_model(job[0], job[1], labels)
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
