"""Models the G1 harness can drive.

A model answers one request: given the system prompt, the conversation so
far and the tool definitions, it returns one assistant response as a dict:

    {"content": [block, ...], "stop_reason": str, "model": str, "usage": dict}

Blocks are plain dicts in the Messages API shape (`text`, `tool_use`,
`thinking`, ...). The harness appends `content` to the conversation unchanged,
which the API needs for thinking blocks.

- `ClaudeModel` calls the Messages API. The `anthropic` package is imported
  only when one is built, so the stub path needs nothing but the standard
  library. The key comes from the environment (ANTHROPIC_API_KEY or an
  `ant auth login` profile); the harness never reads or records it.
- `ClaudeCodeModel` drives the local Claude Code CLI headless (`claude -p`) on the
  user's Claude Code login. It runs its own tool loop, so it answers a whole round
  at a time (`agentic`): the harness's tools are served to it by tools_mcp.py,
  and every other tool, setting, plugin, skill, hook and MCP server is cut off
  (`ISOLATION_FLAGS`, `cli_env`, `check_init`).
- `ReplayModel` returns canned responses in order and ignores its input. It is
  the stub for tests and CI, and it replays a recorded run (`from_record`).
"""

import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import uuid
from pathlib import Path

DEFAULT_MODEL = "claude-opus-5-5"


class ModelError(Exception):
    """The model could not answer (API failure, refusal handled elsewhere)."""


class ClaudeModel:
    def __init__(self, model=DEFAULT_MODEL, effort="high", max_tokens=64000, fallbacks=None):
        try:
            import anthropic  # noqa: PLC0415 - lazy on purpose, see module doc
        except ImportError as e:
            raise ModelError(
                "the anthropic package is not installed: run the harness with "
                "`uv run --with anthropic python3 g1/harness/harness.py ...`"
            ) from e
        self._anthropic = anthropic
        self.client = anthropic.Anthropic()
        self.model = model
        self.effort = effort
        self.max_tokens = max_tokens
        self.fallbacks = fallbacks

    def describe(self):
        return {
            "kind": "claude",
            "id": self.model,
            "effort": self.effort,
            "max_tokens": self.max_tokens,
            "thinking": "adaptive (default; not configurable on this model)",
            "fallbacks": self.fallbacks,
            "api_seed": None,
            "sdk_version": getattr(self._anthropic, "__version__", None),
        }

    def respond(self, system, messages, tools):
        params = dict(
            model=self.model,
            max_tokens=self.max_tokens,
            # The guide is a large, fixed system prompt: cache the growing
            # prefix (tools, system, earlier turns) on every request.
            cache_control={"type": "ephemeral"},
            system=system,
            tools=tools,
            messages=messages,
            output_config={"effort": self.effort},
        )
        try:
            if self.fallbacks:
                stream = self.client.beta.messages.stream(
                    betas=["server-side-fallback-2026-07-01"],
                    fallbacks=self.fallbacks,
                    **params,
                )
            else:
                stream = self.client.messages.stream(**params)
            with stream as s:
                msg = s.get_final_message()
        except self._anthropic.APIStatusError as e:
            raise ModelError(f"API error {e.status_code}: {e.message}") from e
        except self._anthropic.APIConnectionError as e:
            raise ModelError(f"API connection error: {e}") from e
        return {
            "content": [b.model_dump(mode="json", exclude_none=True) for b in msg.content],
            "stop_reason": msg.stop_reason,
            "model": msg.model,
            "usage": msg.usage.model_dump(mode="json", exclude_none=True),
        }


# --- Claude Code (`claude -p`) ---------------------------------------------------

TOOLS_MCP = Path(__file__).resolve().parent / "tools_mcp.py"
SERVER = "g1"  # the MCP server name: the model's tools are mcp__g1__<harness tool>

# Every call carries these. What each one cuts off is checked on every round by `check_init`.
ISOLATION_FLAGS = [
    "--tools", "",  # no built-in tool: no Bash, Read, Write, Edit, WebFetch, WebSearch, Agent, ...
    "--strict-mcp-config",  # only the servers of --mcp-config (the harness's), none of the user's
    "--allowedTools", f"mcp__{SERVER}",  # the harness's tools run without a prompt
    "--permission-mode", "dontAsk",  # anything not allowed is denied, never asked
    "--permission-prompts", "none",
    "--setting-sources", "",  # no user, project or local settings: no hooks, plugins, permissions, env
    "--disable-slash-commands",  # no skills, no commands
    "--restricted",  # user/project/local settings ignored again, no code-running tools
    "--no-chrome",
]

# Set in the CLI's environment: a second lock on what the flags already cut off (CLAUDE.md files,
# memory, skills, web fetch), no context attachments, no update check or background traffic.
CLI_ENV_FLAGS = {
    "CLAUDE_CODE_DISABLE_CLAUDE_MDS": "1",
    "CLAUDE_CODE_DISABLE_AUTO_MEMORY": "1",
    "CLAUDE_CODE_DISABLE_ORG_MEMORY": "1",
    "CLAUDE_CODE_DISABLE_ATTACHMENTS": "1",
    "CLAUDE_CODE_DISABLE_BUNDLED_SKILLS": "1",
    "CLAUDE_CODE_DISABLE_WEB_FETCH": "1",
    "CLAUDE_CODE_DISABLE_ADVISOR_TOOL": "1",
    "CLAUDE_CODE_DISABLE_WORKFLOWS": "1",
    "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS": "1",
    "CLAUDE_CODE_DISABLE_GIT_INSTRUCTIONS": "1",
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
    "DISABLE_AUTOUPDATER": "1",
}

TOKEN_VAR = "CLAUDE_CODE_OAUTH_TOKEN"  # from `claude setup-token`; passed by name, never recorded


def cli_env(environ, scratch):
    """The CLI's whole environment, and how it authenticates.

    With CLAUDE_CODE_OAUTH_TOKEN set, the CLI gets a fresh HOME and config directory under
    `scratch`: nothing of the user's ~/.claude exists for it. Without it, the CLI needs the
    user's HOME (and USER, LOGNAME for the keychain) to find its login, and is isolated by the
    flags alone. Nothing else of the caller's environment passes: no API key, no other secret.
    """
    scratch = Path(scratch)
    tmp = scratch / "tmp"
    tmp.mkdir(parents=True, exist_ok=True)
    env = {"PATH": environ.get("PATH", "/usr/bin:/bin"), "LANG": "C.UTF-8", "TMPDIR": str(tmp), **CLI_ENV_FLAGS}
    if environ.get(TOKEN_VAR):
        home = scratch / "home"
        (home / ".claude").mkdir(parents=True, exist_ok=True)
        env.update({TOKEN_VAR: environ[TOKEN_VAR], "HOME": str(home), "CLAUDE_CONFIG_DIR": str(home / ".claude")})
        return env, "oauth-token: fresh HOME and config directory"
    for k in ("HOME", "USER", "LOGNAME"):
        if environ.get(k):
            env[k] = environ[k]
    return env, "keychain login: user HOME, isolated by flags"


def cli_argv(cli, model, effort, system_file, mcp, session, resume, max_turns):
    """The `claude -p` command for one round. The round's text goes on stdin, not in argv."""
    return [
        cli, "-p",
        "--output-format", "stream-json", "--verbose",
        "--model", model,
        "--effort", effort,
        "--system-prompt-file", str(system_file),
        "--mcp-config", mcp,
        *ISOLATION_FLAGS,
        "--max-turns", str(max_turns),
        *(["--resume", session] if resume else ["--session-id", session]),
    ]  # fmt: skip


INIT_KEYS = (
    "claude_code_version", "model", "permissionMode", "apiKeySource", "tools", "mcp_servers",
    "slash_commands", "skills", "agents", "plugins", "output_style", "memory_paths", "cwd",
    "additional_directories",
)  # fmt: skip


# Built-in plugins the CLI loads whatever the settings say; any other plugin fails the round, and so
# does one of these names from anywhere but the CLI itself. No flag turns them off. After adding one,
# run isolation_probe.py: it shows whether anything new reaches the model.
BUILTIN_PLUGINS = {
    "cc-plugin-agents-md", "cc-plugin-privacy", "cc-plugin-plugin-authoring", "cc-plugin-telemetry",
    "cc-plugin-flag", "cc-plugin-flag-gate", "cc-plugin-verbs",  # seen in 2.1.352
}  # fmt: skip

# Files the CLI would read as instructions if they were in the workspace or above it.
INSTRUCTION_FILES = ("CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude")


def instruction_files(ws, home):
    """Instruction files in the workspace or any directory above it (the user's ~/.claude aside)."""
    ws = Path(ws).resolve()
    found = []
    for d in (ws, *ws.parents):
        for name in INSTRUCTION_FILES:
            f = d / name
            if f.exists() and not (name == ".claude" and home and d == Path(home).resolve()):
                found.append(str(f))
    return found


def check_init(init, tools, cwd):
    """What the CLI says it loaded, against what the harness allows. Returns the problems."""
    bad = []
    want = sorted(f"mcp__{SERVER}__{t}" for t in tools)
    if sorted(init.get("tools") or []) != want:
        bad.append(f"tools {init.get('tools')}, not exactly {want}")
    servers = [(s.get("name"), s.get("status")) for s in init.get("mcp_servers") or []]
    if servers != [(SERVER, "connected")]:
        bad.append(f"MCP servers {servers}, not only {SERVER} connected")
    for k in ("slash_commands", "skills"):
        if init.get(k):
            bad.append(f"{k}: {init[k]}")
    loaded = init.get("plugins") or []
    plugins = [p.get("name") for p in loaded if p.get("name") not in BUILTIN_PLUGINS or p.get("path", "builtin") != "builtin"]
    if plugins:
        bad.append(f"plugins: {plugins}")
    if init.get("memory_paths"):
        bad.append(f"memory: {init['memory_paths']}")
    if init.get("additional_directories"):
        bad.append(f"additional directories: {init['additional_directories']}")
    if init.get("output_style") not in (None, "default"):
        bad.append(f"output style: {init['output_style']}")
    if init.get("permissionMode") != "dontAsk":
        bad.append(f"permission mode {init.get('permissionMode')}")
    if not init.get("cwd") or Path(init["cwd"]).resolve() != Path(cwd).resolve():
        bad.append(f"cwd {init.get('cwd')}, not the workspace")
    return bad


def parse_stream(lines):
    """The stream-json output of one `claude -p` call.

    Returns the init event, the conversation it added (assistant messages, merged when the CLI
    splits one response into several events, and user messages holding tool results, merged the
    same way), one `served` entry per assistant message, the result event (None if there was
    none), and the subtypes of any other system events (a compaction, say).
    """
    init, result, messages, served, by_id, other = None, None, [], [], {}, []
    for line in lines:
        try:
            ev = json.loads(line)
        except ValueError:
            continue
        if not isinstance(ev, dict):
            continue
        kind = ev.get("type")
        if kind == "system":
            if ev.get("subtype") == "init":
                init = {k: ev.get(k) for k in INIT_KEYS}
            else:
                other.append(ev.get("subtype"))
        elif kind == "assistant":
            m = ev.get("message") or {}
            mid = m.get("id")
            if mid and mid in by_id:  # the CLI sends one response as several events
                i, j = by_id[mid]
                messages[i]["content"].extend(m.get("content") or [])
                served[j]["stop_reason"] = m.get("stop_reason") or served[j]["stop_reason"]
                continue
            by_id[mid] = (len(messages), len(served))
            messages.append({"role": "assistant", "content": list(m.get("content") or [])})
            served.append({"stop_reason": m.get("stop_reason"), "model": m.get("model")})
        elif kind == "user":
            content = (ev.get("message") or {}).get("content")
            content = content if isinstance(content, list) else [content]
            if messages and messages[-1]["role"] == "user":  # one event per tool result
                messages[-1]["content"].extend(content)
            else:
                messages.append({"role": "user", "content": content})
        elif kind == "result":
            result = ev
    # The CLI streams without stop reasons: name them as the API would.
    for (i, j) in by_id.values():
        if not served[j]["stop_reason"] and any(b.get("type") == "tool_use" for b in messages[i]["content"]):
            served[j]["stop_reason"] = "tool_use"
    if served and result and not served[-1]["stop_reason"]:
        served[-1]["stop_reason"] = result.get("stop_reason")
    return init, messages, served, result, other


def is_subsequence(xs, ys):
    it = iter(ys)
    return all(x in it for x in xs)


class ClaudeCodeModel:
    """One task's conversation through `claude -p`: one CLI call per round, resumed by session id."""

    agentic = True

    def __init__(self, model=DEFAULT_MODEL, effort="high", tool_calls=40, cli="claude", timeout=1800):
        path = shutil.which(cli)
        if not path:
            raise ModelError(f"no `{cli}` on PATH: install Claude Code, or use the API backend")
        self.cli, self.model, self.effort, self.timeout = path, model, effort, timeout
        self.tool_calls = tool_calls
        self.max_turns = tool_calls + 2  # a backstop: tools_mcp.py enforces the call limit
        try:
            v = subprocess.run([path, "--version"], capture_output=True, text=True, timeout=60)
            self.version = v.stdout.strip() or None
        except (OSError, subprocess.SubprocessError):
            self.version = None
        self.auth = None
        self.init = None
        self.events = {}  # subtype -> count of other system events (compaction, thinking, ...)

    def describe(self):
        return {
            "kind": "claude-code",
            "backend": "claude-code",
            "id": self.model,
            "effort": self.effort,
            "cli_version": self.version,
            "auth": self.auth,
            "flags": ["-p", "--output-format", "stream-json", "--verbose", "--model", self.model,
                      "--effort", self.effort, "--system-prompt-file", "<harness system prompt>",
                      "--mcp-config", f"<inline: {SERVER} = tools_mcp.py>", *ISOLATION_FLAGS,
                      "--max-turns", str(self.max_turns), "--session-id|--resume", "<per task>"],
            "env_flags": CLI_ENV_FLAGS,
            "tool_calls_per_round": self.tool_calls,
            "init": self.init,
            "other_events": self.events,
            "note": "Claude Code's tool loop, tool wrapping and the context the CLI adds are the same "
            "for AGL and Go; numbers are not comparable with API-backend runs",
        }  # fmt: skip

    def start(self, *, system, ws, lang, env, seed, tools):
        """`tools`: the harness's tool names for `lang`, which must be exactly what the CLI loads."""
        self.ws = Path(ws)
        self.tools = [t for t in tools]
        found = instruction_files(self.ws, os.environ.get("HOME"))
        if found:
            raise ModelError(f"instruction files above the workspace would reach the CLI: {found}")
        # The control files live outside the scratch root, where model-run code has no fixed path to them.
        self.dir = Path(tempfile.mkdtemp(prefix="g1-cc-"))
        os.chmod(self.dir, 0o700)
        self.system_file = self.dir / "system.txt"
        self.system_file.write_text(system)
        self.log = self.dir / "tools.jsonl"
        self.log.touch()
        server = [str(TOOLS_MCP), "--lang", lang, "--ws", str(self.ws), "--agl", env.agl, "--root", str(env.root),
                  "--seed", str(seed), "--log", str(self.log), "--limit", str(self.tool_calls)]  # fmt: skip
        # Inline, so there is no config file to rewrite between rounds.
        self.mcp = json.dumps({"mcpServers": {SERVER: {"type": "stdio", "command": sys.executable, "args": ["-I", *server]}}})
        self.env, self.auth = cli_env(os.environ, self.dir)
        self.env["DISABLE_AUTO_COMPACT"] = "1"
        self.session = str(uuid.uuid4())
        self.rounds = 0
        self.cost = 0.0

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)

    def run_cli(self, argv, text):
        """Run one call in its own process group, so a timeout also stops the tool server and its children."""
        try:
            p = subprocess.Popen(argv, cwd=self.ws, env=self.env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                 stderr=subprocess.PIPE, text=True, errors="replace", start_new_session=True)  # fmt: skip
        except OSError as e:
            raise ModelError(f"claude -p could not start: {e}") from e
        try:
            out, err = p.communicate(text, timeout=self.timeout)
        except subprocess.TimeoutExpired as e:
            os.killpg(p.pid, signal.SIGKILL)
            p.communicate()
            raise ModelError(f"claude -p did not finish in {self.timeout} s") from e
        try:
            os.killpg(p.pid, signal.SIGKILL)  # anything the call left running
        except OSError:
            pass
        return p.returncode, out, err

    def turn(self, text):
        found = instruction_files(self.ws, os.environ.get("HOME"))
        if found:
            raise ModelError(f"instruction files in the workspace would reach the CLI: {found}")
        argv = cli_argv(self.cli, self.model, self.effort, self.system_file, self.mcp, self.session,
                        self.rounds > 0, self.max_turns)  # fmt: skip
        self.rounds += 1
        seen = self.log.stat().st_size
        rc, out, err = self.run_cli(argv, text)
        init, messages, served, result, other = parse_stream(out.splitlines())
        for e in other:
            self.events[e] = self.events.get(e, 0) + 1
        if init is None:
            self.init = None
            raise ModelError(f"claude -p (exit {rc}) sent no init event: isolation not checked. {err.strip()[-300:]}")
        self.init = init
        bad = check_init(init, self.tools, self.ws)
        if bad:
            raise ModelError("isolation check failed: " + "; ".join(bad))
        if result is None:
            raise ModelError(f"claude -p exited {rc} with no result: {err.strip()[-500:]}")
        stop = result.get("stop_reason")
        if result.get("subtype") == "error_max_turns":
            stop = "max_turns"
        elif result.get("is_error"):
            raise ModelError(f"claude -p: {result.get('subtype')}: {str(result.get('result'))[:500]}")
        with self.log.open() as f:
            f.seek(seen)
            invocations = [json.loads(line) for line in f if line.strip()]
        uses = [b for m in messages if m["role"] == "assistant" for b in m["content"] if b.get("type") == "tool_use"]
        called = [b.get("name", "").removeprefix(f"mcp__{SERVER}__") for b in uses]
        if not is_subsequence([i.get("tool") for i in invocations], called):
            raise ModelError("the tool server's log does not match the tool calls in the transcript")
        usage = {k: v for k, v in (result.get("usage") or {}).items() if isinstance(v, int) and not isinstance(v, bool)}
        total = result.get("total_cost_usd")
        if isinstance(total, (int, float)) and not isinstance(total, bool):
            # Tokens are the call's own; the cost is the session's running total (seen on --resume).
            usage["cost_usd"] = round(float(total) - self.cost, 6)
            self.cost = float(total)
        return {
            "messages": messages,
            "served": served,
            "invocations": invocations,
            "usage": usage,
            "stop_reason": stop,
            "requests": sum(m["role"] == "assistant" for m in messages),
            "tool_calls": len(uses),
            "permission_denials": result.get("permission_denials") or [],
        }


class ReplayModel:
    """Returns `responses` in order. Runs out → ModelError."""

    def __init__(self, responses, model_id="replay"):
        self.responses = list(responses)
        self.model_id = model_id
        self.calls = 0

    def describe(self):
        return {"kind": "replay", "id": self.model_id, "responses": len(self.responses)}

    def respond(self, system, messages, tools):
        if self.calls >= len(self.responses):
            raise ModelError("replay model has no response left")
        r = self.responses[self.calls]
        self.calls += 1
        return {
            "content": json.loads(json.dumps(r["content"])),
            "stop_reason": r.get("stop_reason", "end_turn"),
            "model": self.model_id,
            "usage": {},
        }

    @classmethod
    def from_record(cls, record):
        """Replay the model side of a recorded run (one JSON file of `harness.py run`)."""
        responses = [
            {"content": m["content"], "stop_reason": m.get("stop_reason", "end_turn")}
            for m in record["transcript"]["messages"]
            if m["role"] == "assistant"
        ]
        return cls(responses, model_id=f"replay:{record['model']['id']}")


# Helpers to script a stub model.

_ids = iter(range(1, 1 << 30))


def tool_use(name, **inp):
    return {"type": "tool_use", "id": f"toolu_stub_{next(_ids)}", "name": name, "input": inp}


def turn(*calls, text="Done."):
    """One round of a scripted model: a response calling `calls`, then one ending the turn."""
    out = []
    if calls:
        out.append({"content": list(calls), "stop_reason": "tool_use"})
    out.append({"content": [{"type": "text", "text": text}], "stop_reason": "end_turn"})
    return out


def write_files(files):
    return [tool_use("write_file", path=p, content=c) for p, c in files.items()]
