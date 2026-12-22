//! Experiment 2 (#921): the edit loop through the interpreter and through
//! four compiled paths, timed by phase. A throwaway: see finding.md.
//!
//! usage: one-or-two PATH [--only TEXT] [--first] [--cache DIR] [--jobs N] [--loops N]
//!
//! PATH is `interp`, `aot`, `aot-incr`, `jit`, `jit-incr`, or `base`, which
//! fills the cache an incremental path starts from. Run it in a package's
//! directory. `--only` keeps the tests whose name holds TEXT, `--first`
//! stops at the first result. Each test prints `name<TAB>outcome`; the last
//! line is `#` and one JSON object of milliseconds by phase.

#[cfg(feature = "compiled")]
mod compiled;
#[cfg(feature = "compiled")]
mod llvm;
#[cfg(feature = "compiled")]
mod split;

use std::path::{Path, PathBuf};
use std::process::exit;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use agl::driver;
use agl_interp::{FailureKind, TestResult};

struct Args {
    path: String,
    only: Option<String>,
    first: bool,
    cache: PathBuf,
    jobs: usize,
}

type Res<T> = Result<T, String>;

fn main() {
    // The caller's clock when it started this process, so process start counts.
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let t0 = std::env::var("OOT_T0")
        .ok()
        .and_then(|s| s.parse::<u128>().ok())
        .unwrap_or(now);
    let start = now.saturating_sub(t0) as f64 / 1e6;
    let mut a = Args {
        path: String::new(),
        only: None,
        first: false,
        cache: PathBuf::from(".oot"),
        jobs: 8,
    };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--only" => a.only = it.next(),
            "--first" => a.first = true,
            "--cache" => a.cache = it.next().map(PathBuf::from).unwrap_or_default(),
            "--jobs" => a.jobs = it.next().and_then(|n| n.parse().ok()).unwrap_or(8),
            _ => a.path = x,
        }
    }
    let r = std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || run(&a, start))
        .map(std::thread::JoinHandle::join);
    match r {
        Ok(Ok(Ok(()))) => {}
        Ok(Ok(Err(e))) => {
            eprintln!("one-or-two: {e}");
            exit(2);
        }
        _ => exit(3),
    }
}

/// Milliseconds by phase, in order.
struct Phases {
    ms: Vec<(&'static str, f64)>,
    last: Instant,
}

impl Phases {
    fn mark(&mut self, name: &'static str) {
        self.ms
            .push((name, self.last.elapsed().as_secs_f64() * 1e3));
        self.last = Instant::now();
    }

    fn print(&self) {
        let peak = |who| {
            // SAFETY: a zeroed rusage is valid and getrusage fills it.
            let mut u: libc::rusage = unsafe { std::mem::zeroed() };
            unsafe { libc::getrusage(who, &mut u) };
            let cpu = |t: libc::timeval| t.tv_sec as f64 * 1e3 + t.tv_usec as f64 / 1e3;
            (
                u.ru_maxrss as f64 / 1048576.0,
                cpu(u.ru_utime) + cpu(u.ru_stime),
            )
        };
        let (mine, cpu) = peak(libc::RUSAGE_SELF);
        let (child, child_cpu) = peak(libc::RUSAGE_CHILDREN);
        let mut fields: Vec<String> = self
            .ms
            .iter()
            .map(|(n, t)| format!("\"{n}\":{t:.3}"))
            .collect();
        fields.push(format!("\"rss_mb\":{mine:.1},\"child_rss_mb\":{child:.1}"));
        fields.push(format!("\"cpu\":{:.1}", cpu + child_cpu));
        println!("#{{{}}}", fields.join(","));
    }
}

fn run(a: &Args, start: f64) -> Res<()> {
    let mut ph = Phases {
        ms: vec![("start", start)],
        last: Instant::now(),
    };
    let (report, mut prog) = driver::load(Path::new(".")).map_err(|e| match e {
        driver::LoadError::Read(l) => l.join("\n"),
        driver::LoadError::Report(_) => "the package has diagnostics".into(),
    })?;
    if let Some(only) = &a.only {
        prog.tests.retain(|t| t.name.contains(only.as_str()));
    }
    prog.tests.retain(|t| !t.integration);
    prog.contract_tests.clear();
    prog.law_tests.clear();
    ph.mark("check");
    if a.path == "interp" {
        let opts = agl_interp::Options {
            filter: None,
            limits: report.limits,
            integration: false,
            seed: 0,
            explore: 0,
        };
        let mut first = true;
        agl_interp::run_tests_in(&prog, &opts, |r| {
            if first {
                ph.mark("first");
                first = false;
            }
            println!("{}\t{}", r.name, interpreted(r));
            if a.first {
                ph.print();
                exit(0);
            }
        });
        ph.mark("rest");
        ph.print();
        return Ok(());
    }

    #[cfg(feature = "compiled")]
    return compiled::run(a, &prog, ph);
    #[cfg(not(feature = "compiled"))]
    Err("this build has only `interp`".into())
}

fn interpreted(r: &TestResult) -> String {
    let checks = r
        .failures
        .iter()
        .filter(|f| f.kind == FailureKind::Check)
        .count();
    let mut end = if checks > 0 { "checks" } else { "ok" };
    for f in &r.failures {
        end = match f.kind {
            FailureKind::Check => continue,
            FailureKind::Fail => "fail",
            FailureKind::ReturnedErr => "returned-err",
            FailureKind::Trap | FailureKind::Deadlock => "trap",
            _ => "other",
        };
    }
    format!("{checks} {end}")
}
