"""The G3 loop without a model, a network or a toolchain: its tools, their limits, and the summary."""

import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import loop  # noqa: E402
import testcode  # noqa: E402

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


class Serve(unittest.TestCase):
    def test_the_server_starts_the_way_claude_code_starts_it(self):
        ask = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}) + "\n"
        with tempfile.TemporaryDirectory() as root:
            # -I, as in models.py: Python then leaves the directory of loop.py off its path.
            argv = [sys.executable, "-I", loop.__file__, "serve", "--lang", "go", "--ws", root, "--log", f"{root}/log"]
            r = subprocess.run(argv, input=ask, capture_output=True, text=True, timeout=60, cwd=root)
        self.assertEqual((r.returncode, r.stderr), (0, ""))
        self.assertIn("run_samples", [t["name"] for t in json.loads(r.stdout)["result"]["tools"]])


class Rivals(unittest.TestCase):
    def test_their_tools_are_their_own(self):
        names = {lang: {t["name"] for t in loop.tools(lang)} for lang in loop.LANGUAGES}
        self.assertEqual(names["go"], names["rust"])
        self.assertNotIn("format", names["blood"])
        self.assertEqual(names["moonbit"] - names["go"], {"moon_explain", "moon_ide"})
        for lang in loop.LANGUAGES:
            self.assertFalse([n for n in names[lang] if not hasattr(loop.Server, f"do_{n}")])

    def test_a_name_is_no_option(self):
        with tempfile.TemporaryDirectory() as root:
            server = loop.Server("blood", root, {}, io.StringIO(), 9)
            self.assertIn("cannot start", server.call({"name": "blood_show", "arguments": {"name": "--db"}})[0])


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
                "lines": {"added": 1, "removed": 1, "added_code": 1, "removed_code": 0}, "score": {"why": ""}}  # fmt: skip

    def test_only_tasks_that_every_language_finished_are_compared(self):
        text = loop.summary([self.record("agl", 3), self.record("go", 2), self.record("agl", 99, "07"),
                                self.record("go", 1, "07", "model_error")])  # fmt: skip
        self.assertIn("1 task runs that each language finished", text)
        self.assertIn("| Cost, USD, mean | 3.00 | 2.00 | 1.50 |", text)
        self.assertIn("| Tokens, thousands, mean | 10.00 | 10.00 | 1.00 |", text)

    def test_the_judged_lines_leave_tests_out_and_test_lines_stand_beside(self):
        text = loop.summary([self.record("agl", 3), self.record("go", 2)])
        self.assertIn("| Lines changed, median | 1.00 | 1.00 | 1.00 |", text)
        self.assertIn("| Lines of tests changed, median | 1.00 | 1.00 | 1.00 |", text)


class TestCode(unittest.TestCase):
    """The same change, code and tests, counts the same in every language."""

    def changed(self, before, after):
        with tempfile.TemporaryDirectory() as root:
            lines, _ = loop.changed(before, after, root)
        return tuple(lines[k] for k in ("added", "removed", "added_code", "removed_code"))

    def test_every_language_leaves_its_tests_out(self):
        apart = {"agl": ("src/a/a.agl", "src/a/a_test.agl"), "go": ("internal/a/a.go", "internal/a/a_test.go")}
        for lang, (code, test) in apart.items():
            with self.subTest(lang=lang):
                got = self.changed({code: "x\n", test: "t\n"}, {code: "y\nz\n", test: "u\nv\nw\n"})
                self.assertEqual(got, (5, 2, 2, 1))
        rust = "%s\n#[cfg(test)]\nmod tests {\n    %s\n}\n"
        got = self.changed({"src/a.rs": rust % ("x", "t")}, {"src/a.rs": rust % ("y\nz", "u\n    v\n    w")})
        self.assertEqual(got, (5, 2, 2, 1))

    def test_a_test_block_ends_at_its_closing_brace(self):
        for path in ("src/a.blood", "src/a/a.mbt"):
            text = 'fn f() {\n}\ntest "one" { assert f() }\n\ntest "two" {\n  if x {\n  }\n}\nfn testing() {\n}\n'
            self.assertEqual(testcode.test_lines({path: text})[path], {3, 5, 6, 7, 8}, path)
        for path in ("src/a_tests.blood", "src/a/a_test.mbt", "src/a/a_wbtest.mbt"):
            self.assertEqual(testcode.test_lines({path: "x\ny"})[path], {1, 2}, path)

    def test_test_code_outside_a_test_file(self):
        files = {
            "spec/app.agl": "a\n",
            "internal/help/help.go": 'package help\n\nimport (\n\t"testing"\n)\n',
            "internal/a/a.go": 'package a\n\n// "testing" is only named here\nvar s = "testing"\n',
            "src/lib.rs": "mod a;\n#[cfg(test)]\nmod help;\n",
            "src/help.rs": "x\n",
            "src/help/more.rs": "x\n",
            "src/a.rs": "x\n#[cfg(test)]\nmod deep;\n",
            "src/a/deep.rs": "x\n",
            "src/deep.rs": "x\n",
            "tests/all.rs": "x\n",
        }
        whole = {p for p, lines in testcode.test_lines(files).items() if 1 in lines}
        self.assertEqual(whole, {"spec/app.agl", "internal/help/help.go", "src/help.rs", "src/help/more.rs",
                                 "src/a/deep.rs", "tests/all.rs"})  # fmt: skip

    def test_a_rust_test_item_ends_where_its_body_does(self):
        text = """fn a() {}
#[cfg(test)]
pub fn b(x: [u8; 2]) -> char {
    let _ = ("}", r#"}"}"#, b'}'); // }
    '}'
}
fn c<'a>(x: &'a str) {}
#[cfg(test)]
use x::{y, z};
#[cfg(not(test))]
fn d() {}
#[test]
#[should_panic]
fn e() {
}
fn f() {}
"""
        self.assertEqual(testcode.test_lines({"src/a.rs": text})["src/a.rs"], {2, 3, 4, 5, 6, 8, 9, 12, 13, 14, 15})

    def test_a_changed_line_that_looks_like_a_header_is_a_line(self):
        self.assertEqual(self.changed({"src/a.agl": "-- a/x\n"}, {"src/a.agl": "++ b/y\n@@ -1 +1 @@\n"}), (2, 1, 2, 1))

    def test_a_new_and_a_deleted_test_file(self):
        self.assertEqual(self.changed({"src/a_test.agl": "x\n"}, {"src/b.agl": "p\nq\n"}), (2, 1, 2, 0))


if __name__ == "__main__":
    unittest.main()
