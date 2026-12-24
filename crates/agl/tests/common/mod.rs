//! What `run_suite` and `build_suite` share.

pub mod counts;
pub mod tls;

use std::io::ErrorKind;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::process::{ChildStdin, Command};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Held standard input that a case gives only once its program has
/// printed a line (AR-80): the case's `stdin-after` line, the pipe and
/// `stdin-hold`'s bytes.
pub type Late = (Vec<u8>, ChildStdin, Vec<u8>);

/// The held standard input `w` of `case` (AR-21), split by its
/// `stdin-after` file (AR-80): written `hold` now and returned, or, with
/// that file, handed back as a [`Late`] for [`drain`] to write.
pub fn hold_stdin(
    case: &Path,
    w: Option<ChildStdin>,
    hold: &[u8],
) -> (Option<ChildStdin>, Option<Late>) {
    let Some(mut w) = w else {
        return (None, None);
    };
    match std::fs::read(case.join("stdin-after")) {
        Ok(line) => (None, Some((line, w, hold.to_vec()))),
        Err(_) => {
            let _ = w.write_all(hold);
            (Some(w), None)
        }
    }
}

/// Reads `r` to its end on a thread of its own. With `late`, writes its
/// bytes to its pipe once what was read holds its line (AR-80), and keeps
/// the pipe open until `r` ends.
pub fn drain(r: Option<Box<dyn Read + Send>>, late: Option<Late>) -> JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let Some(mut r) = r else {
            return buf;
        };
        let mut late = late;
        let mut chunk = [0u8; 4096];
        loop {
            let n = match r.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            buf.extend_from_slice(chunk.get(..n).unwrap_or_default());
            if let Some((line, w, bytes)) = late.as_mut()
                && !line.is_empty()
                && buf.windows(line.len()).any(|x| x == line.as_slice())
            {
                let _ = w.write_all(bytes);
                line.clear();
            }
        }
        drop(late);
        buf
    })
}

/// Gives `cmd` the loopback TLS server's variables when `case` holds a
/// `tls` file (AR-67): its ports, and the test root as `SSL_CERT_FILE`,
/// or as `SSL_CERT_DIR` alone when the file reads `cert-dir`. Call it
/// before applying the case's `env` lines, so they override.
pub fn tls_env(cmd: &mut Command, case: &Path) {
    let Ok(mode) = std::fs::read_to_string(case.join("tls")) else {
        return;
    };
    let e = tls::env();
    match mode.trim() {
        "" => cmd.env("SSL_CERT_FILE", &e.cert_file),
        "cert-dir" => cmd.env("SSL_CERT_DIR", &e.cert_dir),
        other => panic!(
            "{}/tls: `{other}` is neither empty nor `cert-dir`",
            case.display()
        ),
    };
    for (k, v) in &e.ports {
        cmd.env(k, v);
    }
}

/// A case holding a `scratch` file runs in a fresh copy of itself, with
/// its `links` file's `name -> target` lines made symbolic links, removed
/// after (decision AR-33), so a run's writes never reach the repository or
/// another run.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// The copy of `case` for `suite`, or `None` when it holds no `scratch`
    /// file.
    pub fn of(case: &Path, suite: &str) -> Option<Scratch> {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if !case.join("scratch").exists() {
            return None;
        }
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = case.file_name().unwrap().to_string_lossy();
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("{suite}-{}-{name}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut todo = vec![(case.to_path_buf(), dir.clone())];
        while let Some((from, to)) = todo.pop() {
            std::fs::create_dir_all(&to).unwrap();
            for e in std::fs::read_dir(&from).unwrap().flatten() {
                let (f, t) = (e.path(), to.join(e.file_name()));
                if f.is_dir() {
                    todo.push((f, t));
                } else {
                    std::fs::copy(&f, &t).unwrap();
                }
            }
        }
        let links = std::fs::read_to_string(case.join("links")).unwrap_or_default();
        for line in links.lines().filter(|l| !l.is_empty()) {
            let (at, target) = line
                .split_once(" -> ")
                .unwrap_or_else(|| panic!("{name}/links: `{line}` is not `name -> target`"));
            std::os::unix::fs::symlink(target, dir.join(at)).unwrap();
        }
        Some(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// `cmd` started. An executable another thread has just linked can still
/// be open for writing in a child that thread forked meanwhile, and
/// Linux then refuses to run it with `ETXTBSY` (rust-lang/rust#114554):
/// that refusal is retried a few times, after a short sleep.
pub fn spawn(cmd: &mut Command) -> Child {
    let mut wait = Duration::from_millis(10);
    for _ in 0..6 {
        match cmd.spawn() {
            Err(e) if e.kind() == ErrorKind::ExecutableFileBusy => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            started => return started.expect("spawn"),
        }
    }
    cmd.spawn().expect("spawn")
}

/// How long a build or a built program may run before it is killed and
/// the case fails, so a miscompiled loop cannot hang the suite. As long as
/// `gen_suite`'s, since CI also runs them under a sanitizer.
pub const DEADLINE: Duration = Duration::from_secs(60);

/// `cmd`'s output, or `None` when it ran past [`DEADLINE`] and was killed.
/// With `stdin`, the program gets that case's standard input as
/// `run_suite` gives `agl run` (AR-21): the `stdin` file, a pipe holding
/// `stdin-hold`'s bytes (written once its stdout holds the `stdin-after`
/// line, AR-80) and kept open until it exits, or the case's own
/// directory with a `stdin-dir` file; else `/dev/null`.
pub fn output_within(mut cmd: Command, stdin: Option<&Path>) -> Option<Output> {
    let hold = stdin.and_then(|c| std::fs::read(c.join("stdin-hold")).ok());
    if hold.is_some() {
        cmd.stdin(Stdio::piped());
    } else if let Some(f) = stdin.and_then(|c| std::fs::File::open(c.join("stdin")).ok()) {
        cmd.stdin(Stdio::from(f));
    } else if let Some(c) = stdin.filter(|c| c.join("stdin-dir").exists()) {
        cmd.stdin(Stdio::from(
            std::fs::File::open(c).expect("open the case's directory"),
        ));
    } else {
        // Never the test process's own: a read would wait on a terminal.
        cmd.stdin(Stdio::null());
    }
    let mut child = spawn(cmd.stdout(Stdio::piped()).stderr(Stdio::piped()));
    // Held until the program exits: its reads never see the end.
    let (held, late) = hold_stdin(
        stdin.unwrap_or(Path::new("")),
        child.stdin.take(),
        hold.as_deref().unwrap_or_default(),
    );
    let out = drain(child.stdout.take().map(|r| Box::new(r) as _), late);
    let err = drain(child.stderr.take().map(|r| Box::new(r) as _), None);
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
    drop(held);
    Some(Output {
        status,
        stdout: out.join().expect("stdout reader"),
        stderr: err.join().expect("stderr reader"),
    })
}
