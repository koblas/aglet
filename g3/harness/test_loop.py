"""The G3 loop without a model, a network or a toolchain: its tools, their limits, and the summary."""

import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import loop  # noqa: E402

TASK = loop.G3 / "tasks/19-wrong-repeat"


class Score(unittest.TestCase):
    def test_a_task_is_scored_from_its_own_set(self):
        done = {"rc": 0, "out": "ok"}
        with (tempfile.TemporaryDirectory() as root, mock.patch.object(loop, "steps", return_value=done),
              mock.patch.object(loop, "execute", return_value=done) as execute):  # fmt: skip
            (Path(root) / "ws").mkdir()
            loop.score(loop.G3 / "harder/42-late-usage", "go", Path(root) / "ws", {}, root)
        argv = execute.call_args.args[0]
        self.assertEqual(argv[2:6], ["--set", str(loop.G3 / "harder"), "score", "42-late-usage"])


class Tools(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.addCleanup(self.dir.cleanup)
        self.ws = loop.workspace(TASK, "go", Path(self.dir.name).resolve())
        self.server = loop.Server("go", self.ws, {}, io.StringIO(), 200)

    def call(self, name, **args):
        return self.server.call({"name": name, "arguments": args})

    def test_the_workspace_holds_only_what_a_model_may_see(self):
        names = {p.name for p in self.ws.iterdir()}
        self.assertEqual(names, {"cmd", "internal", "go.mod", "SPEC.md", "check.py", "prompt.md", "sample", "failing", "target"})
        self.assertFalse([p for p in self.ws.rglob("*") if p.name in ("solution.py", "model.py", "README.md", "hidden", "bug")
                          and "sample" not in p.parts])  # fmt: skip

    def test_the_bug_is_in_the_workspace(self):
        now, was = loop.program_files(self.ws), loop.original("go")
        self.assertEqual([p for p in was if now[p] != was[p]], ["internal/usage/usage.go"])

    def test_paths_stay_in_the_workspace(self):
        for path in ("../x", "/etc/hosts", "target/tariff", ".git/config"):
            with self.subTest(path=path):
                self.assertTrue(self.call("read_file", path=path)[1])
                self.assertTrue(self.call("write_file", path=path, content="x")[1])
        self.assertTrue(self.call("run_program", input="sample/one", args=["check", "/etc"])[1])
        self.assertTrue(self.call("run_program", input="..", args=["check", "{}"])[1])

    def test_manifests_cannot_change(self):
        for name in ("go.mod", "GO.MOD", "CLAUDE.md"):
            self.assertTrue(self.call("write_file", path=name, content="x")[1], name)

    def test_an_edit_needs_one_match(self):
        self.call("write_file", path="cmd/a.go", content="x x y\n")
        self.assertTrue(self.call("edit_file", path="cmd/a.go", old="x", new="z")[1])
        self.assertFalse(self.call("edit_file", path="cmd/a.go", old="y", new="z")[1])
        self.assertFalse(self.call("edit_file", path="cmd/a.go", old="x", new="z", all=True)[1])
        self.assertEqual((self.ws / "cmd/a.go").read_text(), "z z z\n")

    def test_reading_a_part_says_what_is_left(self):
        self.call("write_file", path="cmd/a.go", content="a\nb\nc\nd\n")
        self.assertEqual(self.call("read_file", path="cmd/a.go", offset=2, limit=2), ("2\tb\n3\tc\n[1 more lines]", False))

    def test_changed_lines_leave_out_a_move_and_what_lies_beside(self):
        before = loop.program_files(self.ws)
        (self.ws / "internal/usage/usage.go").rename(self.ws / "internal/usage/moved.go")
        (self.ws / "SPEC.md").write_text("changed")
        lines, _ = loop.changed(before, loop.program_files(self.ws), self.dir.name)
        self.assertEqual((lines["added"], lines["removed"]), (0, 0))

    def test_a_bad_call_is_an_answer(self):
        self.assertTrue(self.call("read_file")[1])
        self.assertTrue(self.call("agl_fix")[1])
        self.assertTrue(self.call("search", pattern="(")[1])

    def test_the_protocol(self):
        asked = "".join(json.dumps(m) + "\n" for m in (
            {"id": 1, "method": "initialize"},
            {"method": "notifications/initialized"},
            {"id": 2, "method": "tools/list"},
            {"id": 3, "method": "tools/call", "params": {"name": "search", "arguments": {"pattern": "^module tariff"}}},
        ))  # fmt: skip
        out = io.StringIO()
        self.server.serve(io.StringIO(asked), out)
        replies = [json.loads(line) for line in out.getvalue().splitlines()]
        self.assertEqual([r["id"] for r in replies], [1, 2, 3])
        self.assertEqual({t["name"] for t in replies[1]["result"]["tools"]}, {t["name"] for t in loop.tools("go")})
        self.assertEqual(replies[2]["result"]["content"][0]["text"], "go.mod:1: module tariff")


class Summary(unittest.TestCase):
    def record(self, lang, cost, task="06", stop="green"):
        return {"model_id": "m", "task": task, "run": 0, "lang": lang, "success": stop == "green", "stop": stop, "wall_s": 10,
                "usage": {"cost_usd": cost, "input_tokens": 1000, "cache_read_input_tokens": 9000}, "rounds": [{"tool_calls": 3}],
                "lines": {"added": 1, "removed": 1, "added_code": 1, "removed_code": 1}, "score": {"why": ""}}  # fmt: skip

    def test_only_tasks_that_every_language_finished_are_compared(self):
        text = loop.summary([self.record("agl", 3), self.record("go", 2), self.record("agl", 99, "07"),
                                self.record("go", 1, "07", "model_error")])  # fmt: skip
        self.assertIn("1 task runs that each language finished", text)
        self.assertIn("| Cost, USD, mean | 3.00 | 2.00 | 1.50 |", text)
        self.assertIn("| Tokens, thousands, mean | 10.00 | 10.00 | 1.00 |", text)


if __name__ == "__main__":
    unittest.main()
