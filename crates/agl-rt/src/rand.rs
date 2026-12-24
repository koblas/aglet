//! `Rand` and the `rand.Secure` over it, and `rand.Seeded` (DOC-SPEC 12
//! SplitMix64, DOC-SPEC 13 `std.rand`; designs 736-build-sim-rand, 845).
//! Under the simulated `Io`, one SplitMix64 stream seeded with
//! [`crate::seed`], apart from the scheduler's (SD-2), shared by every
//! task of the single-threaded world (SIM-7); draws are not traced. Under
//! the real `Io`, the operating system's entropy, 8 bytes an output
//! (AR-25). Each draw maps outputs to values as `agl-interp`'s
//! `world::Draw` and `natives/rand.rs` do, so both builds print the same
//! values for a seed (BK-35).

#[cfg(not(test))]
use crate::Str;
#[cfg(not(test))]
use crate::count::text_buf;
#[cfg(not(test))]
use crate::list;
#[cfg(not(test))]
use crate::sys::{out_of_memory, put_str};
#[cfg(not(test))]
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// SplitMix64, `agl-interp`'s `world::SplitMix64` line for line.
pub(crate) struct Gen(u64);

impl Gen {
    pub(crate) const fn new(seed: u64) -> Self {
        Gen(seed)
    }
}

impl Draw for Gen {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// A source of 64-bit outputs and how every draw maps them to values,
/// as `agl-interp`'s `world::Draw` does (DOC-SPEC 12), shared by the
/// seeded streams and the operating system's entropy.
pub(crate) trait Draw {
    /// The next output.
    fn next(&mut self) -> u64;

    /// An integer in `low..=high` (decision SM-4), unbiased by rejection:
    /// an output at or above the largest multiple of the span below 2^64
    /// is drawn again. `None`, with no draw, when `low > high`.
    fn int(&mut self, low: i64, high: i64) -> Option<i64> {
        if low > high {
            return None;
        }
        let span = u128::try_from(i128::from(high) - i128::from(low)).ok()? + 1;
        let zone = (1u128 << 64) - (1u128 << 64) % span;
        let x = loop {
            let x = u128::from(self.next());
            if x < zone {
                break x;
            }
        };
        i64::try_from(i128::from(low) + i128::try_from(x % span).ok()?).ok()
    }

    /// A float in `0.0..1.0`: the top 53 bits of the next output.
    fn float(&mut self) -> f64 {
        // reason: 53 bits convert to `f64` exactly.
        #[allow(clippy::cast_precision_loss)]
        let top = (self.next() >> 11) as f64;
        top * (1.0 / 9_007_199_254_740_992.0)
    }

    /// The low bit of one output (decision RN-3).
    fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// An index below `len`, drawn as `int(0, len - 1)`; `None`, with no
    /// draw, when `len` is 0 (decision RN-4).
    fn index(&mut self, len: usize) -> Option<usize> {
        let last = i64::try_from(len.checked_sub(1)?).ok()?;
        self.int(0, last).and_then(|n| usize::try_from(n).ok())
    }

    /// Fisher–Yates from the end over `len` items: each `i` from `len - 1`
    /// down to 1 swaps with `int(0, i)` (decision RN-4).
    fn shuffle(&mut self, len: usize, mut swap: impl FnMut(usize, usize)) {
        for i in (1..len).rev() {
            if let Some(j) = self.index(i + 1) {
                swap(i, j);
            }
        }
    }

    /// `count` bytes to `put`: successive outputs, little-endian, the
    /// rest of the last output dropped.
    fn bytes(&mut self, count: usize, put: &mut dyn FnMut(u8)) {
        let mut left = count;
        while left > 0 {
            let take = left.min(8);
            for b in self.next().to_le_bytes().iter().take(take) {
                put(*b);
            }
            left -= take;
        }
    }

    /// `n` bytes as lower-case hex, two digits a byte.
    fn hex(&mut self, n: usize, put: &mut dyn FnMut(u8)) {
        self.bytes(n, &mut |b| {
            put(hex_digit(b >> 4));
            put(hex_digit(b & 15));
        });
    }

    /// `n` bytes as URL-safe base64 with no padding (decision RN-7).
    fn token(&mut self, n: usize, put: &mut dyn FnMut(u8)) {
        let (mut acc, mut k) = (0u32, 0u32);
        self.bytes(n, &mut |b| {
            acc = (acc << 8) | u32::from(b);
            k += 1;
            if k == 3 {
                for shift in [18, 12, 6, 0] {
                    put(b64_digit(acc >> shift));
                }
                (acc, k) = (0, 0);
            }
        });
        let shifts: &[u32] = match k {
            1 => {
                acc <<= 16;
                &[18, 12]
            }
            2 => {
                acc <<= 8;
                &[18, 12, 6]
            }
            _ => &[],
        };
        for shift in shifts {
            put(b64_digit(acc >> shift));
        }
    }

    /// A version 4 UUID from 16 bytes, lower case (RFC 9562).
    fn uuid(&mut self) -> [u8; UUID_LEN] {
        let mut raw = [0u8; 16];
        let mut at = 0;
        self.bytes(16, &mut |b| {
            if let Some(s) = raw.get_mut(at) {
                *s = b;
            }
            at += 1;
        });
        if let Some(b) = raw.get_mut(6) {
            *b = 0x40 | (*b & 0x0f);
        }
        if let Some(b) = raw.get_mut(8) {
            *b = 0x80 | (*b & 0x3f);
        }
        let mut out = [b'-'; UUID_LEN];
        let mut at = 0;
        for (k, x) in raw.iter().enumerate() {
            if matches!(k, 4 | 6 | 8 | 10) {
                at += 1;
            }
            for d in [x >> 4, x & 15] {
                if let Some(s) = out.get_mut(at) {
                    *s = hex_digit(d);
                }
                at += 1;
            }
        }
        out
    }
}

/// The bytes of a UUID's text.
pub(crate) const UUID_LEN: usize = 36;

/// Hex digit `d` (below 16), lower case.
fn hex_digit(d: u8) -> u8 {
    if d < 10 { b'0' + d } else { b'a' + (d - 10) }
}

/// The URL-safe base64 digit of the low six bits of `v`.
fn b64_digit(v: u32) -> u8 {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    DIGITS.get((v & 63) as usize).copied().unwrap_or(b'A')
}

/// The length of `token(n)`'s text: four digits for each whole three
/// bytes, then two or three for a remainder of one or two; `None` past
/// `usize`.
pub(crate) fn token_len(n: usize) -> Option<usize> {
    let tail = match n % 3 {
        0 => 0,
        1 => 2,
        _ => 3,
    };
    (n / 3).checked_mul(4)?.checked_add(tail)
}

/// A count the checker proved `Natural` or `Positive`, as a `usize`.
#[cfg(not(test))]
fn count(n: i64) -> usize {
    usize::try_from(n).unwrap_or(0)
}

/// The world's stream: its state, and whether it has been seeded yet.
#[cfg(not(test))]
static STATE: AtomicU64 = AtomicU64::new(0);
#[cfg(not(test))]
static SEEDED: AtomicBool = AtomicBool::new(false);

/// The `Rand` a draw reads: the simulated world's stream, or the
/// operating system's entropy (decision AR-25).
#[cfg(not(test))]
enum Source {
    Sim(Gen),
    Host,
}

#[cfg(not(test))]
impl Draw for Source {
    fn next(&mut self) -> u64 {
        match self {
            Source::Sim(g) => g.next(),
            Source::Host => host_next(),
        }
    }
}

/// Runs `draw` on the world's `Rand`. Simulated, that is the world's
/// stream, seeded with [`crate::seed`] at the first draw, and its new
/// state is kept; real, the operating system's entropy, which holds no
/// state.
#[cfg(not(test))]
fn draw<T>(draw: impl FnOnce(&mut Source) -> T) -> T {
    if !crate::simulated() {
        return draw(&mut Source::Host);
    }
    if !SEEDED.swap(true, Ordering::Relaxed) {
        STATE.store(crate::seed(), Ordering::Relaxed);
    }
    let mut g = Source::Sim(Gen::new(STATE.load(Ordering::Relaxed)));
    let out = draw(&mut g);
    if let Source::Sim(g) = g {
        STATE.store(g.0, Ordering::Relaxed);
    }
    out
}

#[cfg(all(not(test), target_os = "macos"))]
unsafe extern "C" {
    fn arc4random_buf(buf: *mut u8, n: usize);
}

#[cfg(all(not(test), not(target_os = "macos")))]
unsafe extern "C" {
    fn getrandom(buf: *mut u8, n: usize, flags: u32) -> isize;
}

unsafe extern "C" {
    fn strerror(e: i32) -> *const core::ffi::c_char;
}

/// One output of the operating system's entropy: 8 bytes, little-endian
/// (decision AR-25). When the system gives none, the program stops with
/// status 2 and the reason, as `agl run` does (decision AR-26); never a
/// seeded stand-in (INV-11).
#[cfg(not(test))]
fn host_next() -> u64 {
    let mut word = [0u8; 8];
    if let Err(e) = fill(&mut word, os_read) {
        report_no_entropy(e, &mut crate::sys::err);
        crate::sys::die(2);
    }
    u64::from_le_bytes(word)
}

/// 64 bits of the operating system's entropy, or `None` when it gives none.
#[cfg(not(test))]
pub(crate) fn entropy() -> Option<u64> {
    let mut word = [0u8; 8];
    fill(&mut word, os_read).ok()?;
    Some(u64::from_le_bytes(word))
}

/// Reads entropy into `buf`: how many bytes, or the `errno`.
#[cfg(all(not(test), target_os = "macos"))]
fn os_read(buf: &mut [u8]) -> Result<usize, i32> {
    // SAFETY: `buf` is a live slice of `buf.len()` bytes; the call
    // fills them all and cannot fail.
    unsafe { arc4random_buf(buf.as_mut_ptr(), buf.len()) };
    Ok(buf.len())
}

/// Reads entropy into `buf`: how many bytes, or the `errno`.
#[cfg(all(not(test), not(target_os = "macos")))]
fn os_read(buf: &mut [u8]) -> Result<usize, i32> {
    // SAFETY: `buf` is a live slice of `buf.len()` bytes.
    let n = unsafe { getrandom(buf.as_mut_ptr(), buf.len(), 0) };
    usize::try_from(n).map_err(|_| crate::sys::errno())
}

/// `EIO`, for a read that gives no bytes and no `errno`.
const EIO: i32 = 5;

/// Fills `buf` by `read`, which reads into the bytes still empty: again
/// after `EINTR` and after a short read. The `errno` of any other
/// failure, and `EIO` for a read of nothing.
fn fill(buf: &mut [u8], mut read: impl FnMut(&mut [u8]) -> Result<usize, i32>) -> Result<(), i32> {
    let mut at = 0;
    while let Some(rest) = buf.get_mut(at..).filter(|r| !r.is_empty()) {
        match read(rest) {
            Ok(0) => return Err(EIO),
            Ok(n) => at += n,
            Err(crate::EINTR) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Writes to `put` the report of `errno` `e` that stops a program with
/// no entropy, word for word as `agl run` writes it (decision AR-26).
fn report_no_entropy(e: i32, put: &mut dyn FnMut(&[u8])) {
    put(b"agl: cannot read entropy from the operating system: ");
    // SAFETY: libc `strerror` gives a NUL-terminated string.
    let why = unsafe { core::ffi::CStr::from_ptr(strerror(e)) };
    put(why.to_bytes());
    put(b" (os error ");
    let mut buf = [0u8; 24];
    let start = crate::decimal(u64::from(e.unsigned_abs()), e < 0, &mut buf);
    put(buf.get(start..).unwrap_or_default());
    put(b")\n");
}

/// Writes a new string of `len` bytes, which `fill` hands out, to `out`.
/// A length past `usize` stops the program as a failed allocation does
/// (BK-24).
#[cfg(not(test))]
fn text(out: *mut Str, len: Option<usize>, fill: impl FnOnce(&mut dyn FnMut(u8))) {
    let Some(n) = len else {
        out_of_memory();
    };
    let p = text_buf(n);
    // SAFETY: `p` is a fresh buffer of `n` bytes.
    let buf = unsafe { core::slice::from_raw_parts_mut(p, n) };
    let mut at = 0;
    fill(&mut |b| {
        if let Some(s) = buf.get_mut(at) {
            *s = b;
            at += 1;
        }
    });
    put_str(out, p, n);
}

/// Runs `draw` on the `rand.Seeded` whose state is `state`, and keeps its
/// new state there (decision BK-79).
fn seeded<T>(state: &mut i64, draw: impl FnOnce(&mut Gen) -> T) -> T {
    let mut g = Gen::new(state.cast_unsigned());
    let out = draw(&mut g);
    *state = g.0.cast_signed();
    out
}

/// The `Seeded` state the emitted code passes the address of.
#[cfg(not(test))]
fn state<'a>(p: *mut i64) -> &'a mut i64 {
    // SAFETY: the emitted code passes the receiver's live `i64` slot,
    // which nothing else reads or writes during the draw.
    unsafe { &mut *p }
}

/// An `int` draw's result written to `out`: false, with nothing written,
/// for `None` (`low > high`).
#[cfg(not(test))]
fn put_int(n: Option<i64>, out: *mut i64) -> bool {
    let Some(n) = n else {
        return false;
    };
    // SAFETY: the emitted code passes a slot for an `i64`.
    unsafe { out.write(n) };
    true
}

/// A drawn index as the emitted code reads it: -1 for none.
#[cfg(not(test))]
fn index_of(i: Option<usize>) -> i64 {
    i.and_then(|i| i64::try_from(i).ok()).unwrap_or(-1)
}

/// Shuffles list `l`, a fresh copy with one owner, of elements `esize`
/// bytes apart, in place, drawing from `g`.
#[cfg(not(test))]
fn shuffle_list(g: &mut impl Draw, l: *mut u8, esize: i64) {
    let es = count(esize);
    let len = list::len(l);
    g.shuffle(len, |i, j| {
        if i != j {
            // SAFETY: `i` and `j` are distinct elements below `len`.
            unsafe {
                core::ptr::swap_nonoverlapping(list::at(l, es, i), list::at(l, es, j), es);
            }
        }
    });
}

/// `Secure.int(low, high)`: false, with no draw, when `low > high`, for
/// the emitted code to trap `Contract` (decision SM-15).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_int(low: i64, high: i64, out: *mut i64) -> bool {
    put_int(draw(|g| g.int(low, high)), out)
}

/// One output of the world's stream: `Seeded.from_entropy`'s state
/// (decisions RN-2, SIM-30).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_next() -> i64 {
    draw(Source::next).cast_signed()
}

/// `Seeded.int(low, high)` on the state at `s`: false, with the state
/// left, when `low > high` (decision SM-15).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_int(s: *mut i64, low: i64, high: i64, out: *mut i64) -> bool {
    put_int(seeded(state(s), |g| g.int(low, high)), out)
}

/// `Seeded.float()` on the state at `s`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_float(s: *mut i64) -> f64 {
    seeded(state(s), Gen::float)
}

/// `Seeded.bool()` on the state at `s`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_bool(s: *mut i64) -> bool {
    seeded(state(s), Gen::bool)
}

/// `Seeded.split()` on the state at `s`: the child's state, the next
/// output (decision RN-5).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_next(s: *mut i64) -> i64 {
    seeded(state(s), Gen::next).cast_signed()
}

/// `Seeded.bytes(count)` on the state at `s`, written to `out`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_bytes(out: *mut Str, s: *mut i64, n: i64) {
    let n = count(n);
    text(out, Some(n), |put| seeded(state(s), |g| g.bytes(n, put)));
}

/// The index `Seeded.pick` takes from a list of `len` items, on the
/// state at `s`; -1, with no draw, for an empty list (decision RN-4).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_index(s: *mut i64, len: i64) -> i64 {
    index_of(seeded(state(s), |g| g.index(count(len))))
}

/// `Seeded.shuffle` on the state at `s`: as [`agl_rt_rand_shuffle`].
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_seeded_shuffle(s: *mut i64, l: *mut u8, esize: i64) {
    seeded(state(s), |g| shuffle_list(g, l, esize));
}

/// `string.debug` of a `Seeded` of state `s`: the call that rebuilds it,
/// `rand.Seeded.from(<s>)` (decision RN-8).
fn debug_text(s: i64, buf: &mut [u8; 48]) -> usize {
    const OPEN: &[u8] = b"rand.Seeded.from(";
    let mut digits = [0u8; 24];
    let at = crate::decimal(s.unsigned_abs(), s < 0, &mut digits);
    let mut n = 0;
    for b in OPEN
        .iter()
        .chain(digits.get(at..).unwrap_or_default())
        .chain(b")")
    {
        if let Some(slot) = buf.get_mut(n) {
            *slot = *b;
            n += 1;
        }
    }
    n
}

/// `string.debug` of a `Seeded` of state `s`, written to `out` as a new
/// string.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_debug_seeded(out: *mut Str, s: i64) {
    let mut buf = [0u8; 48];
    let n = debug_text(s, &mut buf);
    crate::str_of(out, buf.get(..n).unwrap_or_default());
}

/// `Secure.float()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_float() -> f64 {
    draw(Source::float)
}

/// `Secure.bool()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_bool() -> bool {
    draw(Source::bool)
}

/// `Rand.bytes(count)` and `Secure.bytes(count)`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_bytes(out: *mut Str, n: i64) {
    let n = count(n);
    text(out, Some(n), |put| draw(|g| g.bytes(n, put)));
}

/// `Secure.hex(bytes)`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_hex(out: *mut Str, n: i64) {
    let n = count(n);
    text(out, n.checked_mul(2), |put| draw(|g| g.hex(n, put)));
}

/// `Secure.token(bytes)`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_token(out: *mut Str, n: i64) {
    let n = count(n);
    text(out, token_len(n), |put| draw(|g| g.token(n, put)));
}

/// `Secure.uuid()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_uuid(out: *mut Str) {
    let u = draw(Source::uuid);
    text(out, Some(UUID_LEN), |put| u.iter().for_each(|b| put(*b)));
}

/// The index `Secure.pick` takes from a list of `len` items; -1, with
/// no draw, for an empty list (decision RN-4).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_index(len: i64) -> i64 {
    index_of(draw(|g| g.index(count(len))))
}

/// `Secure.shuffle`: shuffles list `l`, a fresh copy with one owner, of
/// elements `esize` bytes apart, in place.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_shuffle(l: *mut u8, esize: i64) {
    draw(|g| shuffle_list(g, l, esize));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(g: &mut Gen, n: usize) -> Vec<u8> {
        let mut v = Vec::new();
        g.bytes(n, &mut |b| v.push(b));
        v
    }

    fn text(g: &mut Gen, f: fn(&mut Gen, usize, &mut dyn FnMut(u8)), n: usize) -> String {
        let mut v = Vec::new();
        f(g, n, &mut |b| v.push(b));
        String::from_utf8(v).unwrap()
    }

    #[test]
    fn fill_reads_again_after_eintr_and_short_reads() {
        let mut calls = 0;
        let mut buf = [0u8; 8];
        let got = fill(&mut buf, |rest| {
            calls += 1;
            match calls {
                1 => Err(crate::EINTR),
                2 => {
                    rest[..3].fill(1);
                    Ok(3)
                }
                _ => {
                    rest.fill(2);
                    Ok(rest.len())
                }
            }
        });
        assert_eq!(got, Ok(()));
        assert_eq!(buf, [1, 1, 1, 2, 2, 2, 2, 2]);
        assert_eq!(calls, 3);
    }

    #[test]
    fn fill_stops_at_a_failing_read() {
        assert_eq!(fill(&mut [0u8; 8], |_| Err(22)), Err(22));
        assert_eq!(fill(&mut [0u8; 8], |_| Ok(0)), Err(EIO));
        assert_eq!(fill(&mut [], |_| Err(22)), Ok(()));
    }

    #[test]
    fn no_entropy_is_reported_as_agl_run_reports_it() {
        for e in [1, EIO, 22] {
            let mut v = Vec::new();
            report_no_entropy(e, &mut |b| v.extend_from_slice(b));
            assert_eq!(
                String::from_utf8(v).unwrap(),
                format!(
                    "agl: cannot read entropy from the operating system: {}\n",
                    std::io::Error::from_raw_os_error(e)
                )
            );
        }
    }

    #[test]
    fn the_stream_is_splitmix64() {
        let mut g = Gen::new(0);
        assert_eq!(g.next(), 0xE220_A839_7B1D_CDAF);
        assert_eq!(g.next(), 0x6E78_9E6A_A1B9_65F4);
    }

    /// The draws of `run/0029-sim-secure-rand-all`, seed 7, as `agl run`
    /// printed them.
    #[test]
    fn draws_match_the_interpreter() {
        let mut g = Gen::new(7);
        assert_eq!(bytes(&mut g, 5), [0xd7, 0x0d, 0x32, 0x59, 0xe4]);
        assert_eq!(g.int(-3, 3), Some(0));
        assert_eq!(g.int(i64::MIN, i64::MAX), Some(7_392_729_709_960_833_538));
        assert_eq!(g.float(), 0.582_930_293_028_078_1);
        assert!(!g.bool());
        assert_eq!(
            bytes(&mut g, 11),
            [
                0x11, 0xaa, 0xbe, 0xcb, 0x86, 0xbe, 0xda, 0x3f, 0xf6, 0xd0, 0xc2
            ]
        );
        assert_eq!(bytes(&mut g, 0), Vec::<u8>::new());
        assert_eq!(text(&mut g, Gen::hex, 3), "febe02");
        assert_eq!(text(&mut g, Gen::token, 7), "YWdQmXrAXg");
        assert_eq!(
            String::from_utf8(g.uuid().to_vec()).unwrap(),
            "69537988-76a2-4369-abfa-b5059be7821a"
        );
        assert_eq!(g.index(0), None);
        assert_eq!(g.index(4), Some(0));
        let mut xs = ["a", "b", "c", "d", "e"];
        g.shuffle(xs.len(), |i, j| xs.swap(i, j));
        assert_eq!(xs, ["b", "c", "d", "e", "a"]);
        g.shuffle(0, |_, _| unreachable!());
        assert_eq!(g.int(1, 100), Some(28));
    }

    /// The opening draws of `run/0075-sim-seeded-all`, as `agl run`
    /// printed them: each updates the state it is given.
    #[test]
    fn seeded_draws_match_the_interpreter() {
        let mut s = -1;
        assert!(!seeded(&mut s, Gen::bool));
        assert_eq!(s, -7_046_029_254_386_353_132);
        assert_eq!(seeded(&mut s, |g| g.int(1, 6)), Some(4));
        assert_eq!(
            seeded(&mut s, |g| g.int(i64::MIN, i64::MAX)),
            Some(-5_174_644_438_530_358_807)
        );
        assert_eq!(seeded(&mut s, Gen::float), 0.426_234_449_445_166_4);
        assert_eq!(
            seeded(&mut s, |g| bytes(g, 5)),
            [0xae, 0x69, 0x80, 0x57, 0x2e]
        );
        let before = s;
        assert_eq!(seeded(&mut s, |g| g.int(6, 1)), None);
        assert_eq!(seeded(&mut s, |g| g.index(0)), None);
        assert_eq!(s, before);
        let mut t = 1;
        assert_eq!(seeded(&mut t, |g| g.int(1, 6)), Some(6));
    }

    #[test]
    fn seeded_debug_is_the_signed_state() {
        let text = |s: i64| {
            let mut buf = [0u8; 48];
            let n = debug_text(s, &mut buf);
            String::from_utf8(buf[..n].to_vec()).unwrap()
        };
        assert_eq!(text(-1), "rand.Seeded.from(-1)");
        assert_eq!(text(0), "rand.Seeded.from(0)");
        assert_eq!(text(i64::MIN), "rand.Seeded.from(-9223372036854775808)");
    }

    #[test]
    fn int_with_low_above_high_draws_nothing() {
        let (mut a, mut b) = (Gen::new(3), Gen::new(3));
        assert_eq!(a.int(9, 6), None);
        assert_eq!(a.next(), b.next());
    }

    #[test]
    fn token_lengths_follow_the_remainder() {
        for n in 0..100 {
            let mut g = Gen::new(1);
            assert_eq!(text(&mut g, Gen::token, n).len(), token_len(n).unwrap());
        }
        assert_eq!(token_len(usize::MAX), None);
    }

    #[test]
    fn hex_lengths_are_two_digits_a_byte() {
        for n in 0..100 {
            let mut g = Gen::new(1);
            assert_eq!(text(&mut g, Gen::hex, n).len(), n * 2);
        }
    }

    #[test]
    fn int_draws_again_above_the_last_whole_span() {
        // A span of 2^63 + 1 accepts outputs below 2^63 + 1 only; seed 0's
        // first output, 0xe220a8397b1dcdaf, is above it and drawn again.
        let span = (1u128 << 63) + 1;
        assert!(u128::from(Gen::new(0).next()) >= span);
        let mut raw = Gen::new(0);
        let want = loop {
            let x = u128::from(raw.next());
            if x < span {
                break x % span;
            }
        };
        // `i64::MIN..=0` is that span.
        let mut g = Gen::new(0);
        let want = i128::from(i64::MIN) + i128::try_from(want).unwrap_or(0);
        assert_eq!(g.int(i64::MIN, 0), i64::try_from(want).ok());
        assert_eq!(g.0, raw.0);
    }
}
