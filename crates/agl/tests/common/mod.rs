//! What `run_suite` and `build_suite` share.

pub mod tls;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command};
use std::thread::JoinHandle;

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
