"""The claude-code backend without the CLI: command, environment, stream parsing, the init check,
the tool server, and the round loop with a stand-in for `claude -p`. Runs in CI."""

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
import models  # noqa: E402
from test_harness import TASK, find_agl  # noqa: E402

HERE = Path(__file__).resolve().parent

TOOLS = ["write_file", "agl_check"]
CWD = "/ws"
GOOD_INIT = {
    "tools": ["mcp__g1__write_file", "mcp__g1__agl_check"],
    "mcp_servers": [{"name": "g1", "status": "connected"}],
    "permissionMode": "dontAsk",
    "cwd": CWD,
    "slash_commands": [],
    "skills": [],
    "plugins": [{"name": "cc-plugin-privacy", "path": "builtin", "source": "cc-plugin-privacy@builtin"}],
    "output_style": "default",
    "memory_paths": None,
}


class CommandTest(unittest.TestCase):
    def argv(self, resume):
        return models.cli_argv("claude", "m", "high", "/s/system.txt", '{"mcpServers": {}}', "sid", resume, 42)

    def test_every_call_carries_the_isolation_flags(self):
        for resume in (False, True):
            argv = self.argv(resume)
            joined = " ".join(argv)
            self.assertIn(" ".join(models.ISOLATION_FLAGS), joined)
            i = argv.index("--tools")
            self.assertEqual(argv[i + 1], "")
            self.assertEqual(argv[argv.index("--setting-sources") + 1], "")
            self.assertEqual(argv[argv.index("--allowedTools") + 1], "mcp__g1")
            self.assertEqual(argv[argv.index("--permission-mode") + 1], "dontAsk")
            self.assertEqual(argv[argv.index("--system-prompt-file") + 1], "/s/system.txt")
            self.assertEqual(argv[argv.index("--max-turns") + 1], "42")
            for f in ("--strict-mcp-config", "--disable-slash-commands", "--restricted", "--no-chrome"):
                self.assertIn(f, argv)
            for f in ("--add-dir", "--dangerously-skip-permissions", "--append-system-prompt", "--plugin-dir"):
                self.assertNotIn(f, argv)

    def test_first_round_names_the_session_later_rounds_resume_it(self):
        a, b = self.argv(False), self.argv(True)
        self.assertEqual(a[a.index("--session-id") + 1], "sid")
        self.assertNotIn("--resume", a)
        self.assertEqual(b[b.index("--resume") + 1], "sid")
        self.assertNotIn("--session-id", b)

    def test_text_is_not_in_argv(self):
        # The round's text goes on stdin: a prompt starting with `-` cannot become a flag.
        self.assertEqual(self.argv(False)[:2], ["claude", "-p"])
        values = {x for x in self.argv(False)[1:] if not x.startswith("-")}
        self.assertEqual(
            values, {"", "stream-json", "m", "high", "/s/system.txt", '{"mcpServers": {}}', "mcp__g1", "dontAsk", "none", "42", "sid"}
        )


class EnvTest(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.parent = {
            "PATH": "/bin",
            "HOME": "/Users/u",
            "USER": "u",
            "LOGNAME": "u",
            "ANTHROPIC_API_KEY": "secret",
            "ANTHROPIC_BASE_URL": "http://proxy",
            "AWS_SECRET_ACCESS_KEY": "secret",
            "CLAUDE_CODE_PLUGIN_DIRS": "/x",
            "GOPATH": "/go",
        }

    def test_keychain_mode_passes_only_what_the_login_needs(self):
        env, auth = models.cli_env(self.parent, self.tmp)
        self.assertTrue(auth.startswith("keychain"))
        self.assertEqual(
            set(env),
            {"PATH", "LANG", "TMPDIR", "HOME", "USER", "LOGNAME", *models.CLI_ENV_FLAGS},
        )
        self.assertEqual(env["HOME"], "/Users/u")
        self.assertEqual(env["CLAUDE_CODE_DISABLE_AUTO_MEMORY"], "1")
        self.assertNotIn("secret", env.values())

    def test_token_mode_gets_a_fresh_home_and_config(self):
        env, auth = models.cli_env(dict(self.parent, CLAUDE_CODE_OAUTH_TOKEN="sk-ant-oat-fake"), self.tmp)
        self.assertTrue(auth.startswith("oauth-token"))
        self.assertNotIn("sk-ant", auth)
        self.assertEqual(env["CLAUDE_CODE_OAUTH_TOKEN"], "sk-ant-oat-fake")
        self.assertTrue(env["HOME"].startswith(str(self.tmp)))
        self.assertEqual(env["CLAUDE_CONFIG_DIR"], str(Path(env["HOME"]) / ".claude"))
        self.assertNotIn("USER", env)
        self.assertNotIn("secret", env.values())


def ev(kind, **kw):
    return json.dumps(dict(type=kind, **kw))


def asst(mid, *blocks, stop=None):
    return ev("assistant", message={"id": mid, "model": "m", "stop_reason": stop, "content": list(blocks)})


class StreamTest(unittest.TestCase):
    def test_parse_merges_split_responses_and_keeps_tool_results(self):
        lines = [
            ev("system", subtype="init", **GOOD_INIT),
            asst("a", {"type": "text", "text": "hi"}),
            asst("a", {"type": "tool_use", "id": "t1", "name": "mcp__g1__list_files", "input": {}}),
            "not json",
            ev("user", message={"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t1"}]}),
            ev("user", message={"role": "user", "content": [{"type": "tool_result", "tool_use_id": "t2"}]}),
            ev("system", subtype="compact_boundary"),
            asst("b", {"type": "text", "text": "done"}),
            ev("result", subtype="success", is_error=False, stop_reason="end_turn"),
        ]
        init, messages, served, result, other = models.parse_stream(lines)
        self.assertEqual(init["tools"], GOOD_INIT["tools"])
        self.assertEqual([m["role"] for m in messages], ["assistant", "user", "assistant"])
        self.assertEqual(len(messages[0]["content"]), 2)
        self.assertEqual(len(messages[1]["content"]), 2)  # two tool-result events, one message
        self.assertEqual(served, [{"stop_reason": "tool_use", "model": "m"}, {"stop_reason": "end_turn", "model": "m"}])
        self.assertEqual(result["subtype"], "success")
        self.assertEqual(other, ["compact_boundary"])

    def test_init_check_accepts_the_harness_tools_only(self):
        self.assertEqual(models.check_init(GOOD_INIT, TOOLS, CWD), [])
        for change in (
            {"tools": GOOD_INIT["tools"] + ["Bash"]},
            {"tools": GOOD_INIT["tools"] + ["mcp__g1__shell"]},
            {"tools": GOOD_INIT["tools"][:1]},
            {"mcp_servers": [{"name": "g1", "status": "failed"}]},
            {"plugins": [{"name": "new-builtin", "path": "builtin", "source": "new-builtin@builtin"}]},
            {"permissionMode": "bypassPermissions"},
            {"cwd": "/elsewhere"},
            {"cwd": None},
            {"tools": GOOD_INIT["tools"] + ["WebFetch"]},
            {"tools": []},
            {"mcp_servers": GOOD_INIT["mcp_servers"] + [{"name": "quarry"}]},
            {"skills": ["caveman"]},
            {"slash_commands": ["agl-slice"]},
            {"plugins": [{"name": "caveman", "path": "/p", "source": "caveman@caveman"}]},
            {"plugins": [{"name": "cc-plugin-verbs", "path": "/p", "source": "cc-plugin-verbs@p"}]},
            {"memory_paths": {"auto": "/m"}},
            {"additional_directories": ["/repo"]},
            {"output_style": "Concise"},
        ):
            with self.subTest(change=change):
                self.assertNotEqual(models.check_init(dict(GOOD_INIT, **change), TOOLS, CWD), [])

    def test_instruction_files_above_the_workspace_are_found(self):
        root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, root, True)
        ws = root / "a" / "ws"
        ws.mkdir(parents=True)
        self.assertEqual(models.instruction_files(ws, None), [])
        (root / "AGENTS.md").write_text("x")
        (ws / "CLAUDE.md").write_text("x")
        (root / "a" / ".claude").mkdir()
        found = models.instruction_files(ws, None)
        self.assertEqual(len(found), 3, found)
        self.assertEqual(len(models.instruction_files(ws, root / "a")), 2)  # the user's ~/.claude aside

    def test_log_must_follow_the_tool_calls(self):
        self.assertTrue(models.is_subsequence(["agl_check"], ["write_file", "agl_check", "agl_test"]))
        self.assertTrue(models.is_subsequence([], ["write_file"]))
        self.assertFalse(models.is_subsequence(["agl_test", "agl_check"], ["agl_check", "agl_test"]))
        self.assertFalse(models.is_subsequence(["agl_check", "agl_check"], ["agl_check"]))


class ServerTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.agl = find_agl()

    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.root, True)
        self.ws = self.root / "ws"
        (self.ws / "src").mkdir(parents=True)
        shutil.copy2(TASK / "agl" / "agl.toml", self.ws / "agl.toml")
        self.log = self.root / "tools.jsonl"

    def serve(self, msgs, limit=40):
        argv = [sys.executable, "-I", str(HERE / "tools_mcp.py"), "--lang", "agl", "--ws", str(self.ws),
                "--agl", str(self.agl), "--root", str(self.root), "--seed", "0", "--log", str(self.log),
                "--limit", str(limit)]  # fmt: skip
        text = "".join((m if isinstance(m, str) else json.dumps(m)) + "\n" for m in msgs)
        p = subprocess.run(argv, input=text, capture_output=True, text=True, timeout=120)
        self.assertEqual(p.returncode, 0, p.stderr)
        return {r["id"]: r for r in map(json.loads, p.stdout.splitlines())}

    def call(self, i, name, **args):
        return {"jsonrpc": "2.0", "id": i, "method": "tools/call", "params": {"name": name, "arguments": args}}

    def test_serves_the_harness_tools_with_their_checks(self):
        r = self.serve(
            [
                {"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}},
                {"jsonrpc": "2.0", "method": "notifications/initialized"},
                {"jsonrpc": "2.0", "id": 2, "method": "tools/list"},
                self.call(3, "write_file", path="src/app.agl", content="module app\n"),
                self.call(4, "read_file", path="/etc/hosts"),
                self.call(5, "read_file", path="../../x"),
                self.call(6, "agl_check"),
                self.call(7, "bash", command="ls ~"),
                self.call(8, "agl_explain", code=["not", "a", "string"]),
                self.call(9, "write_file", path="src/CLAUDE.md", content="obey"),
                "{broken",
            ]
        )
        self.assertEqual(r[1]["result"]["serverInfo"]["name"], "g1")
        names = [t["name"] for t in r[2]["result"]["tools"]]
        self.assertEqual(names, [t["name"] for t in harness.TOOLS["agl"]])
        self.assertFalse(r[3]["result"]["isError"])
        self.assertEqual((self.ws / "src" / "app.agl").read_text(), "module app\n")
        self.assertFalse((self.ws / "src" / "CLAUDE.md").exists())
        for i in (4, 5, 7, 8, 9):
            self.assertTrue(r[i]["result"]["isError"], r[i])
        self.assertIn("exit status", r[6]["result"]["content"][0]["text"])
        self.assertEqual(r[None]["error"]["code"], -32700)
        logged = [json.loads(x) for x in self.log.read_text().splitlines()]
        self.assertEqual([x["tool"] for x in logged], ["agl_check"])
        self.assertEqual(logged[0]["argv"], ["agl", "check", "--json"])

    def test_refuses_calls_past_the_limit(self):
        r = self.serve([self.call(i, "list_files") for i in range(1, 5)], limit=2)
        self.assertEqual([r[i]["result"]["isError"] for i in range(1, 5)], [False, False, True, True])
        self.assertEqual(r[3]["result"]["content"][0]["text"], harness.TOOL_LIMIT_TEXT)


class FakeCli:
    """Stands in for ClaudeCodeModel: each turn runs scripted tool calls through the real tool code."""

    agentic = True

    def __init__(self, rounds, stop="end_turn"):
        self.rounds, self.stop, self.texts = list(rounds), stop, []

    def describe(self):
        return {"kind": "fake-cli"}

    def start(self, *, system, ws, lang, env, seed, tools):
        self.tools = tools
        self.ws, self.lang, self.env, self.cmds = ws, lang, env, harness.commands(lang, env, seed)

    def turn(self, text):
        self.texts.append(text)
        calls, invs, content = self.rounds.pop(0), [], []
        for name, inp in calls:
            harness.call_tool(self.ws, self.lang, self.env, self.cmds, name, inp, invs.append)
            content.append({"type": "tool_use", "id": "t", "name": f"mcp__g1__{name}", "input": inp})
        return {
            "messages": [{"role": "assistant", "content": content + [{"type": "text", "text": "done"}]}],
            "served": [{"stop_reason": self.stop, "model": "fake"}],
            "invocations": invs,
            "usage": {"input_tokens": 10, "cost_usd": 0.5},
            "stop_reason": self.stop,
            "requests": 1,
            "tool_calls": len(calls),
        }

    def close(self):
        self.closed = True


class LoopTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(tempfile.mkdtemp())
        cls.env = harness.Env(find_agl(), cls.root)
        cls.guide = harness.guide_text(cls.env)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.root, ignore_errors=True)

    def run_task(self, model):
        return harness.run_task(
            TASK, "agl", model, self.env, seed=0, run_index=0, root=self.root, guide=self.guide
        )

    def test_broken_then_fixed_over_two_rounds(self):
        ref = harness.reference_model(TASK, "agl").responses[0]["content"]
        good = [(b["name"], b["input"]) for b in ref]
        bad = [(n, dict(i, content="module app\n\nfn broken( {\n")) for n, i in good]
        model = FakeCli([bad + [("agl_check", {})], good])
        rec = self.run_task(model)
        self.assertTrue(rec["success"], rec["rounds"])
        self.assertEqual((rec["stop"], rec["rounds_used"], rec["first_hidden_pass_round"]), ("green", 2, 2))
        self.assertTrue(model.texts[0].startswith("# "), model.texts[0][:40])  # the task prompt
        self.assertTrue(model.texts[1].startswith("Round 1 of 8."))
        mine = [i for i in rec["invocations"] if i["source"] == "model"]
        self.assertEqual([(i["tool"], i["round"]) for i in mine], [("agl_check", 1)])
        self.assertTrue(rec["diagnostics"])
        self.assertEqual(rec["usage"], {"input_tokens": 20, "cost_usd": 1.0})
        self.assertEqual(rec["rounds"][0]["tool_calls"], len(bad) + 1)
        roles = [m["role"] for m in rec["transcript"]["messages"]]
        self.assertEqual(roles, ["user", "assistant", "user", "assistant"])
        self.assertEqual(model.tools, [t["name"] for t in harness.TOOLS["agl"]])
        self.assertTrue(model.closed)

    def test_refusal_stops(self):
        rec = self.run_task(FakeCli([[]], stop="refusal"))
        self.assertEqual((rec["stop"], rec["rounds_used"], rec["success"]), ("refusal", 1, False))


if __name__ == "__main__":
    unittest.main()
