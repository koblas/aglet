"""Tests of the argument-label experiment's harness (#672), with a stub model.

    python3 -m unittest discover -s g1/harness -v

Needs the experiment build of agl (G1_AGL_EXPERIMENT, else
target/experiment/release/agl, else target/experiment/debug/agl):

    cargo build --release -p agl --features experiment --target-dir target/experiment
"""

import os
import re
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import harness  # noqa: E402
from harness import build_guide, variants  # noqa: E402
from models import ReplayModel, tool_use, turn, write_files  # noqa: E402

TASK = harness.TASKS / "01-word-frequency"
BANK = harness.TASKS / "09-bank-account"


def find_agl():
    for c in (
        os.environ.get("G1_AGL_EXPERIMENT"),
        harness.REPO / "target/experiment/release/agl",
        harness.REPO / "target/experiment/debug/agl",
    ):
        if c and Path(c).exists():
            return Path(c).resolve()
    return None


AGL = find_agl()


def solution(task, variant):
    return (variants.package_dir(task, variant) / "src/solution.agl").read_text()


def tool_results(rec):
    return [
        b
        for m in rec["transcript"]["messages"]
        if m["role"] == "user" and isinstance(m["content"], list)
        for b in m["content"]
        if b.get("type") == "tool_result"
    ]


@unittest.skipUnless(AGL, "no experiment build of agl: see this file's docstring")
class LabelRunTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.root = Path(tempfile.mkdtemp(prefix="g1-labels-test-"))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.root, ignore_errors=True)

    def run_task(self, script, task=TASK, labels=None, lang="agl", **kw):
        env = harness.Env(AGL, self.root, labels)
        model = ReplayModel([r for t in script for r in t])
        return harness.run_task(task, lang, model, env, seed=0, run_index=0, root=self.root, guide="(guide)", **kw)

    def test_each_variant_passes_its_own_reference(self):
        for v in variants.RULE:
            rec = self.run_task([turn(*write_files({"src/solution.agl": solution(BANK, v)}))], task=BANK, labels=v)
            self.assertTrue(rec["success"], v)
            self.assertEqual((rec["labels"], rec["labels_rule"]), (v, variants.RULE[v]))
            self.assertEqual(rec["label_diagnostics"]["diagnostics_total"], 0)
            self.assertEqual(rec["tool_calls"], 1)

    def test_a_run_is_scored_under_its_variant_not_the_tasks_own_rule(self):
        # Today's form of the reference is wrong under `always`: the check says so by name,
        # and the hidden test, which is the variant's, does not pass.
        rec = self.run_task([turn(*write_files({"src/solution.agl": solution(BANK, "a")}))], task=BANK, labels="b", max_rounds=1)
        self.assertFalse(rec["success"])
        d = rec["label_diagnostics"]
        self.assertGreater(d["diagnostics"]["call-label-missing"], 0)
        self.assertGreaterEqual(d["diagnostics_total"], d["calls"])
        self.assertGreater(d["calls"], 0)
        self.assertGreaterEqual(d["calls"], d["distinct_calls"])
        self.assertGreater(d["distinct_calls"], 0)

    def test_the_staged_manifest_names_the_rule_and_the_prompt_is_in_its_form(self):
        want = {
            "a": ("today", "fn transfer(from: Account; to: Account, amount: Int)", "`transfer(from, to: to, amount: amount)`"),
            "b": ("always", "fn transfer(from: Account, to: Account, amount: Int)", "`transfer(from: from, to: to, amount: amount)`"),
            "c": ("first", "fn transfer(from: Account, to: Account, amount: Int)", "`transfer(from, to: to, amount: amount)`"),
        }
        for v, (rule, signature, example) in want.items():
            ws = harness.prepare_workspace(BANK, "agl", self.root, v, AGL)
            try:
                self.assertIn(f'[bootstrap.experiment]\nlabels = "{rule}"\n', (ws / "agl.toml").read_text())
                prompt = (ws / "prompt.md").read_text()
                self.assertIn(signature, prompt)
                self.assertIn(example, prompt)  # the calls in the prompt's running text follow the rule too
                self.assertNotIn("## Go", prompt)
            finally:
                shutil.rmtree(ws)

    def test_a_renamed_parameter_fails_the_hidden_test_on_its_own_line(self):
        renamed = re.sub(r"\bamount\b", "sum", solution(BANK, "b"))
        # Left unformatted too: `agl test` runs it all the same, so the layout is not the cause.
        renamed = renamed.replace("\nfn ", "\n\n\nfn ", 1)
        rec = self.run_task([turn(*write_files({"src/solution.agl": renamed}))], task=BANK, labels="b", max_rounds=1)
        self.assertFalse(rec["success"])
        self.assertEqual(set(rec["hidden_label_only"]), {"call-label-unknown"})
        s = harness.summarize([rec])["labels"]["b"]
        self.assertEqual((s["failed_on_renamed_parameter"], s["failed_on_other_labels"]), (1, 0))

    def test_a_failure_with_another_cause_is_not_put_down_to_labels(self):
        rec = self.run_task([turn(*write_files({"src/solution.agl": "module app\n"}))], task=BANK, labels="b", max_rounds=1)
        self.assertFalse(rec["success"])
        self.assertIsNone(rec["hidden_label_only"])

    def test_given_files_cannot_be_written_in_any_mode(self):
        for labels in (None, "b"):
            rec = self.run_task(
                [
                    turn(
                        tool_use("write_file", path="agl.toml", content="[package]\n"),
                        tool_use("write_file", path="./agl.toml", content="[package]\n"),
                        tool_use("write_file", path="AGL.TOML", content="[package]\n"),
                        tool_use("read_file", path="agl.toml"),
                    )
                ],
                labels=labels,
                max_rounds=1,
            )
            results = tool_results(rec)
            self.assertEqual([b["is_error"] for b in results], [True, True, True, False], labels)
            self.assertTrue(all("agl.toml is protected" in b["content"] for b in results[:3]))
            self.assertIn('name = "app"', results[3]["content"])

    @unittest.skipUnless(shutil.which("go"), "go is not on PATH")
    def test_go_given_files_cannot_be_written(self):
        rec = self.run_task(
            [turn(tool_use("write_file", path="go.mod", content="module x\n"), tool_use("write_file", path="world.go", content="package x\n"))],
            task=harness.TASKS / "02-run-length",
            lang="go",
            max_rounds=1,
        )
        self.assertTrue(all(b["is_error"] and "is protected" in b["content"] for b in tool_results(rec)))

    def test_a_default_run_records_nothing_of_the_experiment(self):
        rec = self.run_task([turn(*write_files({"src/solution.agl": solution(TASK, "a")}))])
        self.assertTrue(rec["success"])
        self.assertFalse({"labels", "label_diagnostics", "tool_calls", "output_tokens"} & set(rec))
        self.assertFalse(any("labels" in i for i in rec["invocations"]))


SOURCE = """\
module app

fn move(x: Int; dx: Int, dy: Int) -> Int {
  x + dx + dy
}

fn name(n: Int, s: String) -> String {
  f"{n}{s}"
}

fn demo() -> Int {
  let a = move(1, 2, 3)
  let b = move(
    1,
    2,
    dy: 3,
  )
  let s = f"{move(4, 5, dy: 6)} and {move(7, 8, dy: 9)}"
  let c = move(1, dx: 2)
  let d = name("a", 1)
  let e: Int = "s"
  return a + b + c + d.len() + e + s.len()
}
"""


@unittest.skipUnless(AGL, "no experiment build of agl: see this file's docstring")
class LabelSitesTest(unittest.TestCase):
    def test_diagnostics_are_grouped_by_call(self):
        with tempfile.TemporaryDirectory() as tmp:
            ws = Path(tmp)
            (ws / "src").mkdir()
            (ws / "agl.toml").write_text(variants.manifest(build_guide.BASE_MANIFEST, "today"))
            (ws / "src/main.agl").write_text(SOURCE)
            _, out = variants.run([str(AGL), "check", "--json"], ws)
            labels, arg_types = harness.label_sites(ws, out)
        self.assertEqual(
            sorted(labels),
            [
                ["call-arguments-mismatch", "src/main.agl:19:15", "move(1, dx: 2)"],
                ["call-label-missing", "src/main.agl:12:15", "move(1, 2, 3)"],
                ["call-label-missing", "src/main.agl:12:15", "move(1, 2, 3)"],
                ["call-label-missing", "src/main.agl:13:15", "move( 1, 2, dy: 3, )"],
                # Calls inside an f-string's placeholders are calls of their own.
                ["call-label-missing", "src/main.agl:18:18", "move(4, 5, dy: 6)"],
                ["call-label-missing", "src/main.agl:18:42", "move(7, 8, dy: 9)"],
            ],
        )
        # `name("a", 1)` has two; `let e: Int = "s"` is a type mismatch, but not at an argument.
        self.assertEqual(arg_types, 2)
        inv = [{"kind": "check", "labels": labels, "arg_type_mismatches": arg_types}] * 2
        counts = harness.label_counts(inv)
        self.assertEqual(counts["diagnostics"]["call-label-missing"], 10)
        self.assertEqual((counts["diagnostics_total"], counts["calls"], counts["distinct_calls"]), (12, 10, 5))
        self.assertEqual(counts["calls_by_name"]["call-label-missing"], 8)
        decl = [{"kind": "check", "labels": [["call-bool-label-missing", "src/main.agl:3:8", "f(a: Int, b: Bool)"]], "arg_type_mismatches": 0}]
        self.assertEqual(counts["arg_type_mismatches"], 4)
        counts = harness.label_counts(decl)
        self.assertEqual((counts["diagnostics_total"], counts["calls"], counts["declarations"], counts["distinct_calls"]), (1, 0, 1, 0))


class RenderTest(unittest.TestCase):
    def test_semicolons_become_commas_in_declarations_only(self):
        f = build_guide.comma_declarations
        self.assertEqual(f("fn f(a: Int; b: Int)\n"), "fn f(a: Int, b: Int)\n")
        self.assertEqual(f("fn f(; quiet: Bool)\n"), "fn f(quiet: Bool)\n")
        self.assertEqual(f('fn f(a: Int; b: Int) { g("a; b") } // x; y\n'), 'fn f(a: Int, b: Int) { g("a; b") } // x; y\n')

    def test_only_the_agl_section_of_a_prompt_is_rendered(self):
        prompt = "# T\n\nUse `a; b`.\n\n## AGL\n\n```agl\nfn f(a: Int; b: Int) -> Int\n```\n\n## Go\n\n```go\nfor i := 0; i < n; i++ {}\n```\n"
        want = prompt.replace("fn f(a: Int; b: Int)", "fn f(a: Int, b: Int)")
        self.assertEqual(build_guide.render_prompt(prompt, "b"), want)
        self.assertEqual(build_guide.render_prompt(prompt, "c"), want)
        self.assertEqual(build_guide.render_prompt(prompt, "a"), prompt)
        self.assertEqual(build_guide.render_prompt(prompt, None), prompt)

    def test_the_three_calls_sections_have_one_structure(self):
        texts = {v: (build_guide.GUIDE / f"calls-{v}.md").read_text() for v in variants.RULE}
        shape = {v: [(len(line) > 0, line.startswith("```"), line[:3] == "fn ") for line in t.splitlines()] for v, t in texts.items()}
        self.assertEqual(shape["a"], shape["b"])
        self.assertEqual(shape["a"], shape["c"])
        prose = {v: len(t.split("```")[0].split()) for v, t in texts.items()}
        self.assertLessEqual(max(prose.values()) - min(prose.values()), 5, prose)


@unittest.skipUnless(AGL, "no experiment build of agl: see this file's docstring")
class ProseCallTest(unittest.TestCase):
    PROMPT = (
        "# T\n\n`pad(text, width, fill, right)` pads; `pad(\"ab\", 5, \".\", true)` is `\"...ab\"`. `f(x)` and `{x: 5}` stay.\n\n"
        "## AGL\n\n```agl\nfn pad(text: String; width: Int, fill: String, right: Bool) -> String\n```\n"
    )

    def calls(self, variant):
        text = build_guide.render_prompt(self.PROMPT, variant, AGL).split("## AGL")[0]
        return re.findall(r"`([^`]+)`", text)

    def test_a_call_in_prose_is_legal_under_every_rule(self):
        # Under a too: a prompt that shows `pad("ab", 5, ".", true)` shows a
        # call today's rule rejects, while b and c would show a legal one.
        self.assertEqual(
            self.calls("a")[:2],
            ["pad(text, width: width, fill: fill, right: right)", 'pad("ab", width: 5, fill: ".", right: true)'],
        )
        self.assertEqual(self.calls("b")[1], 'pad(text: "ab", width: 5, fill: ".", right: true)')
        self.assertEqual(self.calls("c")[1], 'pad("ab", width: 5, fill: ".", right: true)')
        for v in variants.RULE:
            self.assertEqual(self.calls(v)[2:], ['"...ab"', "f(x)", "{x: 5}"])

    def test_the_plain_run_and_the_signatures_of_a_are_untouched(self):
        self.assertEqual(build_guide.render_prompt(self.PROMPT, None, AGL), self.PROMPT)
        self.assertEqual(build_guide.render_prompt(self.PROMPT, "a"), self.PROMPT)
        self.assertIn("fn pad(text: String; width: Int", build_guide.render_prompt(self.PROMPT, "a", AGL))


@unittest.skipUnless(AGL, "no experiment build of agl: see this file's docstring")
class GuideTest(unittest.TestCase):
    def test_every_fence_of_each_guide_holds_under_its_rule(self):
        built = build_guide.build_all(AGL)
        for v, text in built.items():
            self.assertEqual((build_guide.GUIDE / f"guide-{v}.md").read_text(), text, f"guide-{v}.md is stale: run g1/build_guide.py")
            self.assertEqual(build_guide.check(text, v, AGL), [])
            self.assertEqual(text.count((build_guide.GUIDE / f"calls-{v}.md").read_text().strip()), 1)
        # Today's form does not hold under the other rules: the check is not vacuous.
        self.assertTrue(build_guide.check(built["a"], "b", AGL))
        self.assertTrue(build_guide.check(built["b"], "c", AGL))

    def test_the_guide_outside_the_fences_names_no_call_the_table_misses(self):
        text = build_guide.agl_guide(AGL)
        for v in ("b", "c"):
            build_guide.replace_prose(text, v)  # raises on a call in prose that PROSE does not list


class SummaryTest(unittest.TestCase):
    def test_variants_are_columns_of_their_own(self):
        def rec(v, i, ok, missing):
            names = dict.fromkeys(harness.LABEL_NAMES, 0)
            names["call-label-missing"] = missing
            return {
                "task": "t", "lang": "agl", "labels": v, "run_index": i, "success": ok, "stop": "green",
                "rounds_used": 2, "tool_calls": 3 + missing, "output_tokens": 100 * (i + 1), "hidden_label_only": None,
                "timings": {"recheck_s": [], "test_s": []}, "diagnostics": {},
                "label_diagnostics": {"diagnostics": names, "calls_by_name": names, "diagnostics_total": missing,
                                      "calls": missing, "declarations": 0, "distinct_calls": missing, "arg_type_mismatches": 1},
            }  # fmt: skip

        s = harness.summarize([rec("a", 0, True, 0), rec("a", 1, True, 2), rec("b", 0, False, 4)])
        self.assertEqual(sorted(s["langs"]), ["agl:a", "agl:b"])
        a, b = s["labels"]["a"], s["labels"]["b"]
        self.assertEqual((a["runs_passed"], a["tasks_passed"], a["median_output_tokens"], a["median_tool_calls"]), (2, 1, 150.0, 4.0))
        self.assertEqual((a["label_diagnostics"]["call-label-missing"], a["arg_type_mismatches"]), (2, 2))
        self.assertEqual((b["runs_passed"], b["tasks_passed"], b["label_diagnostics_total"]), (0, 0, 4))
        self.assertEqual(sorted(a["by_run"]), ["0", "1"])
        md = harness.summary_md(s)
        self.assertIn("| Measure | a (`today`) | b (`always`) |", md)
        self.assertIn("| `call-label-missing`: diagnostics / calls | 2 / 2 | 4 / 4 |", md)


if __name__ == "__main__":
    unittest.main()
