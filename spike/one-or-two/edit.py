"""The G1 edit: a statement added to the solution's first function that
still checks with it (a body that is one expression would need a `return`)."""

import re
import subprocess


def edits(pkg, tool):
    """A function `text(n)` giving the edited solution for run n, or None."""
    files = [f for f in sorted((pkg / "src").rglob("*.agl")) if not f.name.endswith("_test.agl")]
    for f in files:
        s = f.read_text()
        for m in re.finditer(r"(?m)^(?:pub )?fn [^{}]*\{\n", s):
            def text(n, at=m.end()):
                return f"{s[:at]}  let _ = {1000002 + n}\n{s[at:]}"
            f.write_text(text(0))
            ok = subprocess.run([tool, "interp"], cwd=pkg, capture_output=True).returncode == 0
            f.write_text(s)
            if ok:
                return f, text
    return None
