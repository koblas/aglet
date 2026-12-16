//! The simulated `Io`'s `Rand` and the `rand.Secure` over it (DOC-SPEC 12
//! SplitMix64, DOC-SPEC 13 `std.rand`; design 736-build-sim-rand): one
//! SplitMix64 stream seeded with [`crate::seed`], apart from the
//! scheduler's (SD-2), shared by every task of the single-threaded world
//! (SIM-7). Draws are not traced. Each draw maps outputs to values as
//! `agl-interp`'s `world::SplitMix64` and `natives/rand.rs` do, so both
//! builds print the same values for a seed (BK-35).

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

    pub(crate) fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// An integer in `low..=high` (decision SM-4), unbiased by rejection:
    /// an output at or above the largest multiple of the span below 2^64
    /// is drawn again. `None`, with no draw, when `low > high`.
    pub(crate) fn int(&mut self, low: i64, high: i64) -> Option<i64> {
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
    pub(crate) fn float(&mut self) -> f64 {
        // reason: 53 bits convert to `f64` exactly.
        #[allow(clippy::cast_precision_loss)]
        let top = (self.next() >> 11) as f64;
        top * (1.0 / 9_007_199_254_740_992.0)
    }

    /// The low bit of one output (decision RN-3).
    pub(crate) fn bool(&mut self) -> bool {
        self.next() & 1 == 1
    }

    /// An index below `len`, drawn as `int(0, len - 1)`; `None`, with no
    /// draw, when `len` is 0 (decision RN-4).
    pub(crate) fn index(&mut self, len: usize) -> Option<usize> {
        let last = i64::try_from(len.checked_sub(1)?).ok()?;
        self.int(0, last).and_then(|n| usize::try_from(n).ok())
    }

    /// Fisher–Yates from the end over `len` items: each `i` from `len - 1`
    /// down to 1 swaps with `int(0, i)` (decision RN-4).
    pub(crate) fn shuffle(&mut self, len: usize, mut swap: impl FnMut(usize, usize)) {
        for i in (1..len).rev() {
            if let Some(j) = self.index(i + 1) {
                swap(i, j);
            }
        }
    }

    /// `count` bytes to `put`: successive outputs, little-endian, the
    /// rest of the last output dropped.
    pub(crate) fn bytes(&mut self, count: usize, put: &mut dyn FnMut(u8)) {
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
    pub(crate) fn hex(&mut self, n: usize, put: &mut dyn FnMut(u8)) {
        self.bytes(n, &mut |b| {
            put(hex_digit(b >> 4));
            put(hex_digit(b & 15));
        });
    }

    /// `n` bytes as URL-safe base64 with no padding (decision RN-7).
    pub(crate) fn token(&mut self, n: usize, put: &mut dyn FnMut(u8)) {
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
    pub(crate) fn uuid(&mut self) -> [u8; UUID_LEN] {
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

/// Runs `draw` on the world's stream, seeded with [`crate::seed`] at the
/// first draw, and keeps its new state.
#[cfg(not(test))]
fn draw<T>(draw: impl FnOnce(&mut Gen) -> T) -> T {
    if !SEEDED.swap(true, Ordering::Relaxed) {
        STATE.store(crate::seed(), Ordering::Relaxed);
    }
    let mut g = Gen::new(STATE.load(Ordering::Relaxed));
    let out = draw(&mut g);
    STATE.store(g.0, Ordering::Relaxed);
    out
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

/// `Secure.int(low, high)`: false, with no draw, when `low > high`, for
/// the emitted code to trap `Contract` (decision SM-15).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_int(low: i64, high: i64, out: *mut i64) -> bool {
    let Some(n) = draw(|g| g.int(low, high)) else {
        return false;
    };
    // SAFETY: the emitted code passes a slot for an `i64`.
    unsafe { out.write(n) };
    true
}

/// `Secure.float()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_float() -> f64 {
    draw(Gen::float)
}

/// `Secure.bool()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_bool() -> bool {
    draw(Gen::bool)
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
    let u = draw(Gen::uuid);
    text(out, Some(UUID_LEN), |put| u.iter().for_each(|b| put(*b)));
}

/// The index `Secure.pick` takes from a list of `len` items; -1, with
/// no draw, for an empty list (decision RN-4).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_index(len: i64) -> i64 {
    draw(|g| g.index(count(len)))
        .and_then(|i| i64::try_from(i).ok())
        .unwrap_or(-1)
}

/// `Secure.shuffle`: shuffles list `l`, a fresh copy with one owner, of
/// elements `esize` bytes apart, in place.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_rand_shuffle(l: *mut u8, esize: i64) {
    let es = count(esize);
    let len = list::len(l);
    draw(|g| {
        g.shuffle(len, |i, j| {
            if i != j {
                // SAFETY: `i` and `j` are distinct elements below `len`.
                unsafe {
                    core::ptr::swap_nonoverlapping(list::at(l, es, i), list::at(l, es, j), es);
                }
            }
        });
    });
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
