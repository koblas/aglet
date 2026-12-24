//! The process the interpreter runs in, as the real `Io` of `agl run`
//! reaches it (DOC-SPEC 3; design 586): the host's clock, sleeping,
//! standard output, the `Log` lines on standard error, the environment,
//! the platform, the operating system's entropy and the trusted TLS roots.
//! The only module of this crate that touches the
//! process; the simulated world never calls it.

pub(crate) mod fs;
pub(crate) mod net;
pub(crate) mod poll;
pub(crate) mod proc;
pub(crate) mod stdin;
pub(crate) mod tls;

use std::io::Write as _;

/// A run's host I/O under the real `Io` (design 844), made on first use:
/// the poller, and standard input once `read_line` reads it.
#[derive(Debug)]
pub(crate) struct Host {
    pub(crate) poller: poll::Poller,
    pub(crate) stdin: Option<stdin::Stdin>,
    /// Why a wait on the poller failed: every host waiter then wakes, and
    /// its call stops the run with an internal error.
    pub(crate) broken: Option<String>,
}

impl Host {
    pub(crate) fn new() -> std::io::Result<Self> {
        Ok(Host {
            poller: poll::Poller::new()?,
            stdin: None,
            broken: None,
        })
    }

    /// One step of `Console.read_line` on the process's standard input,
    /// opened on the first.
    pub(crate) fn read_line_step(&mut self) -> std::io::Result<stdin::Step> {
        if let Some(why) = &self.broken {
            return Err(std::io::Error::other(why.clone()));
        }
        let poller = &mut self.poller;
        let s = self.stdin.get_or_insert_with(|| {
            use std::os::fd::AsFd as _;
            match std::io::stdin().as_fd().try_clone_to_owned() {
                Ok(fd) => stdin::Stdin::open(std::fs::File::from(fd), poller),
                Err(_) => stdin::Stdin::ended(),
            }
        });
        s.step(poller)
    }
}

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

/// The operating system's entropy, which the real `Io`'s `Rand` reads
/// (decision AR-25): `/dev/urandom`, opened at the first draw, one output
/// a read of 8 bytes, little-endian. A read that fails is kept for
/// [`Entropy::failure`], and its output, 0, is not to be used (AR-26).
/// `EIO` on Linux and macOS alike.
const EIO: i32 = 5;

/// The seed of a program's tables under the real `Io`: 64 bits of the
/// system's entropy, and the clock and an address where it gives none, for
/// a program that uses no `Rand` must still start (design 962).
pub(crate) fn table_seed() -> u64 {
    seed_from(Entropy::new())
}

fn seed_from(mut source: Entropy) -> u64 {
    let word = source.next();
    if source.failed.is_none() {
        return word;
    }
    let clock = Wall::start().now() as u64;
    crate::hash::mix(clock, (&raw const source).addr() as u64)
}

#[derive(Debug)]
pub(crate) struct Entropy {
    path: &'static str,
    file: Option<std::io::BufReader<std::fs::File>>,
    failed: Option<std::io::Error>,
}

impl Entropy {
    pub(crate) fn new() -> Self {
        Entropy::at("/dev/urandom")
    }

    /// The source read from `path`: tests open one that is not there.
    pub(crate) fn at(path: &'static str) -> Self {
        Entropy {
            path,
            file: None,
            failed: None,
        }
    }

    /// The next output; 0, with nothing read, once a read has failed.
    pub(crate) fn next(&mut self) -> u64 {
        if self.failed.is_some() {
            return 0;
        }
        let mut word = [0u8; 8];
        match self.read(&mut word) {
            Ok(()) => u64::from_le_bytes(word),
            Err(e) => {
                self.failed = Some(e);
                0
            }
        }
    }

    /// Fills `buf`; `read_exact` reads again after a short or
    /// interrupted read. Buffered, so an output is not a system call. An
    /// end of input is reported as `EIO`, as `agl-rt` reports a read of
    /// nothing (AR-26).
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<()> {
        use std::io::Read as _;
        let file = match &mut self.file {
            Some(f) => f,
            None => self.file.insert(std::io::BufReader::with_capacity(
                4096,
                std::fs::File::open(self.path)?,
            )),
        };
        file.read_exact(buf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                std::io::Error::from_raw_os_error(EIO)
            } else {
                e
            }
        })
    }

    /// The report of a failed read, once: what `agl run` prints after
    /// `agl: ` before it stops with status 2 (decision AR-26).
    pub(crate) fn failure(&mut self) -> Option<String> {
        let e = self.failed.take()?;
        Some(format!(
            "cannot read entropy from the operating system: {e}"
        ))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entropy_gives_eight_fresh_bytes_an_output() {
        let mut e = Entropy::new();
        let (a, b) = (e.next(), e.next());
        assert!(e.failure().is_none());
        assert_ne!(a, b);
    }

    #[test]
    fn a_table_seed_needs_no_entropy() {
        let none = || seed_from(Entropy::at("/nonexistent/agl-entropy"));
        let (a, b) = (none(), none());
        assert!(a != 0 && a != b);
        assert_ne!(table_seed(), table_seed());
    }

    #[test]
    fn an_entropy_failure_is_reported_once_and_draws_nothing() {
        let mut e = Entropy::at("/nonexistent/agl-entropy");
        assert_eq!(e.next(), 0);
        assert_eq!(e.next(), 0);
        assert_eq!(
            e.failure().as_deref(),
            Some(
                "cannot read entropy from the operating system: No such file or directory (os error 2)"
            )
        );
        assert!(e.failure().is_none());
    }
}
