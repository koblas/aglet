//! The process the interpreter runs in, as the real `Io` of `agl run`
//! reaches it (DOC-SPEC 3; design 586): the host's clock, sleeping,
//! standard output, the `Log` lines on standard error, the environment
//! and the platform. The only module of this crate that touches the
//! process; the simulated world never calls it.

use std::io::Write as _;

/// The host's clock: the wall time when the run started, and a monotonic
/// clock since then, so the time it gives never goes back.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Wall {
    origin: i128,
    at: std::time::Instant,
}

impl Wall {
    pub(crate) fn start() -> Self {
        let origin = match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i128::try_from(d.as_nanos()).unwrap_or(0),
            Err(e) => i128::try_from(e.duration().as_nanos()).map_or(0, |n| -n),
        };
        Wall {
            origin,
            at: std::time::Instant::now(),
        }
    }

    /// Nanoseconds since 1970 now.
    pub(crate) fn now(&self) -> i128 {
        let gone = i128::try_from(self.at.elapsed().as_nanos()).unwrap_or(i128::MAX);
        self.origin.saturating_add(gone)
    }

    /// Sleeps the host thread until [`Wall::now`] reaches `to`.
    pub(crate) fn sleep_until(&self, to: i128) {
        loop {
            let left = to.saturating_sub(self.now());
            if left <= 0 {
                return;
            }
            std::thread::sleep(std::time::Duration::from_nanos(
                u64::try_from(left).unwrap_or(u64::MAX),
            ));
        }
    }
}

/// Writes `line` and a newline to standard output, flushed.
pub(crate) fn print_line(line: &str) -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    out.write_all(line.as_bytes())?;
    out.write_all(b"\n")?;
    out.flush()
}

/// Writes `line` and a newline to standard error, flushed. A failed write
/// is dropped: standard error carries no output of the program's.
pub(crate) fn log_line(line: &str) {
    let mut err = std::io::stderr().lock();
    let _ = err
        .write_all(line.as_bytes())
        .and_then(|()| err.write_all(b"\n"))
        .and_then(|()| err.flush());
}

/// Environment variable `name`: `None` when it is not set, or when no
/// variable can have that name; `Some(Err(()))` when its value is not
/// UTF-8.
pub(crate) fn env_var(name: &str) -> Option<Result<String, ()>> {
    if name.is_empty() || name.contains(['=', '\0']) {
        return None;
    }
    std::env::var_os(name).map(|v| v.into_string().map_err(drop))
}

/// The host's operating system and architecture, as Rust names them
/// (`linux`, `aarch64`…).
pub(crate) fn platform() -> (&'static str, &'static str) {
    (std::env::consts::OS, std::env::consts::ARCH)
}
