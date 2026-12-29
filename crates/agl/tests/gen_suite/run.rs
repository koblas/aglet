//! Runs one program three ways (DOC-SPEC 15, "Memory safety is a property
//! of the runtime", requirement 3): the interpreter, the interpreter that
//! always copies, and the compiled build, each under the simulated `Io` of
//! one seed. Under that a program has one worker, so it is built for the real
//! `Io` as well, to run on several ([`Runner::on_the_host`]).

use crate::common::{counts::count_failure, output_within, spawn};
use agl::driver;
use agl_check::PackageSource;
use std::io::{BufRead, BufReader, Write};
use std::panic::AssertUnwindSafe;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::{Mutex, Once};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

/// What a run is judged by, in the order it is compared.
const FILES: [&str; 4] = ["status", "stderr", "stdout", "trace"];

/// What a run left: the text of each of [`FILES`].
type Left = [String; 4];

/// How a program failed.
pub struct Found {
    /// What makes another failure the same one.
    pub key: String,
    pub text: String,
}

impl Found {
    pub fn new(key: impl Into<String>, text: impl Into<String>) -> Found {
        Found {
            key: key.into(),
            text: text.into(),
        }
    }
}

/// The arguments of every program: their number is the one thing it
/// computes with that no compiler knows.
const ARGS: [&str; 2] = ["a", "b"];

/// The status a sanitizer ends a program with (`sanitize.sh`).
const REPORTED: i32 = 86;

/// Set for the child that always copies.
pub const COPIER: &str = "AGL_GEN_COPIER";
/// The line the child writes when it is done with one program, before how
/// many copies it made.
const DONE: &str = "gen_suite: copies made: ";

/// How long one step of one program may take, on a slow and busy machine:
/// more than the built program's own limit. It is there to end a hang, not
/// to time a build: a loaded CI machine has taken over 60 s for one.
const DEADLINE: Duration = Duration::from_secs(180);

/// What each thread does now: the program, the step and when it began.
static NOW: Mutex<Vec<(ThreadId, String, &str, Instant)>> = Mutex::new(Vec::new());

/// The directory the sanitizer writes reports to, if there is one.
const REPORTS: &str = "AGL_GEN_REPORTS";
/// The fault the runtime is to have, passed on to each program.
const BUG: &str = "AGL_SANITIZE_BUG";

pub struct Runner {
    dir: PathBuf,
    copier: Option<Copier>,
    /// How many copies the child that always copies has made.
    pub copies: usize,
}

struct Copier {
    child: Child,
    ask: ChildStdin,
    answer: BufReader<ChildStdout>,
}

/// Whether the runtime may have more than one: `sanitize.sh thread` sets
/// `AGL_STRESS_SEEDS=none` where it links one that has not.
pub fn several_workers() -> bool {
    std::env::var("AGL_STRESS_SEEDS").as_deref() != Ok("none")
}

impl Runner {
    /// A runner whose files go to `dir`, which it makes.
    pub fn new(dir: PathBuf) -> Runner {
        std::fs::create_dir_all(&dir).expect("a directory for the programs");
        Runner {
            dir,
            copier: None,
            copies: 0,
        }
    }

    /// Runs `source` as `name` under `seed`: what it printed, or what is
    /// wrong, a panic of the compiler or the interpreter included.
    pub fn run(&mut self, name: &str, source: &str, seed: u64) -> Result<String, Found> {
        let run = AssertUnwindSafe(|| self.run_all(name, source, seed));
        std::panic::catch_unwind(run).unwrap_or_else(|panic| {
            // It may have stopped between a question and its answer.
            self.copier = None;
            let text = panic
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| panic.downcast_ref::<&str>().copied());
            Err(Found::new("panics", text.unwrap_or("a panic with no text")))
        })
    }

    fn run_all(&mut self, name: &str, source: &str, seed: u64) -> Result<String, Found> {
        let (program, limits) = step(name, "lower", || lower(source))?;
        let plain = step(name, "interpret", || interpret(&program, limits, seed));
        sound(&plain)?;
        let copied = step(name, "copy", || self.copied(name, source, seed))?;
        differ("the copying interpreter", &plain, &copied)?;
        let built = self.built(name, &program, limits, seed)?;
        differ("the build", &plain, &built)?;
        let [_, _, stdout, _] = plain;
        Ok(stdout)
    }

    /// Runs `source` in the child that always copies.
    fn copied(&mut self, name: &str, source: &str, seed: u64) -> Result<Left, Found> {
        let path = self.dir.join(format!("{name}.agl"));
        std::fs::write(&path, source).expect("write the program");
        let copier = self.copier.get_or_insert_with(Copier::start);
        let Some(copies) = copier.asks(&format!("{seed} {}", path.display())) else {
            self.copier = None;
            return Err(Found::new("copier", "the copying interpreter died"));
        };
        self.copies += copies;
        let left = FILES.map(|f| std::fs::read_to_string(path.with_extension(f)).expect(f));
        for f in FILES {
            let _ = std::fs::remove_file(path.with_extension(f));
        }
        let _ = std::fs::remove_file(&path);
        Ok(left)
    }

    /// Builds and runs `program`: what it left, its counts and what a
    /// sanitizer says of it found right.
    fn built(
        &self,
        name: &str,
        program: &agl_ir::Program,
        limits: agl_interp::Limits,
        seed: u64,
    ) -> Result<Left, Found> {
        let exe = self.dir.join(name);
        let trace = self.dir.join(format!("{name}.trace.json"));
        let opts = agl_llvm::Options {
            simulate: Some(agl_llvm::Simulate {
                seed,
                trace: trace.to_string_lossy().into_owned(),
            }),
            ..driver::options(limits)
        };
        step(name, "build", || driver::link(program, &exe, opts))
            .map_err(|e| Found::new("link", e))?;
        let left = self.ran(name, &exe, &[]);
        let trace_text = std::fs::read_to_string(&trace);
        for file in [&exe, &trace] {
            let _ = std::fs::remove_file(file);
        }
        let [status, stderr, stdout] = left?;
        let trace_text = trace_text.unwrap_or_else(|_| "(no trace)".into());
        Ok([status, stderr, stdout, trace_text])
    }

    /// Builds `source` for the real `Io`, under which it has as many workers as
    /// the machine has cores, and runs it so, moved about by `AGL_RT_STRESS`,
    /// and with one worker. However its tasks run, it ends as it should, with
    /// its counts right. It prints the `same` each time if it is to.
    pub fn on_the_host(
        &self,
        name: &str,
        source: &str,
        seed: u64,
        same: bool,
    ) -> Result<(), Found> {
        let (program, limits) = step(name, "lower", || lower(source))?;
        let exe = self.dir.join(format!("{name}h"));
        step(name, "build for the host", || {
            driver::link(&program, &exe, driver::options(limits))
        })
        .map_err(|e| Found::new("link", e))?;
        let seed = (seed + 1).to_string();
        // Each process would walk a set in an order of its own.
        let walks = ("AGL_RT_SEED", "1");
        let ways: [&[(&str, &str)]; 3] = [
            &[walks, ("AGL_WORKERS", "1")],
            &[walks],
            &[walks, ("AGL_RT_STRESS", seed.as_str())],
        ];
        let ran: Result<Vec<_>, Found> = (ways.iter())
            .map(|more| {
                let [status, stderr, stdout] = self.ran(name, &exe, more)?;
                let left = [status, stderr, stdout, String::new()];
                ended(&left).map_err(|why| Found::new("the host", format!("{more:?}: {why}")))?;
                Ok(left)
            })
            .collect();
        let _ = std::fs::remove_file(&exe);
        let ran = ran?;
        let one = ran.first().expect("one worker");
        (ran.iter().filter(|_| same)).try_for_each(|left| differ("several workers", one, left))
    }

    /// Runs `exe`, the program `name` with `more` in its environment: its
    /// status, standard error and standard output, its counts and what a
    /// sanitizer says of it found right.
    fn ran(&self, name: &str, exe: &Path, more: &[(&str, &str)]) -> Result<[String; 3], Found> {
        let stats = self.dir.join(format!("{name}.stats"));
        let mut cmd = Command::new(exe);
        cmd.args(ARGS)
            .env_clear()
            .env("PATH", "/bin")
            .env("AGL_RT_STATS", &stats)
            .envs(more.iter().copied())
            .current_dir(&self.dir);
        if let Ok(bug) = std::env::var(BUG) {
            cmd.env(BUG, bug);
        }
        let ran = step(name, "run", || output_within(cmd, None));
        let found = match &ran {
            None => Some(Found::new("hangs", "the built program ran too long")),
            Some(out) => reported(name, out)
                .or_else(|| count_failure(out, &stats, "").map(|why| Found::new("counts", why))),
        };
        let left = ran.map(|out| {
            [
                format!("{}", out.status.code().unwrap_or(-1)),
                String::from_utf8_lossy(&out.stderr).into_owned(),
                String::from_utf8_lossy(&out.stdout).into_owned(),
            ]
        });
        let _ = std::fs::remove_file(&stats);
        match (found, left) {
            (None, Some(left)) => Ok(left),
            (found, _) => Err(found.expect("a run that left nothing was too long")),
        }
    }
}

impl Copier {
    /// This test binary again, running [`copies`] alone.
    fn start() -> Copier {
        let mut cmd = Command::new(std::env::current_exe().expect("this binary"));
        cmd.args(["--exact", "copier", "--ignored", "--nocapture"])
            .env(COPIER, "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = spawn(&mut cmd);
        Copier {
            ask: child.stdin.take().expect("a pipe"),
            answer: BufReader::new(child.stdout.take().expect("a pipe")),
            child,
        }
    }

    /// Has the child run the program that `line` names: how many copies it
    /// made, or `None` when it died.
    fn asks(&mut self, line: &str) -> Option<usize> {
        writeln!(self.ask, "{line}").ok()?;
        (&mut self.answer)
            .lines()
            .map_while(Result::ok)
            .find_map(|l| l.strip_prefix(DONE)?.parse().ok())
    }
}

impl Drop for Copier {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Takes what this thread does off [`NOW`], also when it panics.
struct Step;

impl Drop for Step {
    fn drop(&mut self) {
        let me = std::thread::current().id();
        let mut now = NOW.lock().expect("no holder panics");
        now.retain(|(thread, ..)| *thread != me);
    }
}

/// `job`, which is `step` of the program `name`, `g` and its seed: past
/// [`DEADLINE`] the whole process ends and says so, since a thread cannot
/// be stopped.
pub fn step<T>(name: &str, step: &'static str, job: impl FnOnce() -> T) -> T {
    static WATCH: Once = Once::new();
    WATCH.call_once(|| {
        std::thread::spawn(watch);
    });
    let me = std::thread::current().id();
    let began = (me, name.to_string(), step, Instant::now());
    NOW.lock().expect("no holder panics").push(began);
    let _step = Step;
    job()
}

/// Ends the process at the first step that takes too long.
fn watch() {
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let now = NOW.lock().expect("no holder panics");
        if let Some((_, name, step, _)) = now.iter().find(|(.., at)| at.elapsed() > DEADLINE) {
            let seed = name.trim_start_matches('g').split('t').next();
            // Not `eprintln`, which the test harness keeps to itself.
            let _ = writeln!(
                std::io::stderr(),
                "gen_suite: seed {} took over {} s to {step}",
                seed.unwrap_or_default(),
                DEADLINE.as_secs()
            );
            std::process::exit(1);
        }
    }
}

/// The child: runs each program that a line of standard input names, in an
/// interpreter that always copies. It ends with its parent, whatever it is
/// at.
pub fn copies() {
    agl_interp::always_copy();
    let (put, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            let _ = put.send(line);
        }
        std::process::exit(0);
    });
    for line in lines {
        let (seed, path) = line.split_once(' ').expect("a seed and a path");
        let path = Path::new(path);
        let (made, missed) = agl_interp::copy_probe();
        let source = std::fs::read_to_string(path).expect("the program");
        let ran = lower(&source)
            .map(|(program, limits)| interpret(&program, limits, seed.parse().expect("a seed")));
        let [status, stderr, stdout, trace] = ran.unwrap_or_else(|_| Default::default());
        let (made, missed) = {
            let (all, bad) = agl_interp::copy_probe();
            (all - made, bad - missed)
        };
        let status = match missed {
            0 => status,
            n => format!("{status}, after {n} clones or writes of storage with a second owner"),
        };
        for (file, text) in FILES.iter().zip([status, stderr, stdout, trace]) {
            std::fs::write(path.with_extension(file), text).expect("write what it left");
        }
        println!("\n{DONE}{made}");
    }
}

/// `job` on a thread with the stack that lowering and the evaluator need.
fn deep<T: Send>(job: impl FnOnce() -> T + Send) -> std::thread::Result<T> {
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(agl_interp::STACK_SIZE)
            .spawn_scoped(s, job)
            .expect("a thread")
            .join()
    })
}

/// Checks and lowers `source`.
pub fn lower(source: &str) -> Result<(agl_ir::Program, agl_interp::Limits), Found> {
    let src = PackageSource {
        manifest: "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n".into(),
        files: vec![("src/main.agl".into(), source.into())],
    };
    let (report, program) = deep(|| agl_check::lower_package(src))
        .map_err(|_| Found::new("panic", "the checker panicked"))?;
    let limits = report.limits;
    program.map(|p| (p, limits)).ok_or_else(|| {
        let mut wrong = report.internal.clone();
        for d in report.files.iter().flat_map(|f| &f.diagnostics) {
            let at = source.get(..d.span.start as usize).unwrap_or(source);
            let line = at.matches('\n').count();
            wrong.push(format!(
                "{}: {}\n    {}",
                d.code,
                d.message,
                source.lines().nth(line).unwrap_or_default().trim()
            ));
        }
        let first = wrong.first().cloned().unwrap_or_default();
        let key = first.split(':').next().unwrap_or_default();
        Found::new(
            format!("does not check: {key}"),
            format!("does not check:\n  {}", wrong.join("\n  ")),
        )
    })
}

/// Runs `program` in this process, with no heap limit (MS-5).
fn interpret(program: &agl_ir::Program, limits: agl_interp::Limits, seed: u64) -> Left {
    let limits = agl_interp::Limits {
        heap: usize::MAX,
        ..limits
    };
    let args = ARGS.map(String::from);
    let ran = deep(|| agl_interp::run_main_simulated(program, &args, limits, seed));
    match ran {
        Ok(end) => [end.status.to_string(), end.stderr, end.stdout, end.trace],
        Err(_) => [
            "panicked".into(),
            String::new(),
            String::new(),
            String::new(),
        ],
    }
}

/// A generated program ends, whatever its operations: one that trapped or
/// cannot go on would hide what comes after.
fn sound(left: &Left) -> Result<(), Found> {
    ended(left).map_err(|why| {
        let text = format!("the generator made a program that {why}");
        Found::new("generator", text)
    })
}

/// How a program ended that did not come to its last line.
fn ended(left: &Left) -> Result<(), String> {
    let [status, stderr, stdout, _] = left;
    if status == "0" && stdout.ends_with("#done\n") {
        return Ok(());
    }
    Err(format!("ends with {status}: {stderr}"))
}

/// Fails with the first file that differs between the two.
fn differ(who: &str, plain: &Left, got: &Left) -> Result<(), Found> {
    for ((file, want), got) in FILES.iter().zip(plain).zip(got) {
        if want != got {
            let line = want
                .lines()
                .zip(got.lines())
                .position(|(a, b)| a != b)
                .unwrap_or(want.lines().count().min(got.lines().count()));
            let at = |text: &str| text.lines().nth(line).unwrap_or("(ends)").to_string();
            return Err(Found::new(
                format!("{who} {file}"),
                format!(
                    "{file} differs at line {} between what was expected and {who}\n  expected: {}\n  {who}: {}",
                    line + 1,
                    at(want),
                    at(got)
                ),
            ));
        }
    }
    Ok(())
}

/// The report a sanitizer wrote of program `name`, which it takes away.
fn reported(name: &str, out: &Output) -> Option<Found> {
    let mut text = String::new();
    if let Some(files) = std::env::var_os(REPORTS).and_then(|d| std::fs::read_dir(d).ok()) {
        for file in files.flatten().map(|f| f.path()) {
            let named = file.file_name().unwrap_or_default().to_string_lossy();
            if named.contains(&format!(".{name}.")) {
                text += &std::fs::read_to_string(&file).unwrap_or_default();
                let _ = std::fs::remove_file(&file);
            }
        }
    }
    if text.is_empty() && out.status.code() != Some(REPORTED) {
        return None;
    }
    let what = text
        .split_once("Sanitizer: ")
        .map_or("", |(_, rest)| rest)
        .split([' ', '\n'])
        .next()
        .unwrap_or_default();
    Some(Found::new(format!("report {what}"), text))
}
