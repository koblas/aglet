#!/usr/bin/env python3
"""Runs the benchmark suite in bench/suite and writes the results as JSON.

    bench/run.py --agl AGL [--agl-b AGL_B] [--runs N] [--only a,b] [--no-go]
                 [--no-server] [--out results.json] [--label key=value]

AGL builds every benchmark with `agl build`; AGL_B, when given, builds a
second copy, so one run compares two compilers (a base and a change). The Go
program of each benchmark is built once. Every round runs each benchmark once
per program, in turn, so load on the machine hits them alike; a result is
the median over the rounds. Its `rounds` hold what each round measured, in
order, so round i of one program ran beside round i of the others; the table
shows half their range as a percentage of the median.

Per benchmark and program it records:

- cpu benchmarks: wall seconds, CPU seconds (user + system), peak resident
  memory in MiB, and the checksum line. The run fails when the programs'
  lines differ.
- the server benchmark (net-pong): requests per second at 1 client, 50
  clients, 50 clients pipelining 16, 400 clients, and 50 clients beside 400
  idle connections, from `redis-benchmark`, and the AGL server's host calls
  per request (syscalls*.c, loaded into it).
- for AGL: seconds for `agl check` and for `agl build`, the compiler's own
  speed. For Go: seconds for `go build`.

Exit status 0 when every benchmark built, ran and agreed, 1 otherwise.
bench/compare.py judges a result file.
"""

import argparse
import json
import os
import platform
import resource
import shutil
import signal
import socket
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
SUITE = HERE / "suite"
# redis-benchmark loads for a server benchmark: (name, clients, requests,
# pipeline, connections run.py holds open and idle beside them).
LOADS = [
    ("c1", 1, 20000, 1, 0),
    ("c50", 50, 100000, 1, 0),
    ("c50p16", 50, 400000, 16, 0),
    ("c400", 400, 40000, 1, 0),
    ("c50idle400", 50, 40000, 1, 400),
]
# Descriptors one process needs: the server holds a socket per connection.
OPEN_FILES = 2048


def die(msg):
    print(f"run.py: {msg}", file=sys.stderr)
    sys.exit(2)


def benchmarks(only):
    out = []
    for d in sorted(SUITE.iterdir()):
        spec = d / "bench.json"
        if spec.is_file() and (not only or d.name in only):
            out.append((d.name, d, json.loads(spec.read_text())))
    missing = (only or set()) - {n for n, _, _ in out}
    if missing:
        die(f"no such benchmark: {', '.join(sorted(missing))}")
    return out


def kind(spec):
    return spec.get("kind", "cpu")


def timed(cmd, cwd):
    """Runs cmd to its end: (seconds, completed process)."""
    t = time.perf_counter()
    p = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    return time.perf_counter() - t, p


def run_cpu(binary, args, work):
    """One run of a cpu benchmark: its metrics, or an error."""
    with tempfile.TemporaryFile() as out, tempfile.TemporaryFile() as err:
        t = time.perf_counter()
        p = subprocess.Popen([str(binary), *args], cwd=work, stdout=out, stderr=err)
        # wait4 gives this child's own usage, not the sum over all children.
        _, status, use = os.wait4(p.pid, 0)
        wall = time.perf_counter() - t
        p.returncode = os.waitstatus_to_exitcode(status)
        out.seek(0)
        err.seek(0)
        stdout = out.read().decode(errors="replace")
        stderr = err.read().decode(errors="replace")
    lines = stdout.strip().splitlines()
    if p.returncode != 0 or len(lines) != 1:
        return {"error": f"status {p.returncode}, {len(lines)} lines; stderr: {stderr.strip()[:300]}"}
    # ru_maxrss is in bytes on macOS and KiB on Linux.
    rss = use.ru_maxrss * (1 if sys.platform == "darwin" else 1024) / (1 << 20)
    return {"wall_s": wall, "cpu_s": use.ru_utime + use.ru_stime, "rss_mib": rss, "checksum": lines[0]}


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def listening(port, proc, wait=5.0):
    end = time.monotonic() + wait
    while time.monotonic() < end:
        if proc.poll() is not None:
            return False
        try:
            with socket.create_connection(("127.0.0.1", port), timeout=0.2):
                return True
        except OSError:
            time.sleep(0.05)
    return False


def call_counter(bench_dir, work):
    """Builds the benchmark's host-call counter for this OS: its path, or None."""
    src = bench_dir / ("syscalls.c" if sys.platform == "darwin" else "syscalls_linux.c")
    cc = shutil.which("clang") or shutil.which("cc")
    if not src.is_file() or not cc:
        return None
    lib = work / "syscalls.so"
    if sys.platform == "darwin":
        cmd = [cc, "-dynamiclib", "-O2", "-o", str(lib), str(src)]
    else:
        cmd = [cc, "-shared", "-fPIC", "-O2", "-o", str(lib), str(src), "-ldl"]
    return lib if subprocess.run(cmd, capture_output=True).returncode == 0 else None


def raise_open_files():
    """Raises the soft limit on open files, which every child inherits, to OPEN_FILES."""
    soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
    if soft == resource.RLIM_INFINITY or soft >= OPEN_FILES:
        return
    want = OPEN_FILES if hard == resource.RLIM_INFINITY else min(OPEN_FILES, hard)
    resource.setrlimit(resource.RLIMIT_NOFILE, (want, hard))


def hold_idle(port, n, held):
    """Opens n connections and adds each to held once the server answered a PING on it."""
    for _ in range(n):
        s = socket.create_connection(("127.0.0.1", port), timeout=10)
        held.append(s)
        s.sendall(b"*1\r\n$4\r\nPING\r\n")
        got = b""
        while not got.endswith(b"\r\n"):
            part = s.recv(16)
            if not part:
                raise OSError("the server closed an idle connection")
            got += part


def run_server(binary, work, counter):
    """One pass of every load against `binary <port>`: rps (and calls) per load."""
    res = {}
    env = dict(os.environ)
    if counter:
        env["DYLD_INSERT_LIBRARIES" if sys.platform == "darwin" else "LD_PRELOAD"] = str(counter)
    for name, clients, n, pipe, idle in LOADS:
        held = []
        port = free_port()
        errpath = work / "server.err"
        with open(errpath, "w") as errf:
            proc = subprocess.Popen([str(binary), str(port)], cwd=work, env=env,
                                    stdout=subprocess.DEVNULL, stderr=errf)
        try:
            if not listening(port, proc):
                return {"error": f"server did not listen on {port}: {errpath.read_text()[:200]}"}
            try:
                hold_idle(port, idle, held)
            except OSError as e:
                return {"error": f"idle connection {len(held)} of {idle} failed: {e}"}
            p = subprocess.run(
                ["redis-benchmark", "-p", str(port), "-t", "ping_mbulk", "-c", str(clients),
                 "-n", str(n), "-P", str(pipe), "--csv"],
                capture_output=True, text=True, timeout=300,
            )
            rows = [r for r in p.stdout.strip().splitlines()[1:] if r]
            if p.returncode != 0 or not rows:
                return {"error": f"redis-benchmark failed: {p.stderr.strip()[:200]}"}
            res[f"rps_{name}"] = float(rows[-1].replace('"', "").split(",")[1])
            if counter:
                proc.send_signal(signal.SIGUSR1)
                time.sleep(0.2)
                seen = [l for l in errpath.read_text().splitlines() if l.startswith("polls=")]
                if seen:
                    v = dict(kv.split("=") for kv in seen[-1].split())
                    total = sum(int(v[k]) for k in ("polls", "blocks", "changes", "recvs", "sends"))
                    res[f"calls_{name}"] = total / n
        finally:
            for s in held:
                s.close()
            proc.kill()
            proc.wait()
    return res


def median_of(rounds):
    """The median of each metric and, under `rounds`, its value in every round;
    only the first error, if any."""
    errors = [r["error"] for r in rounds if "error" in r]
    if errors:
        return {"error": errors[0]}
    out = {"rounds": {}}
    for k in rounds[0]:
        vals = [r[k] for r in rounds if k in r]
        if isinstance(vals[0], str):
            out[k] = vals[0]
        else:
            out[k] = statistics.median(vals)
            out["rounds"][k] = vals
    return out


def version(cmd):
    p = subprocess.run(cmd, capture_output=True, text=True)
    return (p.stdout or p.stderr).strip()


def build_all(suite, programs, use_go, work):
    """Builds every benchmark with every program: (binaries, results so far)."""
    bins = {}
    results = {p: {} for p in [*programs, *(["go"] if use_go else [])]}
    for name, d, _ in suite:
        for label, agl in programs.items():
            out = work / f"{name}-{label}"
            ct, cp = timed([str(agl), "check"], d)
            bt, bp = timed([str(agl), "build", "-o", str(out)], d)
            if cp.returncode != 0 or bp.returncode != 0:
                msg = (cp.stdout + cp.stderr if cp.returncode else bp.stdout + bp.stderr).strip()
                results[label][name] = {"error": f"agl failed: {msg[:400]}"}
                continue
            bins[(label, name)] = out
            results[label][name] = {"check_s": ct, "build_s": bt}
        if use_go:
            out = work / f"{name}-go"
            bt, bp = timed(["go", "build", "-o", str(out), "."], d / "go")
            if bp.returncode != 0:
                results["go"][name] = {"error": f"go build failed: {bp.stderr.strip()[:400]}"}
            else:
                bins[("go", name)] = out
                results["go"][name] = {"build_s": bt}
        print(f"built {name}", file=sys.stderr)
    return bins, results


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--agl", required=True, help="agl binary that builds the suite")
    ap.add_argument("--agl-b", help="a second agl binary, run beside the first")
    ap.add_argument("--runs", type=int, default=5)
    ap.add_argument("--only", help="comma-separated benchmark names")
    ap.add_argument("--no-go", action="store_true", help="skip the Go programs")
    ap.add_argument("--no-server", action="store_true", help="skip server benchmarks")
    ap.add_argument("--out", help="write the results here as JSON")
    ap.add_argument("--label", action="append", default=[], help="KEY=VALUE recorded in meta")
    args = ap.parse_args()

    suite = benchmarks(set(args.only.split(",")) if args.only else None)
    if args.no_server:
        suite = [b for b in suite if kind(b[2]) != "server"]
    if any(kind(s) == "server" for _, _, s in suite) and not shutil.which("redis-benchmark"):
        die("redis-benchmark not found (brew install redis, or apt install redis-tools); or pass --no-server")
    raise_open_files()
    use_go = not args.no_go
    if use_go and not shutil.which("go"):
        die("go not found; or pass --no-go")

    programs = {"a": Path(args.agl).resolve()}
    if args.agl_b:
        programs["b"] = Path(args.agl_b).resolve()
    work = Path(tempfile.mkdtemp(prefix="agl-bench-"))
    try:
        bins, results = build_all(suite, programs, use_go, work)
        counters = {name: call_counter(d, work) for name, d, s in suite if kind(s) == "server"}
        rounds = {k: [] for k in bins}
        for i in range(args.runs):
            for name, _, spec in suite:
                for label in results:
                    b = bins.get((label, name))
                    if not b:
                        continue
                    run_dir = work / f"run-{name}-{label}"
                    run_dir.mkdir(exist_ok=True)
                    if kind(spec) == "server":
                        counter = counters.get(name) if label != "go" else None
                        rounds[(label, name)].append(run_server(b, run_dir, counter))
                    else:
                        argv = [str(a) for a in spec.get("args", [])]
                        rounds[(label, name)].append(run_cpu(b, argv, run_dir))
            print(f"round {i + 1}/{args.runs} done", file=sys.stderr)
    finally:
        shutil.rmtree(work, ignore_errors=True)

    for (label, name), rs in rounds.items():
        results[label][name].update(median_of(rs))
    # A base (`a` beside a `b`) that cannot build or run a benchmark only
    # leaves it without a baseline: the suite may have outgrown the base.
    judged = [l for l in results if not (l == "a" and "b" in results)]
    failed = False
    for name, _, spec in suite:
        got = {l: results[l][name] for l in results if name in results[l]}
        if any("error" in got[l] for l in judged if l in got):
            failed = True
            continue
        ok = {l: r for l, r in got.items() if "error" not in r}
        sums = {r.get("checksum") for r in ok.values()}
        if kind(spec) == "cpu" and len(sums) != 1:
            failed = True
            for r in ok.values():
                r["error"] = f"checksums differ: {sorted(map(str, sums))}"

    meta = {
        "date": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "host": {"os": platform.system(), "arch": platform.machine(), "cpus": os.cpu_count()},
        "runs": args.runs,
        "agl": {k: version([str(v), "--version"]) for k, v in programs.items()},
        "go": version(["go", "version"]) if use_go else None,
        **dict(kv.split("=", 1) for kv in args.label),
    }
    doc = {"meta": meta, "results": results}
    if args.out:
        Path(args.out).write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n")
    print(table(doc))
    for label, by in results.items():
        for name, r in by.items():
            if "error" in r:
                print(f"{name} ({label}): {r['error']}", file=sys.stderr)
    return 1 if failed else 0


def spread(r, metric):
    """Half the range of `metric` over the rounds, as " ±3%" of its median."""
    vals = r.get("rounds", {}).get(metric, [])
    if len(vals) < 2 or not r[metric]:
        return ""
    return f" ±{(max(vals) - min(vals)) / 2 / r[metric]:.0%}"


def headline(r):
    """The number a row shows for one program: (comparable cost, text)."""
    if "error" in r:
        return None, "error"
    if "wall_s" in r:
        return r["wall_s"], f"{r['wall_s']:.3f} s{spread(r, 'wall_s')}"
    if "rps_c50" in r:
        return 1 / r["rps_c50"], f"{r['rps_c50']:,.0f} rps{spread(r, 'rps_c50')}"
    return None, "-"


def table(doc):
    """A markdown table, one row per benchmark: AGL time and build time, Go, the ratio."""
    res = doc["results"]
    labels = [l for l in res if l != "go"]
    head = ["benchmark"]
    for l in labels:
        head += [f"agl {l}", f"agl build {l}"]
    if "go" in res:
        head += ["go", f"agl {labels[-1]} / go"]
    rows = ["| " + " | ".join(head) + " |", "|" + " --- |" * len(head)]
    for n in sorted({n for by in res.values() for n in by}):
        cells = [n]
        for l in labels:
            r = res[l].get(n, {})
            cells += [headline(r)[1], f"{r['build_s']:.2f} s" if "build_s" in r else "-"]
        if "go" in res:
            g, gtext = headline(res["go"].get(n, {}))
            a, _ = headline(res[labels[-1]].get(n, {}))
            cells += [gtext, f"{a / g:.2f}x" if a and g else "-"]
        rows.append("| " + " | ".join(cells) + " |")
    return "\n".join(rows)


if __name__ == "__main__":
    sys.exit(main())
