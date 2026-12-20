//! What `run_suite` and `build_suite` share.

pub mod tls;

use std::path::{Path, PathBuf};
use std::process::Command;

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
