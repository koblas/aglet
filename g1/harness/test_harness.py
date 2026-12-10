"""Tests of the G1 harness with a stub model: no network, no key.

    python3 -m unittest discover -s g1/harness -v

Needs a built agl (G1_AGL, else target/release/agl, else target/debug/agl);
the Go cases also need `go` on PATH. Timings are recorded, never asserted.
"""

import os
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
from models import ReplayModel, tool_use, turn, write_files  # noqa: E402

TASK = harness.TASKS / "01-word-frequency"
GO_TASK = harness.TASKS / "02-run-length"


def find_agl():
    for c in (os.environ.get("G1_AGL"), harness.REPO / "target/release/agl", harness.REPO / "target/debug/agl"):
        if c and Path(c).exists():
            return Path(c).resolve()
    return None


AGL = find_agl()
REF = (TASK / "agl/src/solution.agl").read_text()
BROKEN = REF.replace("fn top_words(", 'fn hidden_unused() -> Int {\n  return "a"\n}\n\nfn top_words(', 1)


@unittest.skipUnless(AGL, "no agl binary: cargo build -p agl")
class HarnessTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(tempfile.mkdtemp(prefix="g1-harness-test-"))
        cls.env = harness.Env(AGL, cls.root)
        cls.guide = "(guide omitted in tests)"

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.root, ignore_errors=True)

    def run_task(self, script, task=TASK, lang="agl", **kw):
        model = ReplayModel([r for t in script for r in t])
        return harness.run_task(task, lang, model, self.env, seed=0, run_index=0, root=self.root, guide=self.guide, **kw)

    def test_reference_solution_passes_in_round_one(self):
        rec = self.run_task([turn(*write_files({"src/solution.agl": REF}))])
        self.assertTrue(rec["success"])
        self.assertEqual((rec["stop"], rec["rounds_used"], rec["first_hidden_pass_round"]), ("green", 1, 1))
        self.assertEqual(rec["diagnostics"], {})
        self.assertEqual(len(rec["timings"]["recheck_s"]), 1)
        self.assertEqual(len(rec["timings"]["test_s"]), 1)

    def test_broken_then_fixed_counts_the_diagnostic(self):
        rec = self.run_task(
            [
                turn(*write_files({"src/solution.agl": BROKEN})),
                turn(tool_use("agl_check"), tool_use("list_files"), *write_files({"src/solution.agl": REF})),
            ]
        )
        self.assertTrue(rec["success"])
        self.assertEqual((rec["stop"], rec["rounds_used"], rec["first_hidden_pass_round"]), ("green", 2, 2))
        # Seen by the harness check of round 1 and by the model's check in round 2.
        self.assertEqual(rec["diagnostics"].get("type-value-mismatch"), 2)
        # Round 1's feedback reached the model, and the hidden test never did.
        results = [
            b.get("content") or b.get("text")
            for m in rec["transcript"]["messages"]
            if m["role"] == "user" and isinstance(m["content"], list)
            for b in m["content"]
        ]
        self.assertTrue(any("type-value-mismatch" in r for r in results))
        self.assertFalse(any("hidden_test" in r for r in results))

    def test_never_fixed_stops_at_the_round_limit(self):
        rec = self.run_task([turn(*write_files({"src/solution.agl": BROKEN}))] + [turn()] * 2, max_rounds=3)
        self.assertFalse(rec["success"])
        self.assertEqual((rec["stop"], rec["rounds_used"], rec["first_hidden_pass_round"]), ("round_limit", 3, None))

    def test_model_tests_are_deleted_before_scoring(self):
        failing = "module app\n\nfn test_mine(t: Test) {\n  t.equal(1, want: 2)\n}\n"
        rec = self.run_task(
            [turn(*write_files({"src/solution.agl": REF, "src/mine_test.agl": failing}))], max_rounds=1
        )
        self.assertNotEqual(rec["rounds"][0]["test_rc"], 0)  # its own test fails, or does not check
        self.assertTrue(rec["success"])
        self.assertEqual(rec["stop"], "round_limit")

    def test_unformatted_solution_scores_without_formatting(self):
        rec = self.run_task([turn(*write_files({"src/solution.agl": REF.replace("\n", "\n\n", 3)}))], max_rounds=1)
        self.assertNotEqual(rec["rounds"][0]["check_rc"], 0)
        self.assertIn("format-file-not-canonical", rec["diagnostics"])
        self.assertTrue(rec["success"])

    def test_paths_outside_the_workspace_are_refused(self):
        escape = self.root / "escaped.txt"
        rec = self.run_task(
            [
                turn(
                    tool_use("write_file", path="../escaped.txt", content="x"),
                    tool_use("write_file", path=str(escape), content="x"),
                    tool_use("read_file", path="../../etc/passwd"),
                    tool_use("agl_explain", code="--help"),
                )
            ],
            max_rounds=1,
        )
        self.assertFalse(escape.exists())
        errors = [
            b
            for m in rec["transcript"]["messages"]
            if m["role"] == "user" and isinstance(m["content"], list)
            for b in m["content"]
            if b.get("type") == "tool_result"
        ]
        self.assertEqual(len(errors), 4)
        self.assertTrue(all(b["is_error"] for b in errors))

    def test_environment_is_scrubbed(self):
        os.environ["ANTHROPIC_API_KEY"] = "sk-test-not-a-key"
        try:
            env = harness.Env(AGL, self.root)
            self.assertNotIn("ANTHROPIC_API_KEY", env.vars)
            r = env.run(["env"], self.root, "other")
            self.assertNotIn("sk-test-not-a-key", r["out"])
        finally:
            del os.environ["ANTHROPIC_API_KEY"]

    def test_model_error_is_recorded_not_raised(self):
        rec = self.run_task([[{"content": [{"type": "text", "text": "x"}], "stop_reason": "end_turn"}]], max_rounds=2)
        self.assertEqual(rec["stop"], "model_error")
        self.assertFalse(rec["success"])

    def test_replay_of_a_record_reproduces_it(self):
        rec = self.run_task(
            [turn(*write_files({"src/solution.agl": BROKEN})), turn(*write_files({"src/solution.agl": REF}))]
        )
        rec["model"] = {"id": "stub"}
        again = harness.run_task(
            TASK, "agl", ReplayModel.from_record(rec), self.env, seed=0, run_index=0, root=self.root, guide=self.guide
        )
        for k in ("success", "stop", "rounds_used", "diagnostics", "first_hidden_pass_round", "final_files"):
            self.assertEqual(again[k], rec[k], k)

    @unittest.skipUnless(shutil.which("go"), "no go on PATH")
    def tool_results(self, rec):
        return [
            b
            for m in rec["transcript"]["messages"]
            if m["role"] == "user" and isinstance(m["content"], list)
            for b in m["content"]
            if b.get("type") == "tool_result"
        ]

    def test_given_files_cannot_be_written(self):
        rec = self.run_task(
            [
                turn(
                    tool_use("write_file", path="agl.toml", content="[package]\n"),
                    tool_use("write_file", path="./agl.toml", content="[package]\n"),
                    tool_use("write_file", path="AGL.TOML", content="[package]\n"),
                    tool_use("read_file", path="agl.toml"),
                )
            ],
            max_rounds=1,
        )
        results = self.tool_results(rec)
        self.assertEqual([b["is_error"] for b in results], [True, True, True, False])
        self.assertTrue(all("agl.toml is protected" in b["content"] for b in results[:3]))
        self.assertIn('name = "app"', results[3]["content"])

    @unittest.skipUnless(shutil.which("go"), "no go on PATH")
    def test_go_given_files_cannot_be_written(self):
        rec = self.run_task(
            [turn(tool_use("write_file", path="go.mod", content="module x\n"), tool_use("write_file", path="world.go", content="package x\n"))],
            task=GO_TASK,
            lang="go",
            max_rounds=1,
        )
        results = self.tool_results(rec)
        self.assertEqual(len(results), 2)
        self.assertTrue(all(b["is_error"] and "is protected" in b["content"] for b in results))

    def test_go_reference_solution_passes(self):
        ref = (GO_TASK / "go/solution.go").read_text()
        rec = self.run_task([turn(*write_files({"solution.go": ref}))], task=GO_TASK, lang="go")
        self.assertTrue(rec["success"])
        self.assertEqual((rec["stop"], rec["rounds_used"]), ("green", 1))

    @unittest.skipUnless(shutil.which("go"), "no go on PATH")
    def test_go_broken_then_fixed(self):
        ref = (GO_TASK / "go/solution.go").read_text()
        rec = self.run_task(
            [turn(*write_files({"solution.go": ref + "\nfunc hiddenBroken() int { return \"a\" }\n"})),
             turn(*write_files({"solution.go": ref}))],
            task=GO_TASK,
            lang="go",
        )
        self.assertTrue(rec["success"])
        self.assertEqual(rec["rounds_used"], 2)
        self.assertGreater(rec["diagnostics"].get("go", 0), 0)


class PureTest(unittest.TestCase):
    def test_prompt_keeps_only_its_language(self):
        p = (TASK / "prompt.md").read_text()
        agl, go = harness.strip_prompt(p, "agl"), harness.strip_prompt(p, "go")
        self.assertIn("## AGL", agl)
        self.assertNotIn("## Go", agl)
        self.assertNotIn("func TopWords", agl)
        self.assertIn("## Go", go)
        self.assertNotIn("## AGL", go)
        self.assertIn("Examples:", go)

    def test_diag_codes(self):
        out = '{"code":"type-value-mismatch","x":1}\nsrc/a.agl:1:1-1:2: error[name-binding-unused] x\n'
        self.assertEqual(harness.diag_codes("agl", out), ["type-value-mismatch", "name-binding-unused"])
        self.assertEqual(harness.diag_codes("go", "# g1task\n./a.go:3:9: undefined: x\nvet: ./b.go:1:2: y\n"), ["go", "go"])

    def test_summary_majority_and_ratio(self):
        def rec(task, lang, ok):
            return {
                "task": task, "lang": lang, "success": ok, "rounds_used": 1, "stop": "green",
                "diagnostics": {}, "timings": {"recheck_s": [0.5], "test_s": [11.0]},
            }

        rs = [rec("a", "agl", x) for x in (True, True, False)] + [rec("b", "agl", x) for x in (True, False, False)]
        rs += [rec(t, "go", True) for t in "ab" for _ in range(3)]
        s = harness.summarize(rs)
        self.assertEqual(s["tasks"]["a"]["agl"]["successes"], 2)
        self.assertTrue(s["tasks"]["a"]["agl"]["majority"])
        self.assertFalse(s["tasks"]["b"]["agl"]["majority"])
        self.assertEqual(s["agl_over_go"], 0.5)
        self.assertEqual(s["verdict"], "between")
        self.assertEqual(s["langs"]["agl"]["test"]["over_line"], 6)
        self.assertEqual(s["langs"]["agl"]["recheck"]["over_line"], 0)
        self.assertIsNone(s["langs"]["go"]["test"]["over_line"])
        self.assertIn("| a |", harness.summary_md(s))


if __name__ == "__main__":
    unittest.main()
