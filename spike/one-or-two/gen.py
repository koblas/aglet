#!/usr/bin/env python3
"""Generate an AGL package of about LINES lines for Experiment 2 (#921).

usage: gen.py SHAPE LINES OUTDIR

Shapes follow the evaluation plan's compile suite, part 1:
  plain      functions that call helpers in their module and, in chains of
             eight modules, the module before
  templated  the same shape, every function generic but the edited one
  modules    one function in each module, imported in a chain
  wide       sum types of 24 variants, each matched in full

Every module but `modules`' has a test file with one test per ten functions.
The function the edit script changes is `edit_me` in the middle module,
which that module's first test calls; its body holds the marker 1000001.
"""

import shutil
import sys
from pathlib import Path

FNS = 40


def plain(i, last):
    imp = f"import app.m{i - 1}\n\n" if i % 8 else ""
    out = [f"module app.m{i}\n\n{imp}type Point{i} = {{ x: Int, y: Int }}\n"]
    out.append("fn edit_me(a: Int) -> Int {\n  let b = a % 1000001\n  return b + 1\n}\n")
    for f in range(FNS):
        pub = "pub " if f == 3 else ""
        k = f % 4
        if k == 0:
            low = f" + m{i - 1}.f3(a % 9973)" if f == 0 and i % 8 else ""
            body = f"  let b = edit_me(a) + {f}{low}\n  if b > {f * 7} {{\n    return b - {f + 1}\n  }}\n  return b * 2\n"
        elif k == 1:
            body = f"  var total = 0\n  for i in 0..<4 {{\n    total = total + f{f - 1}(a % 97 + i)\n  }}\n  return total\n"
        elif k == 2:
            body = f"  let p = Point{i}(x: a % 89, y: {f})\n  let q = Point{i}(x: p.y, y: f0(p.x))\n  return p.x * q.y + q.x\n"
        else:
            body = f"  let xs = [a % 13, {f}, 3]\n  var best = 0\n  for x in xs {{\n    if x > best {{\n      best = x\n    }}\n  }}\n  return best + f0(a % 7)\n"
        out.append(f"{pub}fn f{f}(a: Int) -> Int {{\n{body}}}\n")
    return "\n".join(out), tests(i, lambda f: f"f{f}({f})")


def templated(i, last):
    imp = f"import app.m{i - 1}\n\n" if i else ""
    out = [f"module app.m{i}\n\n{imp}type Pair{i}<T> = {{ a: T, b: T }}\n"]
    out.append("fn edit_me(a: Int) -> Int {\n  let b = a % 1000001\n  return b + 1\n}\n")
    for f in range(FNS):
        pub = "pub " if f == 3 else ""
        k = f % 4
        if k == 0:
            body = f"  let p = Pair{i}(a: v, b: v)\n  let n = edit_me(n)\n  if n > {f} {{\n    return (p.a, n)\n  }}\n  return (p.b, {f})\n"
        elif k == 1:
            body = f"  var last = (v, n)\n  for i in 0..<4 {{\n    last = f{f - 1}(v, n % 97 + i)\n  }}\n  return last\n"
        elif k == 2:
            body = f"  let xs = [v, v]\n  let (w, m) = f0(v, n % 11)\n  return (w, m + xs.len() + {f})\n"
        else:
            body = f"  let (w, m) = f0(v, n % 7)\n  if m > {f} {{\n    return (w, m - 1)\n  }}\n  return (v, m)\n"
        out.append(f"{pub}fn f{f}<T>(v: T, n: Int) -> (T, Int) {{\n{body}}}\n")
        if f % 10 == 0:
            out.append(f"fn both{f}(n: Int) -> Int {{\n  let (_, a) = f{f}(\"k\", n)\n  let (_, b) = f{f}(true, n)\n  return a + b\n}}\n")
    if i:
        out.append(f"fn uses_prev<T>(v: T, n: Int) -> (T, Int) {{\n  m{i - 1}.f3(v, n)\n}}\n")
    return "\n".join(out), tests(i, lambda f: f'both{f}({f})')


def wide(i, last):
    out = [f"module app.m{i}\n"]
    out.append("fn edit_me(a: Int) -> Int {\n  let b = a % 1000001\n  return b + 1\n}\n")
    for f in range(FNS // 8):
        vs = "".join(f"  | V{f}x{v}(n: Int)\n" for v in range(24))
        arms = "".join(f"    V{f}x{v}(n) => n + {v},\n" for v in range(24))
        mk = "".join(f"    {v} => V{f}x{v}(a),\n" for v in range(23))
        out.append(f"type W{f} =\n{vs}")
        out.append(f"fn make{f}(a: Int) -> W{f} {{\n  match a % 24 {{\n{mk}    _ => V{f}x23(a),\n  }}\n}}\n")
        out.append(f"fn f{f * 10}(a: Int) -> Int {{\n  let w = make{f}(edit_me(a))\n  return match w {{\n{arms}  }}\n}}\n")
    return "\n".join(out), tests(i, lambda f: f"f{f}({f + 5})", range(0, FNS // 8 * 10, 10))


def tests(i, call, fs=range(0, FNS, 10)):
    out = [f"module app.m{i}\n", "fn test_edit_me(t: Test) {\n  t.equal(edit_me(5), want: 6)\n}\n"]
    for f in fs:
        out.append(f"fn test_f{f}(t: Test) {{\n  t.not_equal({call(f)}, unwanted: -1)\n}}\n")
    return "\n".join(out)


def modules(i, last):
    imp = f"import app.m{i - 1}\n\n" if i else ""
    call = f"m{i - 1}.f(a % 9973) % 7" if i % 50 else "0"
    if i % 50 == 0:
        imp = ""
    src = (
        f"module app.m{i}\n\n{imp}pub fn f(a: Int) -> Int {{\n  let b = edit_me(a) + {call}\n"
        f"  if b > {i} {{\n    return b - 1\n  }}\n  return b\n}}\n\n"
        "fn edit_me(a: Int) -> Int {\n  let b = a % 1000001\n  return b + 1\n}\n"
    )
    t = f"module app.m{i}\n\nfn test_edit_me(t: Test) {{\n  t.equal(edit_me(5), want: 6)\n}}\n\nfn test_f0(t: Test) {{\n  t.not_equal(f(5), unwanted: -1)\n}}\n"
    return src, t


def main():
    shape, lines, out = sys.argv[1], int(sys.argv[2]), Path(sys.argv[3])
    if out.exists():
        # Only a directory this script made: it always holds the marker.
        if not (out / ".gen921").exists():
            sys.exit(f"{out} exists and was not generated by this script")
        shutil.rmtree(out)
    make = {"plain": plain, "templated": templated, "modules": modules, "wide": wide}[shape]
    out.mkdir(parents=True)
    (out / ".gen921").write_text(shape)
    (out / "agl.toml").write_text('[package]\nname = "app"\nversion = "0.1.0"\nedition = "2027"\n')
    n = i = 0
    while n < lines:
        src, test = make(i, False)
        d = out / "src" / f"m{i}"
        d.mkdir(parents=True)
        (d / "lib.agl").write_text(src)
        (d / "lib_test.agl").write_text(test)
        n += src.count("\n") + test.count("\n")
        i += 1
    print(f"{shape} {n} lines {i} modules; edit src/m{i // 2}/lib.agl")


main()
