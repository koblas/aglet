#!/usr/bin/env python3
"""Tests for issue-lint.py. Run: python3 .claude/scripts/test_issue_lint.py"""

import importlib.util
import pathlib
import unittest

_spec = importlib.util.spec_from_file_location(
    "issue_lint", pathlib.Path(__file__).with_name("issue-lint.py")
)
issue_lint = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(issue_lint)

DEFECT = """## Summary

A list literal returned from a function whose return type is a length-limited list of a
refined element type is rejected, though each element and the length can be proved.

## Example

```agl
type Word = String matching "[a-z]+"
type Words = List<Word> len 1..=9

fn b() -> Words { ["abc"] }
```

Actual: `type-value-mismatch`, expected `Words`, found `List<String>`.
Expected: accepted.

## Why now

False reject on code a G1 task would plausibly contain.

## Done when

- [ ] `fn b` above checks clean, pinned by an accepting case.
- [ ] A literal with an element outside the pattern is still rejected, pinned by a rejecting case.

## Pointers

- Spec: DOC-SPEC 12, refinement table, `len` on `List`.
- Decisions: RC-8o. Design: `docs/design/544-refined-container-shape-match.md`.
- Code: `crates/agl-check/src/types/infer.rs`, list literal typing.
"""

RULING = """## Question

May a lambda handed to a dependency count as reading every constant its body reads?

## Options

| Option | What follows |
| --- | --- |
| Count them | One accepted program becomes an error |
| Do not count them | One initialization cycle is missed |

## Default

Do not count them, until ruled.

## Blocks

Nothing; the default is built.

## Pointers

- Decisions: TL-11p. Case: `check/0105-dependency-value-call-no-cycle`.
"""

OLD_STYLE = """**A list literal returned as a refined container is a false E0200** (spec-reviewer,
design review of `docs/design/544-refined-container-shape-match.md`; pre-existing).

**To do:** type a literal against the refinement's levels.
"""


def drop(body, heading):
    """The body without one section."""
    _, found = issue_lint.sections(body)
    return "\n".join(f"## {name}\n{text}" for name, text in found if name != heading)


class Title(unittest.TestCase):
    def test_plain_title_with_trailing_id_passes(self):
        self.assertEqual(issue_lint.lint_title("List literal rejected at a refined list return type (RC-8o)"), [])

    def test_id_first_is_reported(self):
        for title in ("RC-8o: literal at a refined container", "E0171: message prints Self", "#546: follow-up"):
            self.assertTrue(any("starts with an id" in p for p in issue_lint.lint_title(title)), title)

    def test_a_word_and_colon_is_not_an_id(self):
        self.assertEqual(issue_lint.lint_title("Checker: list literal rejected at a refined return type"), [])

    def test_length_and_period(self):
        problems = issue_lint.lint_title("x" * 80 + ".")
        self.assertEqual(len(problems), 2)


class Body(unittest.TestCase):
    def test_good_bodies_pass(self):
        self.assertEqual(issue_lint.lint_body("defect", DEFECT), [])
        self.assertEqual(issue_lint.lint_body("ruling", RULING), [])
        self.assertEqual(issue_lint.lint_body("slice", drop(DEFECT, "Example")), [])

    def test_old_style_body_is_reported(self):
        problems = issue_lint.lint_body("defect", OLD_STYLE)
        self.assertTrue(any("before the first" in p for p in problems))
        self.assertTrue(any("no `## Done when`" in p for p in problems))

    def test_each_missing_section_is_named(self):
        for heading in issue_lint.REQUIRED["defect"]:
            problems = issue_lint.lint_body("defect", drop(DEFECT, heading))
            self.assertIn(f"body: no `## {heading}` section", problems)

    def test_id_in_summary_is_reported(self):
        for private in ("RC-8o", "E0200", "#544", "infer.rs", "INV-8"):
            body = DEFECT.replace("is rejected,", f"is rejected ({private}),")
            self.assertTrue(any(private in p for p in issue_lint.lint_body("defect", body)), private)

    def test_example_needs_program_actual_and_expected(self):
        problems = issue_lint.lint_body("defect", DEFECT.replace("Actual:", "It gives").replace("```", ""))
        self.assertTrue(any("no fenced program" in p for p in problems))
        self.assertTrue(any("`Actual:`" in p for p in problems))

    def test_why_now_names_the_bar(self):
        body = DEFECT.replace("False reject on code a G1 task would plausibly contain.", "It is wrong.")
        self.assertTrue(any("## Why now" in p for p in issue_lint.lint_body("defect", body)))

    def test_done_when_needs_a_checkbox(self):
        body = DEFECT.replace("- [ ]", "-")
        self.assertTrue(any("## Done when" in p for p in issue_lint.lint_body("defect", body)))

    def test_ruling_needs_two_options(self):
        body = RULING.replace("| Do not count them | One initialization cycle is missed |\n", "")
        self.assertTrue(any("## Options" in p for p in issue_lint.lint_body("ruling", body)))

    def test_word_cap_skips_code_tables_and_pointers(self):
        long_pointers = DEFECT + "\n".join("- pointer " * 20 for _ in range(40))
        self.assertEqual(issue_lint.lint_body("defect", long_pointers), [])
        long_done = DEFECT.replace("## Pointers", "word " * 400 + "\n\n## Pointers")
        self.assertTrue(any("words above Pointers" in p for p in issue_lint.lint_body("defect", long_done)))

    def test_heading_inside_a_code_block_is_not_a_section(self):
        body = DEFECT.replace('fn b() -> Words { ["abc"] }', "## Pointers")
        self.assertEqual(issue_lint.lint_body("defect", body), [])

    def test_sections_out_of_order(self):
        _, found = issue_lint.sections(DEFECT)
        swapped = "\n".join(f"## {name}\n{text}" for name, text in reversed(found))
        self.assertTrue(any("out of order" in p for p in issue_lint.lint_body("defect", swapped)))


if __name__ == "__main__":
    unittest.main()
