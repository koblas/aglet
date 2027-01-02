#!/usr/bin/env python3
"""Build, verify and score the Gate 3 change tasks. README.md, beside this file, says what they are.

usage: tasks.py [--set DIR] build  [TASK ...]
       tasks.py [--set DIR] verify [TASK ...]
       tasks.py [--set DIR] score TASK --lang agl|go|rust --tree DIR [--jobs N] -- PROGRAM [ARG ...]

build   writes the expected files of a task from the model and the task's solution.py.
verify  checks that those files are up to date, that the program as given fails the task, and how
        many of the task's planted faults its hidden tests catch.
score   runs a task's hidden tests on a program that a model changed, and the program's own unit tests
        in --tree. Exits 0 when all pass. `agl`, `go` or `cargo` must be on the PATH.

DIR holds the tasks; it is this directory unless --set names another, such as the held-out set.
"""

import argparse
import contextlib
import io
import re
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ProcessPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
REFERENCE = HERE.parent / "reference"
SAMPLE = REFERENCE / "sample"
sys.dont_write_bytecode = True  # leave no cache in reference/
sys.path.insert(0, str(REFERENCE))
from check import check_input, tree  # noqa: E402

LANGUAGES = ("agl", "go", "rust")
UNIT_TESTS = {
    "agl": ["agl", "test"],
    "go": ["go", "test", "./..."],
    "rust": ["cargo", "test"],
    "blood": ["blood", "test", "--offline"],
    "moonbit": ["moon", "test"],
}
CATCH = 0.8


# --- the model ---


def edited(text: str, edits: list, where: str) -> str:
    for old, new in edits:
        if text.count(old) != 1:
            raise SystemExit(f"{where}: {text.count(old)} places hold {old!r}, want 1")
        text = text.replace(old, new)
    return text


def run_model(code, words: list[str]) -> tuple[int, str, str]:
    space = {"__name__": "model"}
    exec(code, space)
    lines: list[str] = []
    try:
        space["run"](words, lines)
        status, error = 0, ""
    except space["Fail"] as e:
        status, error = 1, f"error: {e}\n"
    return status, "".join(f"{line}\n" for line in lines), error


def expect(code, source: Path) -> dict[str, str]:
    """What the model gives for an input: the files of its expected/, by path."""
    files = {}
    with tempfile.TemporaryDirectory() as scratch:
        root = Path(scratch) / "in"
        shutil.copytree(source, root, ignore=shutil.ignore_patterns("expected", "commands.txt"))
        for command in (source / "commands.txt").read_text().splitlines():
            status, name, arguments = command.split(" ", 2)
            words = [str(root) if w == "{}" else w.replace("_", " ") for w in arguments.split(" ")]
            got, text, error = run_model(code, words)
            files[name] = text
            if got != 0:
                files[str(Path(name).with_suffix(".err"))] = error
            files[f"{name} status"] = str(got)
            files[f"{name} listed"] = status
        files |= {f"out/{path}": text for path, text in tree(root / "out").items()}
    return files


def visible(files: dict[str, str]) -> dict[str, str]:
    return {k: v for k, v in files.items() if not k.endswith((" status", " listed"))}


# --- a task ---


class Task:
    def __init__(self, root: Path):
        self.root, self.name = root, root.name
        space: dict = {}
        exec((root / "solution.py").read_text(), space)
        self.kind = space["KIND"]
        self.edits = space.get("EDITS", [])
        self.faults = space.get("FAULTS", [])
        self.structure = space.get("STRUCTURE")

    def code(self, *more):
        text = edited((HERE / "model.py").read_text(), self.edits, self.name)
        return compile(edited(text, list(more), self.name), self.name, "exec")

    def own_inputs(self) -> list[Path]:
        return sorted(p for d in ("given", "hidden") for p in (self.root / d).glob("*/") if p.name != "sample")

    @contextlib.contextmanager
    def inputs(self):
        """Every input the task is scored on: sample/ as the task leaves it, and the task's own."""
        with tempfile.TemporaryDirectory() as scratch:
            merged = Path(scratch)
            shutil.copytree(SAMPLE, merged, dirs_exist_ok=True)
            if (self.root / "hidden/sample").exists():
                shutil.copytree(self.root / "hidden/sample", merged, dirs_exist_ok=True)
            for source in self.own_inputs():
                shutil.copytree(source, merged / f"{source.parent.name}-{source.name}")
            yield sorted(p for p in merged.iterdir() if p.is_dir())


def write(root: Path, files: dict[str, str]) -> None:
    for path, text in files.items():
        (root / path).parent.mkdir(parents=True, exist_ok=True)
        (root / path).write_text(text)


def expected_files(task: Task) -> dict[str, str]:
    """Every expected file of a task, by path below the task."""
    code, files = task.code(), {}
    for source in sorted(p for p in SAMPLE.iterdir() if p.is_dir()):
        was = tree(source / "expected")
        for path, text in visible(expect(code, source)).items():
            if was.get(path) != text:
                files[f"hidden/sample/{source.name}/expected/{path}"] = text
    for source in task.own_inputs():
        got = expect(code, source)
        for key in got:
            if key.endswith(" status") and got[key] != got[key.replace(" status", " listed")]:
                raise SystemExit(f"{task.name}/{source.name}: {key} is {got[key]}")
        for path, text in visible(got).items():
            files[f"{source.relative_to(task.root)}/expected/{path}"] = text
    return files


def build(task: Task) -> None:
    files = expected_files(task)
    shutil.rmtree(task.root / "hidden/sample", ignore_errors=True)
    for source in task.own_inputs():
        shutil.rmtree(source / "expected", ignore_errors=True)
    write(task.root, files)
    print(f"{task.name}: {len(files)} files")


def failures(code, inputs: list[Path]) -> int:
    count = 0
    for source in inputs:
        try:
            got = expect(code, source)
        except Exception:  # a fault may crash the model, which a test would see
            return count + 1
        listed = all(got[k] == got[k.replace(" status", " listed")] for k in got if k.endswith(" status"))
        count += visible(got) != tree(source / "expected") or not listed
    return count


def verify(task: Task) -> bool:
    now = {str(p.relative_to(task.root)): p.read_text() for p in task.root.rglob("*") if p.is_file() and "expected" in p.parts}
    if now != expected_files(task):
        print(f"{task.name}: expected files are out of date, run build")
        return False
    with task.inputs() as inputs:
        if failures(task.code(), inputs):
            print(f"{task.name}: the solution fails its own tests")
            return False
        if task.structure:
            return verify_structure(task)
        if task.edits and not failures(compile((HERE / "model.py").read_text(), "model", "exec"), inputs):
            print(f"{task.name}: the program passes unchanged")
            return False
        missed = [name for name, *edit in task.faults if not failures(task.code(edit), inputs)]
    caught = len(task.faults) - len(missed)
    print(f"{task.name}: {caught} of {len(task.faults)} faults caught" + "".join(f"\n  missed: {m}" for m in missed))
    return bool(task.faults) and caught >= CATCH * len(task.faults)


# --- structure, for the restructuring tasks ---


def modules(lang: str, root: Path) -> dict[str, set[str]]:
    """The modules of a version and what each imports, tests left out. Names are lower case, without `_`.

    No version nests modules and the prompts ask for none, so in Rust `super::` is the same as `crate::`.
    """
    found: dict[str, set[str]] = {}
    base, suffix = {
        "agl": ("src", ".agl"), "go": ("internal", ".go"), "rust": ("src", ".rs"), "blood": ("src", ".blood"), "moonbit": ("src", "moon.pkg")
    }[lang]
    for path in sorted((root / base).rglob(f"*{suffix}")):
        if path.stem.endswith(("_test", "_tests")) or path.stem in ("main", "lib"):
            continue
        text = path.read_text()
        parts = path.relative_to(root / base).with_suffix("").parts
        if lang == "rust":
            text = text.split("#[cfg(test)]\nmod tests")[0]
            owners = [p for p in parts if p != "mod"]
            uses = re.findall(r"\b(?:crate|super)::(\w+)", text)
            for group in re.findall(r"\b(?:crate|super)::\{(.*?)\};", text, re.S):
                uses += re.findall(r"(\w+)", re.sub(r"::(\{[^}]*\}|\w+)", "", group))
        elif lang == "blood":  # a file is a module, and names another one in full where it uses it
            owners = list(parts)
            uses = [name for name in re.findall(r"\btariff\.([a-z_]\w*)", re.sub(r"//.*", "", text)) if name not in parts]
        elif lang == "moonbit":
            owners = [p for p in parts[:-1] if p != "main"]
            text = re.sub(r"import\s*\{[^}]*\}\s*for\s+\"test\"", "", text)
            uses = [name for use in re.findall(r'"koblas/tariff/([\w/]+)"', text) for name in use.split("/")]
        else:
            owners = list(parts[:-1])
            pattern = r"^import tariff\.([\w.]+)" if lang == "agl" else r'"tariff/internal/([\w/]+)"'
            uses = [name for use in re.findall(pattern, text, re.M) for name in re.split(r"[./]", use)]
        for owner in owners:
            found.setdefault(plain(owner), set()).update(plain(u) for u in uses)
    return found


def plain(name: str) -> str:
    return name.replace("_", "").lower()


def broken(rules: list, graph: dict[str, set[str]]) -> list[str]:
    """The rules that a program's modules break. A rule is (what, module[, other])."""
    out = []
    for what, name, *other in rules:
        have = graph.get(plain(name))
        holds = {
            "exists": lambda: have is not None,
            "gone": lambda: have is None,
            "imports": lambda: have is not None and plain(other[0]) in have,
            "free of": lambda: have is not None and plain(other[0]) not in have,
        }[what]()
        if not holds:
            out.append(" ".join([what, name, *other]))
    return out


def after(graph: dict[str, set[str]], moves: list) -> dict[str, set[str]]:
    """A graph with imports added and taken away: ("+", module[, import]), ("-", module[, import])."""
    graph = {k: set(v) for k, v in graph.items()}
    for sign, name, *other in moves:
        name = plain(name)
        if sign == "+":
            graph.setdefault(name, set()).update(map(plain, other))
        elif other:
            graph.get(name, set()).difference_update(map(plain, other))
        else:
            graph.pop(name, None)
            for uses in graph.values():
                uses.discard(name)
    return graph


def verify_structure(task: Task) -> bool:
    rules, goal, faults = (task.structure[k] for k in ("rules", "goal", "faults"))
    caught = total = 0
    for lang in LANGUAGES:
        graph = modules(lang, HERE.parent / lang)
        if not broken(rules, graph):
            print(f"{task.name}: the {lang} version passes unchanged")
            return False
        left = broken(rules, after(graph, goal))
        if left:
            print(f"{task.name}: the {lang} goal breaks {left}")
            return False
        for name, moves in faults:
            total += 1
            hit = bool(broken(rules, after(after(graph, goal), moves)))
            caught += hit
            if not hit:
                print(f"  missed in {lang}: {name}")
    print(f"{task.name}: {caught} of {total} faults caught")
    return caught >= CATCH * total


# --- scoring ---


def unit_tests(lang: str, root: Path) -> list[str]:
    """What is wrong with a version's own unit tests: nothing, or that they fail, with their last lines."""
    command = UNIT_TESTS[lang]
    if not shutil.which(command[0]):
        raise SystemExit(f"score needs {command[0]} on the PATH to run the unit tests")
    ran = subprocess.run(command, cwd=root, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, errors="replace")
    if ran.returncode == 0:
        return []
    return [f"unit tests: {' '.join(command)} fails"] + [f"  {line}" for line in ran.stdout.splitlines()[-20:]]


def score(task: Task, lang: str, root: Path, extra: list[str], program: list[str]) -> bool:
    wrong = [f"structure: {rule}" for rule in broken(task.structure["rules"], modules(lang, root))] if task.structure else []
    with task.inputs() as inputs, tempfile.TemporaryDirectory() as scratch:
        for source in inputs:
            wrong += check_input(program, extra, source, Path(scratch) / source.name)[1]
    failed = unit_tests(lang, root)
    tests = "fail" if failed else "pass"
    print("\n".join(wrong + failed + [f"{task.name}: {len(wrong)} differences, unit tests {tests}"]))
    return not wrong and not failed


def work(action: str, root: Path) -> tuple[bool, str]:
    """Builds or verifies one task, in a process of its own."""
    said = io.StringIO()
    with contextlib.redirect_stdout(said):
        done = build(Task(root)) if action == "build" else verify(Task(root))
    return done is not False, said.getvalue()


def main() -> int:
    argv, program = sys.argv[1:], []
    if "--" in argv:
        argv, program = argv[: argv.index("--")], argv[argv.index("--") + 1 :]
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("--set", type=Path, default=HERE)
    parser.add_argument("action", choices=("build", "verify", "score"))
    parser.add_argument("tasks", nargs="*")
    parser.add_argument("--lang", choices=UNIT_TESTS)
    parser.add_argument("--tree", type=Path)
    parser.add_argument("--jobs")
    args = parser.parse_args(argv)
    names = sorted(p.parent.name for p in args.set.glob("*/solution.py"))
    picked = [n for n in names if not args.tasks or any(n.startswith(t) for t in args.tasks)]
    if not picked:
        parser.error("no such task")
    roots = [args.set / name for name in picked]
    if args.action == "score":
        if len(roots) != 1 or not (args.lang and args.tree and program):
            parser.error("score needs one task, --lang, --tree and a program")
        extra = ["--jobs", args.jobs] if args.jobs else []
        return 0 if score(Task(roots[0]), args.lang, args.tree, extra, program) else 1
    good = True
    with ProcessPoolExecutor() as pool:
        for ok, said in pool.map(work, [args.action] * len(roots), roots):
            print(said, end="")
            good &= ok
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
