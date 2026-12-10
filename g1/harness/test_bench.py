"""Tests of the ledger builder and `compare` on small fixture records: no agl, no network.

    python3 -m unittest discover -s g1/harness -v
"""

import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402

COMMIT_A = "a" * 40
COMMIT_B = "b" * 40


def record(task, lang, i, *, ok=True, tools=(3,), diags=None, cost=0.1, out=1000, prompt="p", commit=COMMIT_A,
           model="claude-opus-5-5", guide="g1"):
    return {
        "schema": 1,
        "task": task,
        "lang": lang.split("-")[0],
        "run_index": i,
        "seed": i,
        "success": ok,
        "stop": "green" if ok else "round_limit",
        "rounds_used": len(tools),
        "diagnostics": diags or {},
        "wall_s": 12.345,
        "rounds": [{"round": n + 1, "tool_calls": t} for n, t in enumerate(tools)],
        "usage": {"input_tokens": 10, "cache_creation_input_tokens": 100, "cache_read_input_tokens": 1000,
                  "output_tokens": out, "cost_usd": cost},
        "prompt_sha256": prompt,
        "transcript": {"system": "big", "messages": []},
        "final_files": {"src/a.agl": "big"},
        "model": {"kind": "claude-code", "id": model, "effort": "high"},
        "harness": {"repo_commit": commit, "repo_dirty": False, "guide_sha256": guide},
    }


class BenchTest(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp(prefix="g1-bench-test-"))

    def tearDown(self):
        shutil.rmtree(self.root, ignore_errors=True)

    def run_dir(self, name, recs):
        d = self.root / name
        d.mkdir()
        for lang, r in recs:
            (d / f"{r['task']}-{lang}-run{r['run_index']}.json").write_text(json.dumps(r))
        (d / "summary.json").write_text("{}")
        return d

    def ledger(self, name, recs):
        return bench.build_ledger(self.run_dir(name, recs), repo=self.root)

    # --- the ledger ---

    def test_rows_carry_the_measures_and_not_the_transcript(self):
        lg = self.ledger("20261210-045706-run", [
            ("agl", record("01-a", "agl", 0, tools=(4, 2), diags={"x": 2}, cost=0.1234567)),
            ("go", record("01-a", "go", 0)),
        ])
        r = lg["rows"][0]
        self.assertEqual((r["task"], r["lang"], r["seed"], r["ok"], r["rounds"], r["tools"]), ("01-a", "agl", 0, True, 2, 6))
        self.assertEqual((r["in"], r["out"], r["cost"], r["wall"], r["diags"]), (1110, 1000, 0.123457, 12.3, {"x": 2}))
        text = bench.dump_ledger(lg)
        self.assertNotIn("transcript", text)
        self.assertNotIn("big", text)
        self.assertEqual(bench.parse_ledger(text), lg)

    def test_meta(self):
        lg = self.ledger("20261210-045706-run", [
            ("agl", record("01-a", "agl", i)) for i in range(3)
        ] + [("go", record("01-a", "go", 0))])
        m = lg["meta"]
        self.assertEqual(m["run_id"], "20261210-045706-run")
        self.assertEqual(m["date"], "2026-12-10T04:57:06")
        self.assertEqual((m["compiler_commit"], m["guide_sha256"], m["model"], m["effort"]), (COMMIT_A, "g1", "claude-opus-5-5", "high"))
        self.assertEqual(m["runs_per_task"], {"agl": 3, "go": 1})
        self.assertEqual(list(m["task_set"]["tasks"]), ["01-a"])
        self.assertIsNone(m["harness_version"])  # the commit is not in a repo here
        self.assertIsNone(m["tarball"])

    def test_variant_comes_from_the_file_name(self):
        lg = self.ledger("r", [("agl-a", record("01-a", "agl-a", 0)), ("go", record("01-a", "go", 0))])
        self.assertEqual([r["lang"] for r in lg["rows"]], ["agl-a", "go"])

    def test_top_level_tool_calls_and_empty_usage(self):
        rec = record("01-a", "agl", 0)
        rec["tool_calls"], rec["usage"] = 9, {}
        del rec["rounds"]
        r = self.ledger("r", [("agl", rec)])["rows"][0]
        self.assertEqual((r["tools"], r["in"], r["out"], r["cost"]), (9, 0, 0, None))

    def test_task_set_hash_follows_the_prompts(self):
        a = self.ledger("a", [("agl", record("01-a", "agl", 0, prompt="p"))])["meta"]["task_set"]
        b = self.ledger("b", [("agl", record("01-a", "agl", 0, prompt="q"))])["meta"]["task_set"]
        c = self.ledger("c", [("agl", record("01-a", "agl", 0, prompt="p"))])["meta"]["task_set"]
        self.assertNotEqual(a["hash"], b["hash"])
        self.assertEqual(a, c)

    def test_empty_folder_is_an_error(self):
        with self.assertRaises(SystemExit):
            bench.build_ledger(self.run_dir("empty", []))

    @unittest.skipUnless(shutil.which("zstd"), "no zstd")
    def test_tarball_is_reproducible(self):
        d = self.run_dir("r", [("agl", record("01-a", "agl", 0))])
        one = bench.file_sha256(bench.make_tarball(d, self.root))
        (d / "summary.json").touch()  # a new mtime must not change the bytes
        two = bench.file_sha256(bench.make_tarball(d, self.root))
        self.assertEqual(one, two)

    # --- compare ---

    def three_runs(self):
        r1 = self.ledger("20261208-000000-run", [
            ("agl", record("01-a", "agl", 0, cost=0.3, tools=(7,), diags={"format-file-not-canonical": 2, "m": 4})),
            ("go", record("01-a", "go", 0, cost=0.2, tools=(4,))),
        ])
        r2 = self.ledger("20261209-000000-run", [
            ("agl", record("01-a", "agl", 0, cost=0.3, tools=(7,), diags={"m": 1}, guide="g2", commit=COMMIT_B)),
            ("go", record("01-a", "go", 0, cost=0.2, tools=(4,), commit=COMMIT_B, guide="g2")),
            ("agl", record("02-b", "agl", 0, cost=0.5, tools=(5,), commit=COMMIT_B, guide="g2")),
            ("go", record("02-b", "go", 0, cost=0.25, tools=(3,), commit=COMMIT_B, guide="g2")),
        ])
        r3 = self.ledger("20261210-000000-run", [
            ("agl", record("01-a", "agl", i, cost=0.3, tools=(t,), diags=d, model="claude-sonnet-5-5", commit=COMMIT_B, guide="g2"))
            for i, t, d in ((0, 6, {}), (1, 7, {"n": 1}), (2, 20, {"n": 9}))
        ] + [("go", record("01-a", "go", 0, cost=0.2, tools=(4,), model="claude-sonnet-5-5", commit=COMMIT_B, guide="g2"))])
        return [r1, r2, r3]

    def test_compare_uses_only_shared_tasks_and_lists_the_rest(self):
        md = bench.compare(self.three_runs(), repo=self.root)
        self.assertIn("Shared tasks: 1.", md)
        self.assertIn("Left out of `20261209-000000-run`: 1 (02-b).", md)
        self.assertIn("| `20261209-000000-run` | agl | 1/1 | 7 / 7 | 1000 | $0.30 | 1.50 |", md)
        self.assertIn("| `20261209-000000-run` | agl | 1 | 1/1 | 5 / 5 | $0.50 | 2.00 |", md)  # outside the shared set
        self.assertIn("| `20261210-000000-run` | agl | 3/3 | 7 / 20 | 1000 | $0.90 | 4.50 |", md)

    def test_compare_diagnostic_totals_and_deltas(self):
        md = bench.compare(self.three_runs(), repo=self.root)
        self.assertIn("| `m` | 4 | 1 | 0 | -1 |", md)
        self.assertIn("| `n` | 0 | 0 | 10 | +10 |", md)
        self.assertIn("| **Total** | 6 | 1 | 10 | +9 |", md)
        self.assertIn("| **Total without `format-file-not-canonical`** | 4 | 1 | 10 | +9 |", md)
        self.assertIn("| agl | 01-a | `n` | 0 | 10 |", md)

    def test_outliers_use_twice_the_median_with_a_floor_of_one(self):
        rows = self.three_runs()[2]["rows"]
        found = {(r["lang"], r["seed"]): why for r, why in bench.outliers(rows)}
        # tools 6, 7, 20 → median 7; diagnostics 0, 1, 9 → median 1
        self.assertEqual(found, {("agl", 2): ["20 tool calls (median 7)", "9 diagnostics (median 1)"]})
        clean = [dict(r, diags={"n": 2} if r["seed"] == 0 else {}, tools=4) for r in rows]
        self.assertEqual(bench.outliers(clean), [])

    def test_fingerprint(self):
        r1, r2, r3 = self.three_runs()
        a = "\n".join(bench.fingerprint(r1, r2, repo=self.root))
        self.assertIn("commits between unknown", a)
        self.assertIn("- Guide: changed", a)
        self.assertIn("1 added (02-b)", a)
        self.assertIn("- Model: unchanged", a)
        b = "\n".join(bench.fingerprint(r2, r3, repo=self.root))
        self.assertIn("same commit", b)
        self.assertIn("- Guide: unchanged", b)
        self.assertIn("1 removed (02-b)", b)
        self.assertIn("- Model: changed, `claude-opus-5-5` → `claude-sonnet-5-5`.", b)

    def test_excluded_runs_are_left_out_unless_asked(self):
        r1, r2, r3 = self.three_runs()
        stub = self.ledger("20261208-000001-run", [("agl", record("01-a", "agl", 0)), ("go", record("01-a", "go", 0))])
        stub = dict(stub, meta=dict(stub["meta"], note="stub:reference pre-check", excluded=True))
        md = bench.compare([stub, r1, r3], repo=self.root)
        self.assertIn("Left out, excluded: `20261208-000001-run` (stub:reference pre-check)", md)
        self.assertNotIn("| `20261208-000001-run` |", md)
        self.assertIn("| `20261208-000001-run` |", bench.compare([stub, r1], repo=self.root, include_excluded=True))
        with self.assertRaises(SystemExit):
            bench.compare([stub], repo=self.root)

    def test_note_marks_the_ledger_excluded(self):
        d = self.run_dir("r", [("agl", record("01-a", "agl", 0))])
        m = bench.build_ledger(d, repo=self.root, note="aborted: API 400")["meta"]
        self.assertEqual((m["note"], m["excluded"]), ("aborted: API 400", True))
        self.assertNotIn("excluded", bench.build_ledger(d, repo=self.root)["meta"])

    def test_load_reads_a_ledger_file_and_a_run_folder(self):
        d = self.run_dir("20261210-000000-run", [("agl", record("01-a", "agl", 0))])
        lg = bench.build_ledger(d, repo=self.root)
        f = self.root / "ledger.json"
        f.write_text(bench.dump_ledger(lg))
        self.assertEqual(bench.load(str(f))["rows"], lg["rows"])
        self.assertEqual(bench.load(str(d))["rows"], lg["rows"])


if __name__ == "__main__":
    unittest.main()
