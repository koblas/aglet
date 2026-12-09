#!/usr/bin/env python3
"""Build the three guides of the argument-label experiment (#672, design note 672).

    g1/guide/guide-{a,b,c}.md   built here, from `agl guide`
    g1/guide/calls-{a,b,c}.md   hand-written: the section on calls, one per rule

A built guide is `agl guide`'s output with:

  1. the section on calls replaced by `calls-<v>.md`;
  2. every `agl` fence that must pass rewritten into the variant's call form
     by `agl fix` and `agl fmt` under that rule (the converter of
     g1/variants.py);
  3. for b and c, `;` in fence declarations written as `,` (under those rules
     it carries no meaning), and the fences that reject a declaration under
     today's rule alone dropped (`agl guide` prints none today: they are
     hidden in guide.md; the step guards against one being shown later);
  4. the calls written in running text (`PROSE`) rewritten by a fixed table,
     since `agl fix` does not read prose;
  5. the manifest fence showing the manifest the harness stages.

`agl guide` and `crates/agl/src/guide.md` are not changed.

usage: g1/build_guide.py [--agl PATH] [--check]

`--check` writes nothing and exits 1 when a committed guide is stale or a
fence in one does not hold under its rule.
"""

import argparse
import json
import re
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import variants  # noqa: E402

GUIDE = variants.G1 / "guide"
BASE_MANIFEST = '[package]\nname = "app"\nversion = "0.1.0"\nedition = "2027"\n'

# The section on calls in `agl guide`: from the first line to the line before the second.
CALLS_START = "**Parameters before `;` are positional"
CALLS_END = "**`mut` is written at the parameter"

# Fences that reject a declaration under today's rule only.
A_ONLY_REJECTS = {"call-positional-type-duplicate", "call-bool-label-missing"}

# The label diagnostics that carry a safe fix (design note 672, the diagnostics table).
LABEL_FIXED = {"call-label-missing", "call-label-forbidden", "call-label-unknown"}

# Calls written in running text, as `agl guide` prints them, and their form
# under b and c (None: the same as a). Each b and c form was checked with
# `agl check` under its rule. `prose_calls` finds the ones not listed here.
PROSE = [
    ("`io.console.print(text)`", "`io.console.print(line: text)`", None),
    ("`Percent.of(n)`", "`Percent.of(value: n)`", None),
    ("`.or(fallback)`", "`.or(fallback: v)`", None),
    ("`xs.get(i)`", "`xs.get(index: i)`", None),
    ("`.limit(n)`", "`.limit(count: n)`", None),
    ("`t.equal(got, want: w)`", "`t.equal(got: g, want: w)`", None),
    ("`t.equal(expr, want: v)`", "`t.equal(got: expr, want: v)`", None),
    ("`g.spawn(fn(t) { … })`", "`g.spawn(body: fn(t) { … })`", None),
    ("`task.channel<T>(io, capacity: n)`", "`task.channel<T>(io: io, capacity: n)`", None),
    (
        "`io.within(span, fn(inner) { … })`",
        "`io.within(limit: span, body: fn(inner) { … })`",
        "`io.within(span, body: fn(inner) { … })`",
    ),
    ("`times(n)`", "`times(count: n)`", None),
    ("`later.since(earlier)`", "`later.since(earlier: earlier)`", None),
    ("`t.forall<T>(fn(each, value) { … })`", "`t.forall<T>(body: fn(each, value) { … })`", None),
    ("`testing.stdin(t.io, lines)`", "`testing.stdin(io: t.io, lines: lines)`", "`testing.stdin(t.io, lines: lines)`"),
    (
        "`testing.file(t.io, path, content: text)`",
        "`testing.file(io: t.io, path: path, content: text)`",
        "`testing.file(t.io, path: path, content: text)`",
    ),
    ("`testing.advance(t.io, span)`", "`testing.advance(io: t.io, span: span)`", "`testing.advance(t.io, span: span)`"),
    ("`testing.printed(t.io)`", "`testing.printed(io: t.io)`", None),
    ("`testing.log_lines(t.io)`", "`testing.log_lines(io: t.io)`", None),
]
# Spans that look like a call with arguments and are the same under every rule:
# constructors and patterns (DOC-SPEC 4, XP-5), forms with `…` for the
# arguments, declarations, lambdas, other languages' forms.
PROSE_SAME = {
    "`pub fn main(io: Io, args: List<String>) -> Result<(), E>`",
    "`OrderId(7)`", "`Shape.Circle(2)`", "`Rect(width, height)`", "`Rect(width: w, height: h)`",
    "`Rect(width: 2, height: 3)`", "`Some(x)`", "`Finished(value)`", "`Foo(…)`", "`new Foo(…)`",
    "`guard let Ok(v) = e else err { … }`", "`while let Some(x) = e { }`", "`if let Some(x) = e`",
    "`guard let Some(x) = e else { … }`", "`string.join(...)`", "`fn((_, n)) { n }`", "`fn(x) { … }`",
    "`range(n)`", "`.expect(\"…\")`", "`print(…)`", "`io.console.print(…)`", "`.take(n)`", "`expect(…)`",
    "`func TestX(t *testing.T)`", "`g.spawn(…)`", "`let _ = g.spawn(…)`", "`t.check(that: cond, reason: \"…\")`",
}


class GuideError(Exception):
    pass


def comma_declarations(src):
    """`src` with every `;` of a parameter list written as `,` (b and c: it carries no meaning).

    A `;` is code only in a parameter list: AGL has no statement `;`. Strings
    and comments are skipped. `(; x: T)` becomes `(x: T)`.
    """
    out, i, n = [], 0, len(src)
    while i < n:
        ch = src[i]
        if ch == '"':
            j = i + 1
            while j < n and src[j] != '"' and src[j] != "\n":
                j += 2 if src[j] == "\\" else 1
            out.append(src[i : j + 1])
            i = j + 1
        elif src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            out.append(src[i:j])
            i = j
        elif ch == ";":
            before = "".join(out).rstrip()
            if before.endswith("("):
                i += 1
                while i < n and src[i] == " ":
                    i += 1
            else:
                out.append(",")
                i += 1
        else:
            out.append(ch)
            i += 1
    return "".join(out)


def split(text):
    """The guide as a list of ("text", lines) and ("fence", info, body) parts."""
    parts, buf, info, body = [], [], None, []
    for line in text.splitlines(keepends=True):
        if info is None:
            if line.startswith("```"):
                parts.append(("text", "".join(buf)))
                buf, info, body = [], line[3:].strip(), []
            else:
                buf.append(line)
        elif line.startswith("```") and not line[3:].strip():
            parts.append(("fence", info, "".join(body)))
            info = None
        else:
            body.append(line)
    if info is not None:
        raise GuideError(f"the fence `{info}` is not closed")
    parts.append(("text", "".join(buf)))
    return parts


def join(parts):
    return "".join(p[1] if p[0] == "text" else f"```{p[1]}\n{p[2]}```\n" for p in parts)


def packages(parts):
    """Group the `agl` fences into packages, as crates/agl/tests/guide.rs does.

    Yields (reject name or None, [(index into parts, path)]): a plain `agl`
    fence or a `reject=` fence opens a package with `src/main.agl`, and each
    `file=` fence after it adds a file.
    """
    pkg = None
    for i, p in enumerate(parts):
        if p[0] != "fence":
            continue
        words = p[1].split()
        if not words or words[0] != "agl":
            continue
        if len(words) > 1 and words[1].startswith("file="):
            if pkg is None:
                raise GuideError(f"`{p[1]}` has no package open")
            pkg[1].append((i, words[1][len("file=") :]))
            continue
        if pkg:
            yield pkg
        reject = words[1][len("reject=") :] if len(words) > 1 and words[1].startswith("reject=") else None
        pkg = (reject, [(i, "src/main.agl")])
    if pkg:
        yield pkg


def stage(parts, files, rule, tmp):
    pkg = Path(tmp)
    (pkg / "agl.toml").write_text(variants.manifest(BASE_MANIFEST, rule))
    for i, path in files:
        (pkg / path).parent.mkdir(parents=True, exist_ok=True)
        (pkg / path).write_text(parts[i][2])
    return pkg


def label_fixes(pkg, agl):
    """Apply the safe fixes of the label diagnostics, and no other, to the package at `pkg`."""
    for _ in range(8):
        _, out = variants.run([str(agl), "check", "--json"], pkg)
        edits = {}
        for line in out.splitlines():
            if not line.startswith("{"):
                continue
            d = json.loads(line)
            if d.get("code") not in LABEL_FIXED:
                continue
            for fix in d.get("fixes", []):
                if fix.get("applicability") == "safe":
                    for e in fix["edits"]:
                        sp = e["span"]
                        edits.setdefault(sp["file"], []).append(
                            ((sp["start"]["line"], sp["start"]["col"]), (sp["end"]["line"], sp["end"]["col"]), e["replace"])
                        )
        if not edits:
            return
        for file, es in edits.items():
            lines = (pkg / file).read_text().splitlines(keepends=True)

            def at(pos):
                return sum(len(x) for x in lines[: pos[0] - 1]) + pos[1] - 1

            text = "".join(lines)
            for start, end, repl in sorted(es, reverse=True):
                text = text[: at(start)] + repl + text[at(end) :]
            (pkg / file).write_text(text)
    raise GuideError("the label fixes do not settle")


def replace_calls(text, variant):
    start = text.find(CALLS_START)
    end = text.find(CALLS_END)
    if start < 0 or end < start or text.count(CALLS_START) != 1:
        raise GuideError("the section on calls was not found in `agl guide`: update CALLS_START and CALLS_END")
    section = (GUIDE / f"calls-{variant}.md").read_text().rstrip("\n")
    return text[:start] + section + "\n\n" + text[end:]


def prose_calls(text):
    """Inline code spans in running text that look like a call with arguments."""
    found = []
    for p in split(text):
        if p[0] == "text":
            found += [m for m in re.findall(r"`[^`\n]+`", p[1]) if re.search(r"[\w>]\([^)]", m)]
    return found


def replace_prose(text, variant):
    col = {"a": 0, "b": 1, "c": 2}[variant]
    known = {row[0] for row in PROSE} | PROSE_SAME
    outside = replace_calls(text, variant)  # the hand-written section is in its own form already
    section = (GUIDE / f"calls-{variant}.md").read_text()
    unknown = sorted({m for m in prose_calls(text) if m not in known and m not in section and not m.startswith(("`fn ", "`agl "))})
    if unknown:
        raise GuideError("calls in the guide's running text that PROSE does not list: " + ", ".join(unknown))
    parts = split(outside)
    for row in PROSE:
        if not any(row[0] in p[1] for p in parts if p[0] == "text"):
            raise GuideError(f"{row[0]} is no longer in the guide's running text: update PROSE")
        new = row[col] or row[0]
        parts = [("text", p[1].replace(row[0], new)) if p[0] == "text" else p for p in parts]
    return join(parts)


def build(variant, agl, guide_text):
    """The guide for `variant`, from `agl guide`'s output."""
    rule = variants.RULE[variant]
    parts = split(replace_prose(guide_text, variant))
    calls_fences = {p[2] for p in split((GUIDE / f"calls-{variant}.md").read_text()) if p[0] == "fence"}
    drop = set()
    for reject, files in packages(parts):
        if reject is not None:
            if variant != "a" and reject in A_ONLY_REJECTS:
                drop.update(i for i, _ in files)
            else:
                # A fence that must be rejected cannot go through `agl fix`, which might repair
                # what it shows: only the label fixes are applied, and the layout is kept.
                with tempfile.TemporaryDirectory() as tmp:
                    pkg = stage(parts, files, rule, tmp)
                    label_fixes(pkg, agl)
                    for i, path in files:
                        new = (pkg / path).read_text()
                        parts[i] = ("fence", parts[i][1], new if variant == "a" else comma_declarations(new))
            continue
        with tempfile.TemporaryDirectory() as tmp:
            pkg = stage(parts, files, rule, tmp)
            why = variants.convert(pkg, agl, rule)
            if why:
                raise GuideError(f"the package of `{parts[files[0][0]][1]}` does not convert to {variant}:\n{why}")
            if variant != "a":
                for _, path in files:
                    (pkg / path).write_text(comma_declarations((pkg / path).read_text()))
                rc, out = variants.run([str(agl), "fmt", "src"], pkg)
                if rc != 0:
                    raise GuideError(f"agl fmt failed on `{path}`:\n{out}")
            for i, path in files:
                new = (pkg / path).read_text()
                if parts[i][2] in calls_fences and new != parts[i][2]:
                    raise GuideError(f"calls-{variant}.md is not written in its own form; `agl fix` gives:\n{new}")
                parts[i] = ("fence", parts[i][1], new)
    for i, p in enumerate(parts):
        if p[0] == "fence" and p[1] == "toml":
            parts[i] = ("fence", "toml", variants.manifest(p[2], rule))
    return join([p for i, p in enumerate(parts) if i not in drop])


def check(text, variant, agl):
    """Every `agl` fence of a built guide under its rule. Returns the failures."""
    rule = variants.RULE[variant]
    parts = split(text)
    fails = []
    for reject, files in packages(parts):
        name = parts[files[0][0]][1]
        with tempfile.TemporaryDirectory() as tmp:
            pkg = stage(parts, files, rule, tmp)
            rc, out = variants.run([str(agl), "check"], pkg)
            if reject is None:
                if rc != 0 or out:
                    fails.append(f"guide-{variant}: `{name}` does not pass `agl check` under `{rule}`:\n{out}")
                elif any(path.endswith("_test.agl") for _, path in files):
                    rc, out = variants.run([str(agl), "test"], pkg)
                    if rc != 0:
                        fails.append(f"guide-{variant}: `{name}` fails `agl test` under `{rule}`:\n{out}")
            else:
                codes = set(re.findall(r"error\[([a-z0-9-]+)\]", out))
                shown = parts[files[-1][0] + 2] if files[-1][0] + 2 < len(parts) else ("text", "")
                if codes != {reject}:
                    fails.append(f"guide-{variant}: `{name}` is not rejected as {reject} alone under `{rule}`:\n{out}")
                elif shown[0] == "fence" and shown[1] == "text output" and shown[2] != out:
                    fails.append(f"guide-{variant}: the output shown after `{name}` is not what `agl check` prints:\n{out}")
        if variant != "a" and any(comma_declarations(parts[i][2]) != parts[i][2] for i, _ in files):
            fails.append(f"guide-{variant}: `{name}` still has a `;` in a declaration")
    return fails


def stub_package(prompt):
    """The prompt's `## AGL` signature block as a module in which every function has the body `todo`."""
    import check  # noqa: PLC0415 - check.py imports this module

    return "module app\n\n" + check.stub_lines(check.block(prompt, "AGL", "agl"), "fn ", "{ todo }")


def prose_call(span, stub, variant, agl):
    """The call `span` of a prompt's running text in `variant`'s form, by the checker's own label fixes.

    The call is checked against the prompt's signatures, as the one statement
    of a function. A span that is not AGL (`{x: 5}`), or names nothing the
    prompt declares, gets no label diagnostic and comes back as it is.
    """
    with tempfile.TemporaryDirectory() as tmp:
        pkg = Path(tmp)
        (pkg / "src").mkdir()
        (pkg / "agl.toml").write_text(variants.manifest(BASE_MANIFEST, variants.RULE[variant]))
        (pkg / "src" / "solution.agl").write_text(stub)
        probe = pkg / "src" / "probe.agl"
        head, tail = "module app\n\nfn g1_probe() {\n  let _ = ", "\n}\n"
        probe.write_text(head + span + tail)
        try:
            label_fixes(pkg, agl)
        except GuideError:
            return span
        text = probe.read_text()
        return text[len(head) : -len(tail)] if text.startswith(head) and text.endswith(tail) else span


def render_prompt(prompt, variant, agl=None):
    """A task prompt (its AGL copy: the `## Go` section already removed) in `variant`'s form.

    Under b and c the `;` of the signature block is written `,`. Under all
    three, with `agl` given, each call in the running text
    (`top_words("a b", 2)`) is rewritten by the label fixes the checker
    offers for it under that rule: the same treatment the guide gets. The
    prose is written without labels, for Go's sake, so under a too it would
    otherwise show calls the rule rejects while b and c showed legal ones.
    With no variant (a run outside the experiment) the prompt is returned as
    it is. The prompt files are not changed.
    """
    if variant is None or (variant == "a" and not agl):
        return prompt
    parts = split(prompt)
    stub = stub_package(prompt) if agl else None
    done = {}

    def call(m):
        span = m.group(1)
        if span not in done:
            done[span] = prose_call(span, stub, variant, agl) if re.search(r"[\w>]\([^)]", span) else span
        return f"`{done[span]}`"

    for i, p in enumerate(parts):
        if p[0] == "fence" and p[1] == "agl":
            parts[i] = ("fence", "agl", p[2] if variant == "a" else comma_declarations(p[2]))
        elif p[0] == "text" and agl:
            parts[i] = ("text", re.sub(r"`([^`\n]+)`", call, p[1]))
    return join(parts)


def agl_guide(agl):
    rc, out = variants.run([str(agl), "guide"], variants.REPO)
    if rc != 0:
        raise GuideError(f"agl guide failed:\n{out}")
    return out


def build_all(agl):
    text = agl_guide(agl)
    return {v: build(v, agl, text) for v in variants.RULE}


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--agl", default=str(variants.EXPERIMENT_AGL), help="an agl built with `--features experiment`")
    ap.add_argument("--check", action="store_true", help="write nothing; exit 1 if a committed guide is stale or wrong")
    a = ap.parse_args()
    agl = Path(a.agl).resolve()
    variants.require_experiment(agl)
    try:
        built = build_all(agl)
    except GuideError as e:
        print(e, file=sys.stderr)
        return 1
    problems = []
    for v, text in built.items():
        f = GUIDE / f"guide-{v}.md"
        if a.check:
            if not f.exists() or f.read_text() != text:
                problems.append(f"{f.relative_to(variants.REPO)} is stale: run g1/build_guide.py")
        else:
            f.write_text(text)
        problems += check(text, v, agl)
    for p in problems:
        print(p)
    print(f"{len(problems)} problems")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
