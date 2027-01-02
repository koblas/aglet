#!/usr/bin/env python3
"""G3 harness: a model changes the reference program, and tasks.py scores the change. README.md says more.

    loop.py run [--lang agl,go,rust,blood,moonbit] [--runs N] [--model ID,...] [--budget USD] [--out DIR] TASK ...
    loop.py summary DIR
    loop.py serve ...    # the tool server that `claude -p` starts; not for a person

`run` writes one JSON file per run and `summary.md` to DIR. It leaves out the runs that DIR already has,
so the same command goes on after a stop.
"""

import argparse
import concurrent.futures
import datetime
import json
import os
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
G3 = HERE.parent
REPO = G3.parent
REFERENCE = G3 / "reference"
sys.dont_write_bytecode = True
sys.path[:0] = [str(HERE), str(REPO / "g1/harness"), str(REFERENCE)]  # HERE too: the tool server runs under -I
import bench  # noqa: E402
import harness as g1  # noqa: E402
import testcode  # noqa: E402
import tools_mcp  # noqa: E402
from check import check_input  # noqa: E402
from models import SERVER, ClaudeCodeModel, ModelError  # noqa: E402

LANGUAGES = ("agl", "go", "rust", "blood", "moonbit")
# What the repository does not hold, per rival language: DIR/LANG/program, DIR/LANG/guide.md and DIR/LANG/toolchain.
RIVALS = Path(os.environ.get("G3_RIVALS") or Path.home() / ".cache/aglet-bench/rivals")
MAX_ROUNDS = 8
CALLS_PER_ROUND = 200
TURN_TIMEOUT = 3600
TIMEOUT = 300
PROGRAM = "target/tariff"
BUILT = ("target", "_build")  # what the toolchains write
# Beside the program in the workspace. They are not part of it, so they do not count as changed lines.
BESIDE = ("SPEC.md", "check.py", "prompt.md", "sample", "failing")
# Set by the harness, so a run cannot loosen what it is checked under.
MANIFESTS = ("agl.toml", "go.mod", "Cargo.toml", "package.blood", "blood-lint.json", "moon.mod")
# Left out of the copy: the READMEs point to files that a run may not see, and the AGL version has none.
LEFT_OUT = shutil.ignore_patterns("README.md", ".gitignore", *BUILT, "pkg.generated.mbti")

# Per language: how to build, check, test and format. {filter} is the model's, if it gave one.
COMMANDS = {
    "agl": {
        "build": [["agl", "build", "--release"]],
        "check": [["agl", "check"]],
        "test": ["agl", "test"],
        "format": [["agl", "fmt", "src"]],
    },
    "go": {
        "build": [["go", "build", "-o", PROGRAM, "./cmd/tariff"]],
        "check": [["go", "vet", "./..."]],
        "test": ["go", "test", "./..."],
        "format": [["gofmt", "-w", "cmd", "internal"]],
    },
    "rust": {
        "build": [["cargo", "build", "--release", "--offline"], ["cp", "target/release/tariff", PROGRAM]],
        "check": [["cargo", "check", "--all-targets", "--offline"]],
        "test": ["cargo", "test", "--offline"],
        "format": [["cargo", "fmt"]],
    },
    "blood": {  # it ships no formatter
        "build": [["blood", "build", "--release", "--offline", "-o", PROGRAM]],
        "check": [["blood", "check", "--offline"]],
        "test": ["blood", "test", "--offline"],
    },
    "moonbit": {  # its program is WebAssembly, so the file that runs is a script
        "build": [
            ["moon", "build"],
            ["sh", "-c", f"""printf '#!/bin/sh\\nexec "%s" "%s" -- "$@"\\n' "$(command -v moonrun)" "$PWD/$(find _build -name main.wasm | head -1)" """
                         f">{PROGRAM} && chmod +x {PROGRAM}"],
        ],
        "check": [["moon", "check"]],
        "test": ["moon", "test"],
        "format": [["moon", "fmt"]],
    },
}
QUERIES = ("members", "def", "refs", "callers", "impls", "find")

LANGUAGE_TEXT = {
    "agl": """\
The program is written in AGL, a new programming language. Its reference is below, between \
<agl-guide> tags. The code is in `src/`.""",
    "blood": """\
The program is written in Blood, a new programming language. Its guide for agents is below, between \
<blood-guide> tags. The code is in `src/`.""",
    "moonbit": """\
The program is written in MoonBit, a new programming language. Its guide for agents is below, between \
<moonbit-guide> tags. The code is in `src/`, and the program is built as WebAssembly.""",
    "go": "The program is written in Go. The code is in `cmd/` and `internal/`.",
    "rust": "The program is written in Rust. The code is in `src/`.",
}
SYSTEM = """\
You are changing an existing program. {language}

The workspace holds the program, and beside it `SPEC.md`, `sample/`, `check.py` and `prompt.md`, the \
task. Use the tools to read and change files and to run the toolchain. There is no internet, and no \
package may be added.

When you think the task is done, end your turn without calling a tool. The harness then builds and \
checks the program and runs its unit tests, and shows you the output if any of them fails. You have up \
to {rounds} such rounds. The task is scored afterwards by hidden tests that run the program, and by its \
unit tests.
"""
# g3/tasks/README.md, "Running one": the same words in every language.
BEFORE_PROMPT = """\
The program in this directory follows SPEC.md, and `check.py` runs it on `sample/`. Make the change \
below. Where it says something else than SPEC.md, it counts, and so files in `sample/` that it touches \
may no longer be right. Change and add unit tests as the change needs.

"""

S, I = {"type": "string"}, {"type": "integer"}
TOOLS = [
    g1._tool("list_files", "List the files of the workspace, or of one directory of it.", {"path": S}),
    g1._tool(
        "read_file",
        "Read a file, with line numbers. `offset` is the first line and `limit` the number of lines.",
        {"path": S, "offset": I, "limit": I},
        ["path"],
    ),
    g1._tool(
        "search",
        "Search the program's code for a regular expression. `path`, if given, is a file or directory to search instead.",
        {"pattern": S, "path": S},
        ["pattern"],
    ),
    g1._tool(
        "edit_file",
        "Replace `old` with `new` in a file. `old` must be in it exactly once, unless `all` is true.",
        {"path": S, "old": S, "new": S, "all": {"type": "boolean"}},
        ["path", "old", "new"],
    ),
    g1._tool("write_file", "Create or replace a file.", {"path": S, "content": S}, ["path", "content"]),
    g1._tool("delete_file", "Delete a file.", {"path": S}, ["path"]),
    g1._tool("build", "Build the program."),
    g1._tool("check", "Check the program without building it."),
    g1._tool("test", "Run the unit tests. `filter`, if given, runs only the tests whose name contains it.", {"filter": S}),
    g1._tool("format", "Put the code into the language's standard layout."),
    g1._tool(
        "run_samples",
        "Build the program and run it on every input of `sample/`, and of `failing/` if there is one. "
        "Reports each command whose output differs from `expected/`.",
    ),
    g1._tool(
        "run_program",
        "Build the program and run it once on a copy of an input directory such as `sample/year`. "
        '`args` are its arguments, with {} for the directory: ["bill", "{}", "2026-01"]. Shows the output '
        "and the files it wrote below out/.",
        {"input": S, "args": {"type": "array", "items": S}},
        ["input", "args"],
    ),
]
AGL_TOOLS = [
    g1._tool("agl_fix", "Run `agl fix`: apply the safe fixes of the package's diagnostics."),
    g1._tool("agl_explain", "Run `agl explain CODE`: the rule, an example and the fix for a diagnostic, or a topic that the guide lists.", {"code": S}, ["code"]),
    g1._tool(
        "agl_query",
        "Run `agl query KIND NAME`. KIND is " + ", ".join(QUERIES) + ".",
        {"kind": {"type": "string", "enum": list(QUERIES)}, "name": S},
        ["kind", "name"],
    ),
]
BLOOD_TOOLS = [
    g1._tool("blood_guide", "Run `blood guide TOPIC`. `list` names the topics.", {"topic": S}, ["topic"]),
    g1._tool("blood_show", "Run `blood show NAME`: a declaration, or its callers.", {"name": S, "callers": {"type": "boolean"}}, ["name"]),
    g1._tool("blood_lint", "Run `blood lint`, with `--fix` if `fix` is true.", {"fix": {"type": "boolean"}}),
]
IDE = ("doc", "peek-def", "outline", "find-references")
MOONBIT_TOOLS = [
    g1._tool("moon_explain", "Run `moon explain --diagnostic CODE`.", {"code": S}, ["code"]),
    g1._tool(
        "moon_ide",
        "Run `moon ide KIND QUERY`. KIND is " + ", ".join(IDE) + ".",
        {"kind": {"type": "string", "enum": list(IDE)}, "query": S},
        ["kind", "query"],
    ),
]
OWN_TOOLS = {"agl": AGL_TOOLS, "blood": BLOOD_TOOLS, "moonbit": MOONBIT_TOOLS}


def tools(lang):
    return [t for t in TOOLS if t["name"] != "format" or "format" in COMMANDS[lang]] + OWN_TOOLS.get(lang, [])


# --- processes ---------------------------------------------------------------

# What a C linker or a pinned toolchain may need. Nothing here is a secret.
PASSED_ON = re.compile(r"NIX_\w+|SDKROOT|DEVELOPER_DIR|MACOSX_DEPLOYMENT_TARGET|AGL_CLANG|RUSTUP_TOOLCHAIN|GOROOT")


def toolchain_env(agl, root):
    """The whole environment of every command: no key, no login, no user HOME."""
    root = Path(root)
    env = {k: v for k, v in os.environ.items() if PASSED_ON.fullmatch(k) and k != "NIX_CONFIG"}
    for d in ("home", "tmp"):
        (root / d).mkdir(parents=True, exist_ok=True)
    env |= {
        "PATH": f"{Path(agl).parent}:{os.environ.get('PATH', '/usr/bin:/bin')}",
        "HOME": str(root / "home"),
        "TMPDIR": str(root / "tmp"),
        "GOCACHE": str(root / "gocache"),
        "GOPATH": str(root / "gopath"),
        "GOPROXY": "off",
        "GOTOOLCHAIN": "local",
        "CARGO_HOME": str(root / "cargo"),
        "LANG": "C.UTF-8",
    }
    for lang in ("blood", "moonbit"):
        home = RIVALS / lang / "toolchain"
        if home.is_dir():
            env["PATH"] = f"{home}:{home / 'bin'}:{env['PATH']}"
            if lang == "moonbit":
                env["MOON_HOME"] = str(home)
    rustup = Path(os.environ.get("RUSTUP_HOME") or Path.home() / ".rustup")
    if rustup.is_dir():
        env["RUSTUP_HOME"] = str(rustup)
    return env


def execute(argv, cwd, env, timeout=TIMEOUT):
    start = time.monotonic()
    try:
        p = subprocess.run(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT, text=True, errors="replace", timeout=timeout)  # fmt: skip
        rc, out = p.returncode, p.stdout
    except subprocess.TimeoutExpired:
        rc, out = 124, f"[timed out after {timeout} s]\n"
    except OSError as e:
        rc, out = 127, f"{e}\n"
    return {"argv": argv, "rc": rc, "out": out, "wall_s": round(time.monotonic() - start, 3)}


def steps(lang, kind, ws, env):
    """Runs the commands of one kind until one fails, as one result."""
    if kind == "test":
        return execute(COMMANDS[lang]["test"], ws, env)
    done = []
    for argv in COMMANDS[lang][kind]:
        done.append(execute(argv, ws, env))
        if done[-1]["rc"]:
            break
    return {
        "argv": done[0]["argv"],
        "rc": done[-1]["rc"],
        "out": "".join(d["out"] for d in done),
        "wall_s": round(sum(d["wall_s"] for d in done), 3),
    }


# --- the tools -----------------------------------------------------------------


class Server(tools_mcp.Server):
    """The tools, over MCP. What the protocol needs is G1's."""

    def __init__(self, lang, ws, env, log, limit):
        self.lang, self.ws, self.env, self.log, self.limit = lang, Path(ws).resolve(), env, log, limit
        self.calls = 0

    def handle(self, msg):
        if msg.get("method") == "tools/list" and msg.get("id") is not None:
            listed = [{"name": t["name"], "description": t["description"], "inputSchema": t["input_schema"]} for t in tools(self.lang)]
            return {"jsonrpc": "2.0", "id": msg["id"], "result": {"tools": listed}}
        return super().handle(msg)

    def call(self, params):
        name, args = params.get("name"), params.get("arguments") or {}
        self.calls += 1
        if self.calls > self.limit:
            return g1.TOOL_LIMIT_TEXT, True
        if name not in {t["name"] for t in tools(self.lang)}:
            return f"no tool named {name}", True
        try:
            return g1.clip(getattr(self, f"do_{name}")(**args)), False
        except g1.ToolError as e:
            return str(e), True
        except TypeError as e:
            return f"wrong arguments: {e}", True
        except Exception as e:  # noqa: BLE001 - a bad call is the model's error, never the server's end
            return f"tool failed: {type(e).__name__}: {e}", True

    # files

    def path(self, rel, write=False):
        p = g1.safe_path(self.ws, rel) if rel not in (None, "", ".") else self.ws
        first = p.relative_to(self.ws).parts[:1]
        if first and first[0] in BUILT:
            raise g1.ToolError(f"{first[0]}/ holds what the toolchain builds")
        if write and p.name.casefold() in {n.casefold() for n in (*MANIFESTS, *tools_mcp.INSTRUCTION_FILES)}:
            raise g1.ToolError(f"{p.name} cannot be changed")
        return p

    def file(self, rel, write=False):
        p = self.path(rel, write)
        if not p.is_file():
            raise g1.ToolError(f"no file {rel}")
        return p

    def files(self, top):
        found = [top] if top.is_file() else sorted(p for p in top.rglob("*") if p.is_file() and not p.is_symlink())
        return [p for p in found if p.relative_to(self.ws).parts[0] not in BUILT]

    def do_list_files(self, path=None):
        top = self.path(path)
        shown = self.files(top)
        if top == self.ws:  # the inputs are some 200 files: name their directories only
            shown = [p for p in shown if p.relative_to(self.ws).parts[0] not in ("sample", "failing")]
            shown += [p for d in ("sample", "failing") for p in sorted((self.ws / d).glob("*")) if p.is_dir() or d == "failing"]
        return "\n".join(p.relative_to(self.ws).as_posix() + ("/" if p.is_dir() else "") for p in shown)

    def do_read_file(self, path, offset=1, limit=2000):
        lines = self.file(path).read_text(errors="replace").splitlines()
        start = max(int(offset), 1)
        part = lines[start - 1 : start - 1 + max(int(limit), 1)]
        text = "\n".join(f"{n}\t{line}" for n, line in enumerate(part, start))
        rest = len(lines) - (start - 1 + len(part))
        return text + (f"\n[{rest} more lines]" if rest > 0 else "")

    def do_search(self, pattern, path=None):
        try:
            regex = re.compile(pattern)
        except re.error as e:
            raise g1.ToolError(f"not a regular expression: {e}") from e
        found = self.files(self.path(path))
        if path in (None, "", "."):
            found = [p for p in found if p.relative_to(self.ws).parts[0] not in BESIDE]
        hits = [
            f"{p.relative_to(self.ws).as_posix()}:{n}: {line[:300]}"
            for p in found
            for n, line in enumerate(p.read_text(errors="replace").splitlines(), 1)
            if regex.search(line)
        ]
        return "\n".join(hits) or "no match"

    def do_edit_file(self, path, old, new, all=False):  # noqa: A002 - the tool's own argument name
        p = self.file(path, write=True)
        text = p.read_text()
        count = text.count(old) if old else 0
        if count == 0 or (count > 1 and not all):
            raise g1.ToolError(f"`old` is in {path} {count} times")
        p.write_text(text.replace(old, new))
        return f"replaced {count} in {path}"

    def do_write_file(self, path, content):
        if len(content.encode()) > g1.FILE_LIMIT:
            raise g1.ToolError(f"a file may have at most {g1.FILE_LIMIT} bytes")
        p = self.path(path, write=True)
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(content)
        return f"wrote {path}"

    def do_delete_file(self, path):
        p = self.file(path, write=True)
        p.unlink()
        while p.parent != self.ws and not any(p.parent.iterdir()):
            p = p.parent
            p.rmdir()
        return f"deleted {path}"

    # the toolchain

    def ran(self, tool, r):
        self.record({"tool": tool, "argv": r["argv"], "rc": r["rc"], "wall_s": r["wall_s"]})
        return f"exit status: {r['rc']}\n{r['out']}"

    def do_build(self):
        return self.ran("build", steps(self.lang, "build", self.ws, self.env))

    def do_check(self):
        return self.ran("check", steps(self.lang, "check", self.ws, self.env))

    def do_format(self):
        return self.ran("format", steps(self.lang, "format", self.ws, self.env))

    def do_test(self, filter=""):  # noqa: A002 - the tool's own argument name
        if filter.startswith("-"):
            raise g1.ToolError("a filter cannot start with `-`")
        flag = {"go": ["-run"], "blood": ["-k"], "moonbit": ["--filter"]}.get(self.lang, [])
        argv = COMMANDS[self.lang]["test"] + ([*flag, filter] if filter else [])
        return self.ran("test", execute(argv, self.ws, self.env))

    def do_agl_fix(self):
        return self.ran("agl_fix", execute(["agl", "fix"], self.ws, self.env))

    def do_agl_explain(self, code):
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9-]{0,79}", code):
            raise g1.ToolError("a diagnostic code is letters, digits and `-`")
        return self.ran("agl_explain", execute(["agl", "explain", code], self.ws, self.env))

    def do_agl_query(self, kind, name):
        if kind not in QUERIES or name.startswith("-"):
            raise g1.ToolError("no such query")
        return self.ran("agl_query", execute(["agl", "query", kind, name], self.ws, self.env))

    def own(self, tool, *argv):
        if argv[-1].startswith("-") and argv[-1] != "--fix":  # the last one is the model's
            raise g1.ToolError("a name cannot start with `-`")
        return self.ran(tool, execute(list(argv), self.ws, self.env))

    def do_blood_guide(self, topic):
        return self.own("blood_guide", "blood", "guide", topic)

    def do_blood_show(self, name, callers=False):
        return self.own("blood_show", "blood", "show", *(["--callers"] if callers else []), name)

    def do_blood_lint(self, fix=False):
        return self.own("blood_lint", "blood", "lint", *(["--fix"] if fix else []))

    def do_moon_explain(self, code):
        return self.own("moon_explain", "moon", "explain", "--diagnostic", code)

    def do_moon_ide(self, kind, query):
        if kind not in IDE:
            raise g1.ToolError("no such command")
        return self.own("moon_ide", "moon", "ide", kind, query)

    def built(self, tool):
        r = steps(self.lang, "build", self.ws, self.env)
        if r["rc"]:
            raise g1.ToolError("the build fails\n" + g1.clip(self.ran(tool, r)))
        return r

    def do_run_samples(self):
        r = self.built("run_samples")
        inputs = sorted(p for p in (self.ws / "sample").iterdir() if p.is_dir())
        if (self.ws / "failing").is_dir():
            inputs.append(self.ws / "failing")
        count, wrong, start = 0, [], time.monotonic()
        with tempfile.TemporaryDirectory(dir=self.env["TMPDIR"]) as scratch:
            for source in inputs:
                ran, found = check_input([str(self.ws / PROGRAM)], [], source, Path(scratch) / source.name)
                count, wrong = count + ran, wrong + found
        r = dict(r, rc=int(bool(wrong)), wall_s=round(r["wall_s"] + time.monotonic() - start, 3))
        r["out"] = "\n".join([*wrong, f"{count} commands, {len(wrong)} differences"])
        return self.ran("run_samples", r)

    def do_run_program(self, input, args):  # noqa: A002 - the tool's own argument name
        source = self.path(input)
        if not source.is_dir() or source == self.ws:
            raise g1.ToolError(f"no input directory {input}")
        if any(a.startswith("/") or ".." in Path(a).parts for a in args):
            raise g1.ToolError("an argument may not be a path outside the input: write {} for the directory")
        self.built("run_program")
        with tempfile.TemporaryDirectory(dir=self.env["TMPDIR"]) as scratch:
            root = Path(scratch) / "in"
            shutil.copytree(source, root, ignore=shutil.ignore_patterns("expected", "commands.txt", "out"))
            r = execute([str(self.ws / PROGRAM), *(str(root) if a == "{}" else a for a in args)], scratch, self.env)
            wrote = sorted(p for p in (root / "out").rglob("*") if p.is_file())
            r["out"] += "".join(f"--- {p.relative_to(root)}\n{p.read_text(errors='replace')}" for p in wrote)
            r["out"] = r["out"].replace(str(root), "{}")
        return self.ran("run_program", dict(r, argv=["tariff", *args]))


# --- the models ------------------------------------------------------------------


class ClaudeCode(ClaudeCodeModel):
    """G1's isolated `claude -p`, with this file as its tool server."""

    def __init__(self, model, effort):
        super().__init__(model, effort, tool_calls=CALLS_PER_ROUND, timeout=TURN_TIMEOUT)

    def open(self, *, system, ws, lang, env, root):
        path = os.environ.get("PATH", "")
        super().start(system=system, ws=ws, lang=lang, env=argparse.Namespace(agl="agl", root=root), seed=0,
                      tools=[t["name"] for t in tools(lang)])  # fmt: skip
        args = ["-I", str(HERE / "loop.py"), "serve", "--lang", lang, "--ws", str(ws), "--log", str(self.log)]
        # `env -i`: the server, and so the code a model writes, does not get the CLI's login.
        command = ["-i", *(f"{k}={v}" for k, v in env.items()), sys.executable, *args]
        self.mcp = json.dumps({"mcpServers": {SERVER: {"type": "stdio", "command": shutil.which("env", path=path), "args": command}}})


class Stub:
    """No model. `stub:none` changes nothing; `stub:reference` takes a bug back out. Both use the tool server."""

    def __init__(self, kind, task, lang):
        self.fix = original(lang) if kind == "stub:reference" and (task / "bug").exists() else {}

    def describe(self):
        return {"kind": "stub"}

    def open(self, *, system, ws, lang, env, root):
        log = tempfile.TemporaryFile("w+", dir=root)
        self.server = Server(lang, ws, env, log, CALLS_PER_ROUND)

    def turn(self, text):
        calls = [("list_files", {}), ("search", {"pattern": "tariff"}), ("run_program", {"input": "sample/one", "args": ["check", "{}"]})]
        calls += [("write_file", {"path": p, "content": c}) for p, c in self.fix.items() if (self.server.ws / p).read_text() != c]
        calls += [("format", {}), ("check", {}), ("test", {}), ("run_samples", {})]
        said = [self.server.call({"name": n, "arguments": a})[0] for n, a in calls]
        return {"messages": [{"role": "assistant", "content": [{"type": "text", "text": t} for t in said]}], "invocations": [],
                "usage": {}, "stop_reason": "end_turn", "requests": 1, "tool_calls": len(calls)}  # fmt: skip

    def close(self):
        self.server.log.close()


# --- one run -----------------------------------------------------------------------


def program_files(root):
    """The program's own text files, by path."""
    out = {}
    for p in sorted(Path(root).rglob("*")):
        rel = p.relative_to(root)
        if p.is_file() and rel.parts[0] not in (*BESIDE, *BUILT) and p.name not in ("README.md", ".gitignore", "tariff", "pkg.generated.mbti"):
            out[rel.as_posix()] = p.read_text(errors="replace")
    return out


def home(lang):
    """Where a language's version of the program is."""
    return G3 / lang if (G3 / lang).is_dir() else RIVALS / lang / "program"


def original(lang):
    return program_files(home(lang))


def workspace(task, lang, root):
    ws = Path(tempfile.mkdtemp(prefix="ws-", dir=root)).resolve()
    shutil.copytree(home(lang), ws, ignore=LEFT_OUT, dirs_exist_ok=True)
    bug = task / "bug" / f"{lang}.patch"
    if bug.exists():
        subprocess.run(["patch", "-s", "-p1", "-i", str(bug)], cwd=ws, check=True)
        for left in ws.rglob("*.orig"):
            left.unlink()
    for name in ("SPEC.md", "check.py"):
        shutil.copy2(REFERENCE / name, ws / name)
    shutil.copytree(REFERENCE / "sample", ws / "sample")
    shutil.copy2(task / "prompt.md", ws / "prompt.md")
    if (task / "given/failing").exists():
        shutil.copytree(task / "given/failing", ws / "failing")
    (ws / "target").mkdir()
    return ws


def changed(before, after, root):
    """Lines added and removed, in all and outside test code, and the patch."""
    with tempfile.TemporaryDirectory(dir=root) as scratch:
        for side, files in (("a", before), ("b", after)):
            for path, text in files.items():
                (Path(scratch) / side / path).parent.mkdir(parents=True, exist_ok=True)
                (Path(scratch) / side / path).write_text(text)
        diff = ["git", "-c", "core.quotepath=off", "diff", "--no-index", "--no-color"]

        def git(*more):
            return subprocess.run([*diff, *more, "a", "b"], cwd=scratch, capture_output=True, text=True).stdout

        # A moved file counts by its edits, not as a file removed and one added.
        files, exact, patch = git("--name-only", "-M"), git("-U0", "-M", "--no-prefix"), git("-M")
    lines = testcode.count(exact, before, after) | {"files": len(files.splitlines())}
    return lines, patch


def score(task, lang, ws, env, root):
    """tasks.py's verdict, on a fresh copy that the model never sees."""
    with tempfile.TemporaryDirectory(prefix="score-", dir=root) as scratch:
        tree = Path(scratch) / "tree"
        # Only at the top: a module may be called `sample`.
        shutil.copytree(ws, tree, ignore=lambda at, names: {*BESIDE, *BUILT} & set(names) if Path(at) == Path(ws) else ())
        (tree / "target").mkdir()
        built = steps(lang, "build", tree, env)
        if built["rc"]:
            return {"passed": False, "why": "the build fails", "tail": built["out"][-3000:]}
        r = execute([sys.executable, str(G3 / "tasks/tasks.py"), "--set", str(task.parent), "score", task.name,
                     "--lang", lang, "--tree", str(tree), "--", str(tree / PROGRAM)], tree, env, 600)  # fmt: skip
    last = r["out"].strip().splitlines()[-1:] or [""]
    return {"passed": r["rc"] == 0, "why": last[0], "tail": r["out"][-3000:]}


def run_one(task, lang, model, env, root, guide):
    ws = workspace(task, lang, root)
    before = program_files(ws)
    for kind in ("build", "check", "test"):  # warm caches, as in a checkout in use; also shows that the start is sound
        r = steps(lang, kind, ws, env)
        if r["rc"]:
            raise SystemExit(f"{task.name} {lang}: the start does not {kind}\n{r['out'][-2000:]}")
    system = SYSTEM.format(language=LANGUAGE_TEXT[lang], rounds=MAX_ROUNDS)
    if lang not in ("go", "rust"):
        guide = guide if lang == "agl" else (RIVALS / lang / "guide.md").read_text()
        system += f"\n<{lang}-guide>\n{guide}\n</{lang}-guide>\n"
    text = BEFORE_PROMPT + (ws / "prompt.md").read_text()
    messages, invocations, rounds, usage = [{"role": "user", "content": text}], [], [], {}
    stop, error, started = "round_limit", None, time.monotonic()
    model.open(system=system, ws=ws, lang=lang, env=env, root=root)
    try:
        for number in range(1, MAX_ROUNDS + 1):
            out = model.turn(text)
            messages += out["messages"]
            invocations += [dict(i, round=number) for i in out["invocations"]]
            for k, v in out["usage"].items():
                usage[k] = usage.get(k, 0) + v
            rounds.append({"tool_calls": out["tool_calls"], "requests": out["requests"], "stop_reason": out["stop_reason"]})
            if out["stop_reason"] == "refusal":
                stop = "refusal"
                break
            ran = {}
            for kind in ("build", "check", "test"):
                ran[kind] = steps(lang, kind, ws, env)
            rounds[-1] |= {kind: r["rc"] for kind, r in ran.items()}
            if not any(r["rc"] for r in ran.values()):
                stop = "green"
                break
            text = f"Round {number} of {MAX_ROUNDS}.\n\n" + "\n".join(
                f"$ {' '.join(r['argv'])}\nexit status: {r['rc']}\n{g1.clip(r['out']) if r['rc'] else ''}" for r in ran.values()
            )
            messages.append({"role": "user", "content": text})
    except ModelError as e:
        stop, error = "model_error", str(e)
    finally:
        model.close()
    wall = round(time.monotonic() - started, 1)
    verdict = score(task, lang, ws, env, root)
    lines, patch = changed(before, program_files(ws), root)
    shutil.rmtree(ws, ignore_errors=True)
    return {
        "task": task.name, "lang": lang, "model": model.describe(), "success": verdict["passed"] and stop == "green",
        "stop": stop, "error": error, "score": verdict, "wall_s": wall, "usage": usage, "lines": lines, "rounds": rounds,
        "invocations": invocations, "patch": patch, "system": system, "messages": messages,
    }  # fmt: skip


# --- the summary ---------------------------------------------------------------------


def tokens(rec):
    """Every token the run was billed for, cached input included: the gate plan's total tokens."""
    keys = ("input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens")
    return sum(rec["usage"].get(k, 0) for k in keys)


MEASURES = {
    "Cost, USD": lambda r: r["usage"].get("cost_usd", 0),
    "Tokens, thousands": lambda r: tokens(r) / 1000,
    "Output tokens, thousands": lambda r: r["usage"].get("output_tokens", 0) / 1000,
    "Wall time, s": lambda r: r["wall_s"],
    "Tool calls": lambda r: sum(x["tool_calls"] for x in r["rounds"]),
    # The gate judges the first; test lines stand beside it (the owner's ruling, LG-1 in docs/decisions.md).
    "Lines changed": lambda r: r["lines"]["added_code"] + r["lines"]["removed_code"],
    "Lines of tests changed": lambda r: r["lines"]["added"] + r["lines"]["removed"] - MEASURES["Lines changed"](r),
}


def summary(records):
    out = ["# G3 runs", ""]
    records = [r for r in records if r["stop"] != "model_error"]
    for model in sorted({r["model_id"] for r in records}):
        mine = [r for r in records if r["model_id"] == model]
        langs = [x for x in LANGUAGES if any(r["lang"] == x for r in mine)]
        by = {(r["task"], r["run"], r["lang"]): r for r in mine}
        # Only a task and run that every language finished is compared.
        whole = sorted({k[:2] for k in by if all((*k[:2], x) in by for x in langs)})
        out += [f"## {model}", "", f"{len(whole)} task runs that each language finished.", ""]
        out += ["| Measure | " + " | ".join(langs) + " | agl / go |", "| --- |" + " --- |" * (len(langs) + 1)]
        passed = {x: sum(by[(*k, x)]["success"] for k in whole) for x in langs}
        out.append("| Passed | " + " | ".join(f"{passed[x]} of {len(whole)}" for x in langs) + " | |")
        for name, of in MEASURES.items():
            kind = statistics.median if name.startswith("Lines") else statistics.fmean
            value = {x: kind([of(by[(*k, x)]) for k in whole]) if whole else 0 for x in langs}
            ratio = f"{value['agl'] / value['go']:.2f}" if value.get("go") and "agl" in value else ""
            label = name + (", median" if name.startswith("Lines") else ", mean")
            out.append(f"| {label} | " + " | ".join(f"{value[x]:.2f}" for x in langs) + f" | {ratio} |")
        out += ["", "| Task | Run | Language | Result | Cost | Tokens k | Wall s | Calls | Lines | Test lines | Why |", "| --- |" + " --- |" * 10]
        for (task, run, lang), r in sorted(by.items()):
            names = ("Cost, USD", "Tokens, thousands", "Wall time, s", "Tool calls", "Lines changed", "Lines of tests changed")
            shown = [MEASURES[m](r) for m in names]
            out.append(f"| {task} | {run} | {lang} | {'pass' if r['success'] else 'fail'}, {r['stop']} | {shown[0]:.2f} | "
                       + " | ".join(f"{v:.0f}" for v in shown[1:]) + f" | {r['score']['why']} |")  # fmt: skip
        out.append("")
    return "\n".join(out)


def load(out):
    return [json.loads(p.read_text()) for p in sorted(out.glob("*--*.json"))]


# --- the command line ------------------------------------------------------------------


def run(a):
    agl = Path(a.agl).resolve()
    if not agl.exists():
        raise SystemExit(f"no agl at {agl}: run `cargo build --release -p agl`")
    found = sorted(p.parent for p in a.set.resolve().glob("*/prompt.md"))
    tasks = [t for t in found if any(t.name.startswith(x) for x in a.tasks)]
    langs = a.lang.split(",")
    if not tasks or not set(langs) <= set(LANGUAGES):
        raise SystemExit("no such task or language")
    root = Path(tempfile.mkdtemp(prefix="g3-harness-")).resolve()
    env = toolchain_env(agl, root)
    guide = execute(["agl", "guide"], root, env)["out"]
    out = (a.out or bench.runs_dir() / f"{datetime.datetime.now():%Y%m%d-%H%M%S}-g3").resolve()
    out.mkdir(parents=True, exist_ok=True)
    commit = execute(["git", "rev-parse", "HEAD"], REPO, env)["out"].strip()
    lock, spent, halted = threading.Lock(), [sum(r["usage"].get("cost_usd", 0) for r in load(out))], []

    def one(job):
        model_id, task, number, lang = job
        path = out / f"{model_id.replace(':', '-')}--{task.name}--{lang}--{number}.json"
        if path.exists() and json.loads(path.read_text())["stop"] != "model_error":
            return
        with lock:
            if halted or spent[0] >= a.budget:
                return
        model = Stub(model_id, task, lang) if model_id.startswith("stub:") else ClaudeCode(model_id, a.effort)
        rec = {"model_id": model_id, "run": number, "commit": commit, "effort": a.effort, "at_once": a.jobs}
        rec |= {"guide_bytes": len(guide.encode()), "date": f"{datetime.datetime.now():%Y-%m-%d}"}
        rec |= run_one(task, lang, model, env, root, guide)
        with lock:
            path.write_text(json.dumps(rec, indent=1))
            spent[0] += rec["usage"].get("cost_usd", 0)
            if rec["stop"] == "model_error":  # a limit or a lost login would fail every later run too
                halted.append(rec["error"])
            print(f"{path.stem}: {'pass' if rec['success'] else 'fail'}, {rec['stop']}, {rec['wall_s']:.0f} s, "
                  f"spent {spent[0]:.2f} USD {rec['error'] or rec['score']['why']}", flush=True)  # fmt: skip

    # The languages of a task come next to each other, so that they meet the same model on the same day.
    jobs = [(m, t, n, x) for n in range(a.runs) for t in tasks for m in a.model.split(",") for x in langs]
    with concurrent.futures.ThreadPoolExecutor(a.jobs) as pool:
        list(pool.map(one, jobs))
    shutil.rmtree(root, ignore_errors=True)
    text = summary(load(out))
    (out / "summary.md").write_text(text)
    print(text)
    print(f"results: {out}")
    if spent[0] >= a.budget:
        print(f"stopped at the budget of {a.budget} USD: the runs left are not started")
    if halted:
        print(f"stopped on a model error: {halted[0]}")
    return 1 if halted else 0


def main():
    ap = argparse.ArgumentParser(usage=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("run")
    p.add_argument("tasks", nargs="+")
    p.add_argument("--set", type=Path, default=G3 / "tasks", help="the directory of the tasks")
    p.add_argument("--lang", default="agl,go,rust")
    p.add_argument("--runs", type=int, default=1)
    p.add_argument("--model", default="claude-opus-5-6")
    p.add_argument("--effort", default="high")
    p.add_argument("--jobs", type=int, default=1, help="runs at once; wall times are only fair at the same number")
    p.add_argument("--budget", type=float, default=50, help="start no run once the runs in DIR cost this many USD")
    p.add_argument("--agl", default=REPO / "target/release/agl")
    p.add_argument("--out", type=Path)
    p = sub.add_parser("summary")
    p.add_argument("dir", type=Path)
    p = sub.add_parser("serve")
    p.add_argument("--lang", choices=LANGUAGES, required=True)
    p.add_argument("--ws", required=True)
    p.add_argument("--log", required=True)
    a = ap.parse_args()
    if a.cmd == "run":
        return run(a)
    if a.cmd == "summary":
        print(summary(load(a.dir)))
        return 0
    with open(a.log, "a") as log:
        Server(a.lang, a.ws, dict(os.environ), log, CALLS_PER_ROUND).serve(sys.stdin, sys.stdout)
    return 0


if __name__ == "__main__":
    sys.exit(main())
