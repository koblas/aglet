//! The `conformance/run/` suite (DOC-SPEC 15, "Conformance suite"; design
//! 715): each case is a package whose `main` runs under a simulated `Io`
//! seeded with the case's `seed` file, in the interpreter and in the
//! compiled build. Both must give the case's `stdout`, `stderr`, `status`
//! and `trace.json`. An `args` file gives `main`'s arguments, one a line.
//!
//! The interpreter runs in-process (`driver::load`, then
//! `agl_interp::run_main_simulated`); `UPDATE_EXPECT=1` rewrites the four
//! files from it. The compiled build (`driver::link` with
//! `Options::simulate`) runs with only `PATH` and `AGL_PROBE` in its
//! environment, which the simulated `Io` must hide, and a line waiting on
//! standard input, which it must never read (SIM-11), and is compared with
//! the same files; it never writes them.
//!
//! `conformance/run/build-skip` lists, one `name reason` a line, the cases
//! the link refuses: each must be refused with `is not compiled yet`, and
//! one that links fails the test. A case named `0NNN` accepts (status 0)
//! and one named `1NNN` rejects (C-4), except that a listed case may be
//! rejected by the build alone. clang (`$AGL_CLANG`, else `clang`) must be
//! present: without it the test fails rather than skips (BK-8).

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use agl::driver;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/run")
}

fn skip_list() -> HashMap<String, String> {
    let text = std::fs::read_to_string(root().join("build-skip")).unwrap_or_default();
    text.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (name, why) = l.split_once(' ').unwrap_or((l, ""));
            (name.to_string(), why.trim().to_string())
        })
        .collect()
}

/// Whether a case named `name` accepts (C-4): `Some(true)` for
/// `0NNN-name`, `Some(false)` for `1NNN-name`.
fn accepts(name: &str) -> Option<bool> {
    let (num, rest) = name.split_once('-')?;
    let ok = num.len() == 4
        && num.bytes().all(|b| b.is_ascii_digit())
        && !rest.is_empty()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    match num.as_bytes().first() {
        Some(b'0') if ok => Some(true),
        Some(b'1') if ok => Some(false),
        _ => None,
    }
}

/// What the host offers a compiled program on standard input: the
/// simulated standard input is empty all the same (SIM-3, SIM-11; 0013).
const HOST_LINE: &[u8] = b"a line from the host\n";

/// How long a built program may run before it is killed and the case
/// fails, so a miscompiled loop cannot hang the suite.
const DEADLINE: Duration = Duration::from_secs(30);

/// `cmd`'s output, or `None` when it ran past [`DEADLINE`] and was killed.
/// When `cmd`'s standard input is a pipe, [`HOST_LINE`] is written to it
/// and the pipe closed.
fn output_within(mut cmd: Command) -> Option<Output> {
    let mut child = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    if let Some(mut w) = child.stdin.take() {
        // The program may end before it is written: a broken pipe is fine.
        let _ = w.write_all(HOST_LINE);
    }
    let drain = |r: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = drain(
        child
            .stdout
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let err = drain(
        child
            .stderr
            .take()
            .map(|r| Box::new(r) as Box<dyn Read + Send>),
    );
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("wait") {
            break status;
        }
        if start.elapsed() > DEADLINE {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    Some(Output {
        status,
        stdout: out.join().expect("stdout reader"),
        stderr: err.join().expect("stderr reader"),
    })
}

/// The four files a case compares, in order.
const FILES: [&str; 4] = ["stdout", "stderr", "status", "trace.json"];

/// Pushes a failure for each of `got` (in [`FILES`] order) that differs
/// from the case's file; `who` names the build.
fn compare(case: &Path, name: &str, who: &str, got: &[String; 4], failures: &mut Vec<String>) {
    for (file, got) in FILES.iter().zip(got) {
        let want = std::fs::read_to_string(case.join(file)).unwrap_or_default();
        if &want != got {
            failures.push(format!(
                "{name} ({who}): {file} differs\n--- expected\n{want}--- actual\n{got}"
            ));
        }
    }
}

#[test]
fn sim_suite() {
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let present = Command::new(&clang)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    assert!(
        present,
        "`{clang} --version` failed: the compiled mode needs clang (BK-8)"
    );
    let update = std::env::var_os("UPDATE_EXPECT").is_some();
    let skip = skip_list();
    let out_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sim_suite");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut cases: Vec<PathBuf> = std::fs::read_dir(root())
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    cases.sort();
    assert!(!cases.is_empty(), "no conformance/run cases");
    let mut failures = Vec::new();
    for name in skip.keys() {
        if !cases
            .iter()
            .any(|c| c.file_name().is_some_and(|n| n == name.as_str()))
        {
            failures.push(format!("build-skip: no case `{name}`"));
        }
    }
    for case in cases {
        let name = case.file_name().unwrap().to_string_lossy().into_owned();
        // Lowering and the evaluator recurse: the stack `agl` gives them.
        let job = {
            let (case, name, out_dir) = (case.clone(), name.clone(), out_dir.clone());
            let skipped = skip.contains_key(&name);
            std::thread::Builder::new()
                .stack_size(agl_interp::STACK_SIZE)
                .spawn(move || check(&case, &name, &out_dir, skipped, update))
                .unwrap()
        };
        failures.extend(
            job.join()
                .unwrap_or_else(|_| vec![format!("{name}: panicked")]),
        );
    }
    assert!(
        failures.is_empty(),
        "{} conformance/run failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Why [`build_and_run`] gave no output.
enum Run {
    /// The link refused the program: the line it gave.
    Link(String),
    /// The built program ran past [`DEADLINE`].
    Timeout,
}

/// Links `prog` as a simulated build with `seed`, its trace going to
/// `trace`, and runs it with `args`: only `PATH` and `AGL_PROBE` in its
/// environment, which the simulated `Io` must hide, and [`HOST_LINE`] on
/// standard input, which it must never read. The counters go to a file
/// beside `trace`, never stdout or stderr (BK-20). Gives the output and
/// what [`leak`] finds wrong with the counts.
fn build_and_run(
    prog: &agl_ir::Program,
    limits: agl_interp::Limits,
    seed: u64,
    exe: &Path,
    trace: &Path,
    args: &[String],
) -> Result<(Output, Option<String>), Run> {
    let _ = std::fs::remove_file(trace);
    let opts = agl_llvm::Options {
        simulate: Some(agl_llvm::Simulate {
            seed,
            trace: trace.to_string_lossy().into_owned(),
        }),
        ..driver::options(limits)
    };
    driver::link(prog, exe, opts).map_err(Run::Link)?;
    let stats = trace.with_extension("stats");
    let _ = std::fs::remove_file(&stats);
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .env_clear()
        .env("PATH", "/bin")
        .env("AGL_PROBE", "1")
        .env("AGL_RT_STATS", &stats)
        .stdin(Stdio::piped());
    let out = output_within(cmd).ok_or(Run::Timeout)?;
    let leaked = leak(&out, &stats);
    Ok((out, leaked))
}

/// Runs `case` in the interpreter (blessing its files with `update`),
/// then builds and runs it, or checks the link refuses it when
/// `skipped`; what is wrong.
fn check(case: &Path, name: &str, out_dir: &Path, skipped: bool, update: bool) -> Vec<String> {
    let mut failures = Vec::new();
    let seed_text = std::fs::read_to_string(case.join("seed")).unwrap_or_default();
    let Ok(seed) = seed_text.trim().parse::<u64>() else {
        return vec![format!("{name}: `seed` is not a number: `{seed_text}`")];
    };
    let args: Vec<String> = std::fs::read_to_string(case.join("args"))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    let (report, prog) = match driver::load(case) {
        Ok(lowered) => lowered,
        Err(e) => return vec![format!("{name}: does not load: {e:?}")],
    };
    let end = agl_interp::run_main_simulated(&prog, &args, report.limits, seed);
    match accepts(name) {
        None => failures.push(format!("{name}: not named 0NNN-name or 1NNN-name")),
        Some(accepting) if accepting != (end.status == 0) && !skipped => failures.push(format!(
            "{name}: exit status {}, but the case's name says it {}",
            end.status,
            if accepting { "accepts" } else { "rejects" }
        )),
        Some(_) => {}
    }
    let got = [
        end.stdout,
        end.stderr,
        format!("{}\n", end.status),
        end.trace,
    ];
    if update {
        for (file, text) in FILES.iter().zip(&got) {
            std::fs::write(case.join(file), text).unwrap();
        }
    } else {
        compare(case, name, "interpreter", &got, &mut failures);
    }
    let exe = out_dir.join(name);
    let trace = out_dir.join(format!("{name}.trace.json"));
    let ran = build_and_run(&prog, report.limits, seed, &exe, &trace, &args);
    let out = match (ran, skipped) {
        (Err(Run::Link(line)), true) if line.contains("is not compiled yet") => return failures,
        (Err(Run::Link(line)), true) => {
            failures.push(format!("{name}: in build-skip, but the link says: {line}"));
            return failures;
        }
        (_, true) => {
            failures.push(format!(
                "{name}: in build-skip, but it builds; take it off the list"
            ));
            return failures;
        }
        (Err(Run::Link(line)), false) => {
            failures.push(format!("{name}: the build failed: {line}"));
            return failures;
        }
        (Err(Run::Timeout), false) => {
            failures.push(format!("{name}: the built program ran past {DEADLINE:?}"));
            return failures;
        }
        (Ok((out, leaked)), false) => {
            if let Some(why) = leaked {
                failures.push(format!("{name} (compiled): {why}"));
            }
            out
        }
    };
    let got = [
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
        format!("{}\n", out.status.code().unwrap_or(-1)),
        std::fs::read_to_string(&trace).unwrap_or_else(|_| "(no trace file)\n".into()),
    ];
    compare(case, name, "compiled", &got, &mut failures);
    failures
}

/// What is wrong with the counts of a built program's run, as
/// `build_suite` checks them (BK-20): a count error (status 3), or, on a
/// normal exit (0 or 1) or an unwound trap (101), a `live` count other
/// than zero in `stats`. The runtime's direct exits (out of memory, native
/// stack, deadlock) write no stats file and are not checked.
fn leak(ran: &Output, stats: &Path) -> Option<String> {
    let status = ran.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&ran.stderr);
    if status == 3 || stderr.contains("agl: count error") {
        return Some("a count reached zero twice (`agl: count error`)".into());
    }
    let direct_exit = status == 101
        && !stats.exists()
        && (stderr.contains("agl: out of memory")
            || stderr.contains("agl: stack overflow")
            || stderr.contains(": deadlock: no task can run\n"));
    if !matches!(status, 0 | 1 | 101) || direct_exit {
        return None;
    }
    let text = std::fs::read_to_string(stats).unwrap_or_default();
    let live = text
        .lines()
        .find_map(|l| l.strip_prefix("live "))
        .and_then(|n| n.trim().parse::<i64>().ok());
    match live {
        None => Some(format!("no `live` line in {}", stats.display())),
        Some(0) => None,
        Some(n) => Some(format!("{n} allocations live at exit, want 0")),
    }
}

/// A simulated `main` whose native stack runs out (`on_fault`) still
/// writes its trace (SIM-1): the draws of the three tasks before it. The
/// interpreter traps a stack overflow differently, so this is no
/// `conformance/run` case.
#[test]
fn a_native_stack_fault_writes_the_trace() {
    native_stack_fault(
        "sim_fault",
        "  io.group(fn(g) -> Result<(), Cancelled> {\n    let a = g.spawn(fn(t) { hello(t) })\n    let b = g.spawn(fn(t) { hello(t) })\n    a.join()?\n    b.join()?\n    return Ok(())\n  })?\n  io.console.print(f\"{deep(49000)}\")?\n",
    );
}

/// As on `main`'s own stack: a task's has its guard, and the message is
/// the same.
#[test]
fn a_native_stack_fault_in_a_task_writes_the_trace() {
    native_stack_fault(
        "sim_fault_task",
        "  io.group(fn(g) -> Result<(), Cancelled> {\n    let a = g.spawn(fn(t) { t.console.print(f\"{deep(49000)}\") })\n    a.join()?\n    return Ok(())\n  })?\n",
    );
}

/// Builds a program with 1 MiB of stack whose `main` is `body`, which
/// must run out of it: the message, the status and the trace.
fn native_stack_fault(name: &str, body: &str) {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::write(
        dir.join("agl.toml"),
        "[package]\nname = \"app\"\n\n[bootstrap.limits]\nstack_mib = 1\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("src/main.agl"),
        format!(
            "module app\n\nfn deep(n: Int) -> Int {{\n  if n == 0 {{\n    return 0\n  }}\n  return deep(n - 1) + 1\n}}\n\nfn hello(io: Io) -> Result<(), Cancelled> {{\n  return io.console.print(\"hello\")\n}}\n\npub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {{\n{body}  return Ok(())\n}}\n"
        ),
    )
    .unwrap();
    let (report, prog) = driver::load(&dir).expect("the program loads");
    let (exe, trace) = (dir.join("prog"), dir.join("trace.json"));
    let _ = std::fs::remove_file(&trace);
    let opts = agl_llvm::Options {
        simulate: Some(agl_llvm::Simulate {
            seed: 1,
            trace: trace.to_string_lossy().into_owned(),
        }),
        ..driver::options(report.limits)
    };
    driver::link(&prog, &exe, opts).expect("the program builds");
    let mut cmd = Command::new(&exe);
    cmd.env_clear().stdin(Stdio::null());
    let out = output_within(cmd).expect("the program ends");
    assert_eq!(out.status.code(), Some(101), "{out:?}");
    assert_eq!(
        String::from_utf8_lossy(&out.stderr),
        "agl: stack overflow: the program ran out of native stack\n"
    );
    let written = std::fs::read_to_string(&trace).expect("the trace is written");
    assert!(
        written.starts_with("[\n{\"kind\":\"task\",") && written.ends_with("}\n]\n"),
        "{written}"
    );
}

/// The examples whose expected output needs the simulated `Io` (EX-5),
/// tagged `simulated-time` in `conformance/examples/manifest.json`: each
/// file, wrapped as `agl.toml` plus `src/main.agl` (EX-1), runs with seed
/// 0 in the interpreter and in the compiled build, and both must give the
/// manifest's `stdout` and `exit`.
#[test]
fn simulated_examples() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/examples");
    let text = std::fs::read_to_string(dir.join("manifest.json")).unwrap();
    let manifest: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&text).unwrap();
    let out_dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sim_examples");
    let mut failures = Vec::new();
    let mut ran = Vec::new();
    for (name, info) in &manifest {
        let tagged = info["features"]
            .as_array()
            .is_some_and(|f| f.iter().any(|t| t == "simulated-time"));
        if !tagged {
            continue;
        }
        ran.push(name.as_str());
        let want_out: String = info["stdout"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| format!("{}\n", l.as_str().unwrap()))
            .collect();
        let want_exit = info["exit"].as_i64().unwrap();
        let source = std::fs::read_to_string(dir.join(format!("{name}.agl"))).unwrap();
        // The package is named for the file's `module` line, as `src/` asks.
        let module = source
            .lines()
            .find_map(|l| l.strip_prefix("module "))
            .unwrap_or_else(|| panic!("{name}: no `module` line"))
            .trim();
        let pkg = out_dir.join(name);
        std::fs::create_dir_all(pkg.join("src")).unwrap();
        std::fs::write(
            pkg.join("agl.toml"),
            format!("[package]\nname = \"{module}\"\n"),
        )
        .unwrap();
        std::fs::write(pkg.join("src/main.agl"), source).unwrap();
        let job = {
            let (name, pkg) = (name.clone(), pkg.clone());
            std::thread::Builder::new()
                .stack_size(agl_interp::STACK_SIZE)
                .spawn(move || run_example(&name, &pkg, &want_out, want_exit))
                .unwrap()
        };
        failures.extend(
            job.join()
                .unwrap_or_else(|_| vec![format!("{name}: panicked")]),
        );
    }
    assert_eq!(
        ran,
        ["025-go-worker-pools", "026-go-timeouts"],
        "the examples tagged simulated-time"
    );
    assert!(
        failures.is_empty(),
        "{} simulated example failures:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Runs the example package at `pkg` with seed 0 in both builds; what
/// differs from `want_out` and `want_exit`.
fn run_example(name: &str, pkg: &Path, want_out: &str, want_exit: i64) -> Vec<String> {
    let mut failures = Vec::new();
    let mut expect = |who: &str, out: &str, exit: i64, err: &str| {
        if out != want_out || exit != want_exit {
            failures.push(format!(
                "{name} ({who}): exit {exit}, want {want_exit}\n--- expected\n{want_out}--- actual\n{out}--- stderr\n{err}"
            ));
        }
    };
    let (report, prog) = match driver::load(pkg) {
        Ok(lowered) => lowered,
        Err(e) => return vec![format!("{name}: does not load: {e:?}")],
    };
    let end = agl_interp::run_main_simulated(&prog, &[], report.limits, 0);
    expect(
        "interpreter",
        &end.stdout,
        i64::from(end.status),
        &end.stderr,
    );
    let (exe, trace) = (pkg.join("prog"), pkg.join("trace.json"));
    let (out, leaked) = match build_and_run(&prog, report.limits, 0, &exe, &trace, &[]) {
        Ok(ran) => ran,
        Err(Run::Link(line)) => {
            failures.push(format!("{name}: the build failed: {line}"));
            return failures;
        }
        Err(Run::Timeout) => {
            failures.push(format!("{name}: the built program ran past {DEADLINE:?}"));
            return failures;
        }
    };
    expect(
        "compiled",
        &String::from_utf8_lossy(&out.stdout),
        i64::from(out.status.code().unwrap_or(-1)),
        &String::from_utf8_lossy(&out.stderr),
    );
    if let Some(why) = leaked {
        failures.push(format!("{name} (compiled): {why}"));
    }
    failures
}
