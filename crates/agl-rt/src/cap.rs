//! The capabilities of the real `Io` a compiled program reaches (DOC-SPEC
//! 13, "Env", "Clock", "Log"; design 712), as `agl run` reaches them:
//! environment variables, the platform, a clock read as the wall time at
//! start plus the monotonic time since, sleeping, and `Log`'s JSON lines
//! on standard error (decision AR-4). libc `getenv`, `clock_gettime` and
//! `nanosleep` (BK-2).

use core::sync::atomic::{AtomicI64, Ordering};

#[cfg(not(test))]
use crate::Str;
#[cfg(not(test))]
use crate::sys::{alloc, bytes, cstr, die, err, free_raw, put, put_str};

/// `struct timespec` on 64-bit Linux and macOS.
#[repr(C)]
#[derive(Default)]
struct Timespec {
    sec: i64,
    nsec: i64,
}

unsafe extern "C" {
    fn clock_gettime(clock: i32, out: *mut Timespec) -> i32;
    fn nanosleep(req: *const Timespec, rem: *mut Timespec) -> i32;
}

const CLOCK_REALTIME: i32 = 0;
#[cfg(target_os = "macos")]
const CLOCK_MONOTONIC: i32 = 6;
#[cfg(not(target_os = "macos"))]
pub(crate) const CLOCK_MONOTONIC: i32 = 1;

const NS_PER_SEC: i64 = 1_000_000_000;

/// The wall time at start less the monotonic time then, in nanoseconds:
/// the monotonic time plus this is the `Instant` now.
static ORIGIN: AtomicI64 = AtomicI64::new(0);

/// 2000-01-01T00:00:00Z in nanoseconds since 1970: where the simulated
/// clock starts (`agl-interp` `world::EPOCH`).
pub(crate) const EPOCH: i64 = 946_684_800 * NS_PER_SEC;

/// The simulated clock (design 715): it moves only when no task is ready
/// and the scheduler jumps it to the earliest wake (DOC-SPEC 11).
static NOW: AtomicI64 = AtomicI64::new(EPOCH);

/// The monotonic time at the process entry, in nanoseconds: where
/// `Io.elapsed` counts from under the real `Io` (decision BK-58).
static START: AtomicI64 = AtomicI64::new(0);

/// Clock `clock` in nanoseconds, saturating.
fn read(clock: i32) -> i64 {
    let mut t = Timespec::default();
    // SAFETY: libc `clock_gettime` writes the `timespec` it is given.
    unsafe { clock_gettime(clock, &mut t) };
    t.sec.saturating_mul(NS_PER_SEC).saturating_add(t.nsec)
}

/// The host's monotonic time in nanoseconds, under a simulated `Io` too: what
/// a sleeping thread goes by.
pub(crate) fn monotonic() -> i64 {
    read(CLOCK_MONOTONIC)
}

/// A word that differs from one process to the next where the system gives
/// no entropy: both clocks.
#[cfg(not(test))]
pub(crate) fn moment() -> u64 {
    let (wall, mono) = (read(CLOCK_REALTIME), read(CLOCK_MONOTONIC));
    crate::hash::mix(wall.cast_unsigned(), mono.cast_unsigned())
}

/// Reads the wall time once, at the process entry, as `agl run`'s clock
/// does when the run starts.
pub(crate) fn start_clock() {
    let wall = read(CLOCK_REALTIME);
    let mono = monotonic();
    START.store(mono, Ordering::Relaxed);
    ORIGIN.store(wall.saturating_sub(mono), Ordering::Relaxed);
}

/// `Io.elapsed`: nanoseconds since the program started, as `agl run`
/// counts them (decision BK-58). The real `Io` counts on the monotonic
/// clock from the process entry, so it never goes back; the simulated one
/// from the virtual clock's start.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_elapsed() -> i64 {
    if crate::simulated() {
        return NOW.load(Ordering::Relaxed).saturating_sub(EPOCH);
    }
    read(CLOCK_MONOTONIC).saturating_sub(START.load(Ordering::Relaxed))
}

/// `Clock.now`: nanoseconds since 1970, never going back.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_clock_now() -> i64 {
    if crate::simulated() {
        return NOW.load(Ordering::Relaxed);
    }
    read(CLOCK_MONOTONIC).saturating_add(ORIGIN.load(Ordering::Relaxed))
}

/// `testing.advance`: the simulated clock moves `span` nanoseconds, not
/// negative, forward and nothing else happens (`World::advance`); false,
/// leaving it, past `Instant`'s range.
#[cfg(not(test))]
pub(crate) fn advance(span: i64) -> bool {
    match NOW.load(Ordering::Relaxed).checked_add(span.max(0)) {
        Some(to) => {
            NOW.fetch_max(to, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

/// The time `span` nanoseconds after `now`, a negative span counting as
/// none; `None` past `Instant`'s range.
pub(crate) fn wake_time(now: i64, span: i64) -> Option<i64> {
    now.checked_add(span.max(0))
}

/// Sleeps the worker until the clock reaches `wake`, as `agl run`'s
/// `wait_until` does under the real `Io` when no task is ready. Under the
/// simulated `Io` the clock jumps there instead, never back.
#[cfg(not(test))]
pub(crate) fn sleep_until(wake: i64) {
    if crate::simulated() {
        NOW.fetch_max(wake, Ordering::Relaxed);
        return;
    }
    loop {
        let left = wake.saturating_sub(agl_rt_clock_now());
        if left <= 0 {
            return;
        }
        let req = Timespec {
            sec: left / NS_PER_SEC,
            nsec: left % NS_PER_SEC,
        };
        // SAFETY: libc `nanosleep` reads `req`; an interrupted sleep
        // goes round again.
        unsafe { nanosleep(&req, core::ptr::null_mut()) };
    }
}

/// Whether no environment variable can be called `name`.
fn bad_name(name: &[u8]) -> bool {
    name.is_empty() || name.iter().any(|&b| b == b'=' || b == 0)
}

/// `Env.get`: environment variable `name` written to `out` as a new
/// string, true; false, with an empty `out`, when it is not set or no
/// variable can have that name. A value that is not UTF-8 stops the
/// program as `agl run` does (decision AR-9). The simulated environment
/// holds what `testing.env` set, any name included, as `agl test`'s does.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_env_get(out: *mut Str, name: *const Str) -> bool {
    put_str(out, core::ptr::null(), 0);
    let name = bytes(name);
    if crate::simulated() {
        return crate::sim::script::entry::env(name, out);
    }
    if bad_name(name) {
        return false;
    }
    let n = name.len();
    let c = alloc(n + 1);
    // SAFETY: `c` holds `n + 1` bytes; `name` does not overlap it.
    let v = unsafe {
        core::ptr::copy_nonoverlapping(name.as_ptr(), c, n);
        c.add(n).write(0);
        crate::getenv(c)
    };
    free_raw(c);
    if v.is_null() {
        return false;
    }
    let v = cstr(v);
    if !crate::utf8(v) {
        err(b"agl: environment variable `");
        err(name);
        err(b"` is not UTF-8\n");
        die(2);
    }
    crate::str_of(out, v);
    true
}

/// The host's `env.Os` and `env.Arch` as codes: Linux 0, macOS 1,
/// Windows 2; X64 0, Arm64 1; `None` for a host they do not name.
fn platform_codes() -> Option<(i32, i32)> {
    let os = if cfg!(target_os = "linux") {
        0
    } else if cfg!(target_os = "macos") {
        1
    } else if cfg!(target_os = "windows") {
        2
    } else {
        return None;
    };
    let arch = if cfg!(target_arch = "x86_64") {
        0
    } else if cfg!(target_arch = "aarch64") {
        1
    } else {
        return None;
    };
    Some((os, arch))
}

/// `Env.platform`: the host's OS and architecture codes, as
/// [`platform_codes`] gives them. A host they do not name is not built,
/// as under `agl run` (decision AR-16).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_platform(os: *mut i32, arch: *mut i32) {
    // The simulated `Io` reports Linux on X64 (DOC-SPEC 13 "Platform."),
    // or what `testing.platform` set.
    let codes = if crate::simulated() {
        Some(crate::sim::script::entry::platform().unwrap_or((0, 0)))
    } else {
        platform_codes()
    };
    let Some((o, a)) = codes else {
        err(b"agl: `Env.platform` on a host that `env.Os` and `env.Arch` do not name is not built yet (decision AR-16)\n");
        die(2);
    };
    // SAFETY: the emitted code passes two `i32` slots.
    unsafe {
        os.write(o);
        arch.write(a);
    }
}

/// Writes `s` as a JSON string through `out`, escaped as `agl run`'s
/// `Log` lines are: `"`, `\`, `\n`, `\r`, `\t` by name, other bytes below
/// 0x20 as `\u00xx`, everything else as it is.
fn json_str(s: &[u8], out: &mut impl FnMut(&[u8])) {
    let hex = |n: u8| if n < 10 { b'0' + n } else { b'a' + n - 10 };
    out(b"\"");
    let mut from = 0;
    for (i, &b) in s.iter().enumerate() {
        let esc: &[u8] = match b {
            b'"' => b"\\\"",
            b'\\' => b"\\\\",
            b'\n' => b"\\n",
            b'\r' => b"\\r",
            b'\t' => b"\\t",
            0..0x20 => &[b'\\', b'u', b'0', b'0', hex(b >> 4), hex(b & 0xf)],
            _ => continue,
        };
        out(s.get(from..i).unwrap_or_default());
        out(esc);
        from = i + 1;
    }
    out(s.get(from..).unwrap_or_default());
    out(b"\"");
}

/// One `Log` line (decision SM-7): `level`, `message`, then each field
/// pair in order, each written by `out`.
fn log_line<'a>(
    level: &[u8],
    message: &[u8],
    fields: impl Iterator<Item = (&'a [u8], &'a [u8])>,
    out: &mut impl FnMut(&[u8]),
) {
    out(b"{\"level\":");
    json_str(level, out);
    out(b",\"message\":");
    json_str(message, out);
    for (k, v) in fields {
        out(b",");
        json_str(k, out);
        out(b":");
        json_str(v, out);
    }
    out(b"}\n");
}

/// Bytes gathered for one write to standard error.
#[cfg(not(test))]
struct Line {
    buf: [u8; 512],
    len: usize,
}

#[cfg(not(test))]
impl Line {
    fn push(&mut self, b: &[u8]) {
        if self.len + b.len() > self.buf.len() {
            self.flush();
        }
        match self.buf.get_mut(self.len..self.len + b.len()) {
            Some(room) => {
                room.copy_from_slice(b);
                self.len += b.len();
            }
            None => {
                put(2, b);
            }
        }
    }

    fn flush(&mut self) {
        put(2, self.buf.get(..self.len).unwrap_or_default());
        self.len = 0;
    }
}

/// One `Log` line of `message` at `level` with the field `pairs` in
/// order, as [`agl_rt_log`] writes it.
#[cfg(not(test))]
pub(crate) fn log_pairs(level: &[u8], message: &[u8], pairs: &[(&[u8], &[u8])]) {
    write_log(|out| log_line(level, message, pairs.iter().copied(), &mut |b| out(b)));
}

/// Writes the log line `each` gives, piece by piece, to standard error;
/// in a test build keeps it whole, without its newline, in the world's
/// log lines instead (BK-104).
#[cfg(not(test))]
fn write_log(each: impl FnOnce(&mut dyn FnMut(&[u8]))) {
    if crate::testing() {
        let mut g = crate::grow::Grow::new();
        each(&mut |b| g.extend(b));
        let s = g.as_slice();
        crate::sim::script::entry::keep_log(s.strip_suffix(b"\n").unwrap_or(s));
        g.free();
        return;
    }
    let _whole = crate::lines();
    let mut line = Line {
        buf: [0; 512],
        len: 0,
    };
    each(&mut |b| line.push(b));
    line.flush();
}

/// `Log` at `level`: one JSON object a line on standard error (decision
/// AR-4). `fields`, when not null, is a list of `(String, String)` pairs
/// `esize` bytes apart. A failed write is dropped, as under `agl run`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_log(level: *const u8, message: *const Str, fields: *mut u8, esize: i64) {
    let n = if fields.is_null() {
        0
    } else {
        crate::list::len(fields)
    };
    let esize = usize::try_from(esize).unwrap_or(0);
    let pairs = (0..n).map(|i| {
        let e = crate::list::at(fields, esize, i);
        let k = e.cast::<Str>();
        // SAFETY: a `(String, String)` element holds two `Str`s in a row.
        let v = unsafe { k.add(1) };
        (bytes(k), bytes(v))
    });
    write_log(|out| log_line(cstr(level), bytes(message), pairs, &mut |b| out(b)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(level: &str, message: &str, fields: &[(&str, &str)]) -> String {
        let mut out = Vec::new();
        let pairs = fields.iter().map(|(k, v)| (k.as_bytes(), v.as_bytes()));
        log_line(level.as_bytes(), message.as_bytes(), pairs, &mut |b| {
            out.extend_from_slice(b)
        });
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_log_line_escapes_as_agl_run_does() {
        assert_eq!(
            line("info", "q\" b\\ t\t n\n r\r \u{1}é", &[("k\"", "v")]),
            "{\"level\":\"info\",\"message\":\"q\\\" b\\\\ t\\t n\\n r\\r \\u0001é\",\"k\\\"\":\"v\"}\n"
        );
        assert_eq!(
            line("warn", "", &[]),
            "{\"level\":\"warn\",\"message\":\"\"}\n"
        );
    }

    #[test]
    fn a_name_no_variable_can_have_is_unset() {
        assert!(bad_name(b""));
        assert!(bad_name(b"A=B"));
        assert!(bad_name(b"A\0"));
        assert!(!bad_name(b"HOME"));
    }

    #[test]
    fn a_sleep_past_the_last_instant_is_refused() {
        assert_eq!(wake_time(10, -5), Some(10));
        assert_eq!(wake_time(i64::MAX - 1, 1), Some(i64::MAX));
        assert_eq!(wake_time(i64::MAX, 1), None);
    }

    #[test]
    fn the_clock_does_not_go_back() {
        start_clock();
        let a = read(CLOCK_MONOTONIC);
        let b = read(CLOCK_MONOTONIC);
        assert!(b >= a);
        assert!(ORIGIN.load(Ordering::Relaxed) > 0);
    }

    #[test]
    fn this_host_has_platform_codes() {
        assert!(platform_codes().is_some());
    }
}
