//! `String` and `Bytes` members and `std.string` (DOC-SPEC 13, "Numbers
//! and text"; design 713), ports of `agl-interp`'s `natives/text.rs`.
//! `slice`, `trim`, `split` and `lines` return views of the same buffer
//! (DOC-SPEC 10, Copies); `compact`, `replace` and the joins copy. A
//! `String` index counts scalars, a `Bytes` index bytes.

use crate::Str;
use crate::count::{text_buf, text_retain};
#[cfg(not(test))]
use crate::list;
#[cfg(not(test))]
use crate::positions;
use crate::sys::{bytes, put_str};

/// An `Int` slice bound (D-52): a negative one is the start.
fn bound(n: i64) -> usize {
    usize::try_from(n.max(0)).unwrap_or(usize::MAX)
}

/// `b` from byte `from` to byte `to`, both clamped to it, `to` to no less
/// than `from`.
pub(crate) fn clamp(len: usize, from: usize, to: usize) -> (usize, usize) {
    let from = from.min(len);
    (from, to.clamp(from, len))
}

/// The text of `b`, the bytes of a `String`: whatever makes one from bytes
/// of another source checks that they are UTF-8. A debug build's runtime
/// checks again.
#[cfg(not(test))]
fn text(b: &[u8]) -> &str {
    #[cfg(agl_audit)]
    if core::str::from_utf8(b).is_err() {
        crate::sched::run::internal(b"a String that is not UTF-8");
    }
    // SAFETY: as above.
    unsafe { core::str::from_utf8_unchecked(b) }
}

/// The bytes of `s` from `from` to `to`, as a view of its buffer: one
/// more owner of the buffer.
#[cfg(not(test))]
fn view(s: *const Str, from: usize, to: usize) -> Str {
    // SAFETY: the emitted code passes a live `Str`.
    let s = unsafe { &*s };
    text_retain(s.ptr);
    Str {
        ptr: s.ptr,
        off: s.off + from as i64,
        len: to.saturating_sub(from) as i64,
    }
}

/// Writes view `s` to `out`, a slot the emitted code passes.
#[cfg(not(test))]
fn put_view(out: *mut Str, s: Str) {
    // SAFETY: the emitted code passes a slot sized for a `Str`.
    unsafe { out.write(s) };
}

/// A new string of the pieces `put` hands out, in order: counted, then
/// copied.
#[cfg(not(test))]
type Pieces<'a> = &'a dyn Fn(&mut dyn FnMut(&[u8]));

/// Writes a new string of the pieces `put` hands out to `out`.
#[cfg(not(test))]
fn built(out: *mut Str, put: Pieces<'_>) {
    let mut n = 0;
    put(&mut |b| n += b.len());
    let p = text_buf(n);
    let mut at = 0;
    put(&mut |b| {
        if at + b.len() <= n {
            // SAFETY: the first pass counted `n` bytes; `p` holds them.
            unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(at), b.len()) };
            at += b.len();
        }
    });
    put_str(out, p, n);
}

/// `String.len`: scalars.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_len(s: *const Str) -> i64 {
    // SAFETY: the emitted code passes a live `Str`.
    positions::len(unsafe { &*s }) as i64
}

/// `contains` (`how` 0), `starts_with` (1) or `ends_with` (2).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_has(s: *const Str, part: *const Str, how: i32) -> bool {
    let (s, part) = (text(bytes(s)), text(bytes(part)));
    match how {
        0 => s.contains(part),
        1 => s.starts_with(part),
        _ => s.ends_with(part),
    }
}

/// `String.find`: the scalar index of the first occurrence, or -1.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_find(s: *const Str, part: *const Str) -> i64 {
    match text(bytes(s)).find(text(bytes(part))) {
        // SAFETY: the emitted code passes a live `Str`.
        Some(at) => positions::before(unsafe { &*s }, at) as i64,
        None => -1,
    }
}

/// `String.slice` by scalars, `Bytes.slice` (`is_bytes`) by bytes: a view.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_text_slice(
    out: *mut Str,
    s: *const Str,
    from: i64,
    to: i64,
    is_bytes: i32,
) {
    let (from, to) = (bound(from), bound(to));
    let (from, to) = if is_bytes != 0 {
        clamp(bytes(s).len(), from, to)
    } else {
        // SAFETY: the emitted code passes a live `Str`.
        positions::slice(unsafe { &*s }, from, to)
    };
    put_view(out, view(s, from, to));
}

/// `compact`: a copy in a buffer of its own.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_text_compact(out: *mut Str, s: *const Str) {
    let b = bytes(s);
    built(out, &|put| put(b));
}

/// `String.trim`: Unicode white space off both ends, as a view.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_trim(out: *mut Str, s: *const Str) {
    let t = text(bytes(s));
    let start = t.len() - t.trim_start().len();
    let end = t.trim_end().len().max(start);
    put_view(out, view(s, start, end));
}

/// `String.replace`: every occurrence; an empty `from` occurs nowhere.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_replace(
    out: *mut Str,
    s: *const Str,
    from: *const Str,
    to: *const Str,
) {
    let (t, from_t, to_b) = (text(bytes(s)), text(bytes(from)), bytes(to));
    if from_t.is_empty() {
        put_view(out, view(s, 0, t.len()));
        return;
    }
    built(out, &|put| {
        let mut start = 0;
        for (i, _) in t.match_indices(from_t) {
            put(t.as_bytes().get(start..i).unwrap_or_default());
            put(to_b);
            start = i + from_t.len();
        }
        put(t.as_bytes().get(start..).unwrap_or_default());
    })
}

/// A new `List<String>` of `n` views of `s`, the `k`th from `piece(k)`.
#[cfg(not(test))]
fn views(s: *const Str, ranges: impl Iterator<Item = (usize, usize)> + Clone) -> *mut u8 {
    let es = core::mem::size_of::<Str>();
    let n = ranges.clone().count();
    let l = list::new(n, es);
    for (i, (from, to)) in ranges.take(n).enumerate() {
        // SAFETY: element `i` is within the capacity.
        unsafe { list::at(l, es, i).cast::<Str>().write(view(s, from, to)) };
    }
    list::set_len(l, n);
    l
}

/// `String.split`: empty pieces kept; an empty separator gives the text
/// whole (SR-5).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_split(s: *const Str, sep: *const Str) -> *mut u8 {
    let (t, sep) = (text(bytes(s)), text(bytes(sep)));
    if sep.is_empty() {
        return views(s, core::iter::once((0, t.len())));
    }
    let starts = core::iter::once(0).chain(t.match_indices(sep).map(move |(i, _)| i + sep.len()));
    let ends = t
        .match_indices(sep)
        .map(|(i, _)| i)
        .chain(core::iter::once(t.len()));
    views(s, starts.zip(ends))
}

/// `String.lines`: split at `\n`, a `\r` before it dropped, no empty
/// piece after a final newline (SR-6).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_lines(s: *const Str) -> *mut u8 {
    let t = text(bytes(s));
    let base = t.as_ptr() as usize;
    views(
        s,
        t.split_inclusive('\n').map(move |piece| {
            let start = piece.as_ptr() as usize - base;
            let mut body = piece;
            if let Some(b) = body.strip_suffix('\n') {
                body = b.strip_suffix('\r').unwrap_or(b);
            }
            (start, start + body.len())
        }),
    )
}

/// `String.scalars`: a `List<Int>` of the scalar values.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_scalars(s: *const Str) -> *mut u8 {
    let t = text(bytes(s));
    let n = t.chars().count();
    let l = list::new(n, 8);
    for (i, c) in t.chars().take(n).enumerate() {
        // SAFETY: element `i` is within the capacity.
        unsafe {
            list::at(l, 8, i)
                .cast::<i64>()
                .write(i64::from(u32::from(c)))
        };
    }
    list::set_len(l, n);
    l
}

/// `Bytes.get`: the byte at `i`, or -1.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_bytes_get(s: *const Str, i: i64) -> i64 {
    usize::try_from(i)
        .ok()
        .and_then(|i| bytes(s).get(i))
        .map_or(-1, |b| i64::from(*b))
}

/// `Bytes.zeroed(n)`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_bytes_zeroed(out: *mut Str, n: i64) {
    let n = bound(n);
    let p = text_buf(n);
    // SAFETY: `p` holds `n` bytes.
    unsafe { core::ptr::write_bytes(p, 0, n) };
    put_str(out, p, n);
}

/// The value of hex digit `c`, either case.
fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// The bytes hex text `s` spells into `out`, which holds `s.len() / 2`;
/// false on an odd length or a bad digit (`agl-interp`'s `from_hex`).
fn from_hex_into(s: &[u8], out: &mut [u8]) -> bool {
    if !s.len().is_multiple_of(2) {
        return false;
    }
    for (pair, o) in s.chunks(2).zip(out.iter_mut()) {
        match (
            pair.first().copied().and_then(hex_digit),
            pair.get(1).copied().and_then(hex_digit),
        ) {
            (Some(hi), Some(lo)) => *o = hi * 16 + lo,
            _ => return false,
        }
    }
    true
}

/// The lower-case hex text of `b` into `out`, which holds `2 * b.len()`
/// (`agl-interp`'s `to_hex`).
fn to_hex_into(b: &[u8], out: &mut [u8]) {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for (x, o) in b.iter().zip(out.chunks_mut(2)) {
        if let [hi, lo] = o {
            *hi = DIGITS.get(usize::from(x >> 4)).copied().unwrap_or(b'0');
            *lo = DIGITS.get(usize::from(x & 15)).copied().unwrap_or(b'0');
        }
    }
}

/// `bytes.to_hex(b)`: a new string to `out`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_to_hex(out: *mut Str, b: *const Str) {
    let b = bytes(b);
    let n = b.len().saturating_mul(2);
    let p = text_buf(n);
    // SAFETY: `p` holds `n` bytes.
    to_hex_into(b, unsafe { core::slice::from_raw_parts_mut(p, n) });
    put_str(out, p, n);
}

/// `bytes.from_hex(s)`: true with the bytes in `out`; false with `out`
/// empty.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_from_hex(out: *mut Str, s: *const Str) -> bool {
    let s = bytes(s);
    let n = s.len() / 2;
    let p = text_buf(n);
    // SAFETY: `p` holds `n` bytes.
    let buf = unsafe { core::slice::from_raw_parts_mut(p, n) };
    if from_hex_into(s, buf) {
        put_str(out, p, n);
        return true;
    }
    crate::count::agl_rt_str_release(p);
    put_str(out, core::ptr::null(), 0);
    false
}

/// Whether `Bytes` `s` is UTF-8 (`Bytes.to_string`).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_bytes_utf8(s: *const Str) -> bool {
    core::str::from_utf8(bytes(s)).is_ok()
}

/// `string.concat` (`sep` null) or `string.join`: the strings of list
/// `l` in a new buffer.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_join(out: *mut Str, l: *mut u8, sep: *const Str) {
    let es = core::mem::size_of::<Str>();
    let n = list::len(l);
    let sep = if sep.is_null() { &[][..] } else { bytes(sep) };
    built(out, &|put| {
        for i in 0..n {
            if i > 0 {
                put(sep);
            }
            put(bytes(list::at(l, es, i).cast::<Str>()));
        }
    })
}

/// The `n` texts at `parts`, those of an `f` literal, joined in order in a
/// new string (BK-154).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_parts(out: *mut Str, parts: *const Str, n: i64) {
    // SAFETY: the emitted code passes an array of `n` live strings.
    joined(out, unsafe { core::slice::from_raw_parts(parts, bound(n)) });
}

/// Writes a new string of `parts`, in order, to `out`: one buffer, made even
/// when it is empty.
fn joined(out: *mut Str, parts: &[Str]) {
    // Lengths past the address space ask for more than there is, which stops
    // the program as any failed allocation does (BK-24).
    let n = parts
        .iter()
        .fold(0_usize, |n, s| n.saturating_add(bound(s.len)));
    let p = text_buf(n);
    let mut at = 0;
    for s in parts {
        let b = bytes(s);
        // SAFETY: `p` is fresh and holds the `n` bytes counted above.
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(at), b.len()) };
        at += b.len();
    }
    put_str(out, p, n);
}

/// `Bytes` as a contract report and `string.debug` show it:
/// `bytes.from_hex("…")` (SR-12).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_bytes_debug(out: *mut Str, s: *const Str) {
    let b = bytes(s);
    built(out, &|put| {
        put(b"bytes.from_hex(\"");
        for c in b {
            let hex = b"0123456789abcdef";
            let pair = [
                hex.get(usize::from(c >> 4)).copied().unwrap_or(b'0'),
                hex.get(usize::from(c & 15)).copied().unwrap_or(b'0'),
            ];
            put(&pair);
        }
        put(b"\")");
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_slice_clamps_both_ends() {
        assert_eq!(clamp(4, 2, 99), (2, 4));
        assert_eq!(clamp(4, 3, 1), (3, 3));
        assert_eq!(bound(-5), 0);
    }

    /// A view of `len` bytes of `t` from `off`, which nothing counts.
    fn part(t: &'static str, off: i64, len: usize) -> Str {
        Str {
            ptr: t.as_ptr(),
            off,
            len: len as i64,
        }
    }

    /// The text [`joined`] makes of `parts`, checked to be one new buffer
    /// with one owner.
    fn join(parts: &[Str]) -> String {
        let _g = crate::count::serial();
        let before = crate::count::stats();
        let mut out = part("", 0, 0);
        joined(&mut out, parts);
        let text = String::from_utf8(bytes(&out).to_vec()).unwrap();
        let made = crate::count::stats();
        assert_eq!((made[2] - before[2], made[0] - before[0]), (1, 1));
        assert_eq!(crate::positions::len(&out), text.chars().count());
        crate::count::agl_rt_str_release(out.ptr);
        assert_eq!(crate::count::stats()[0], before[0]);
        text
    }

    #[test]
    fn parts_are_joined_in_order_in_one_buffer() {
        let null = || Str {
            ptr: core::ptr::null(),
            off: 0,
            len: 0,
        };
        let t = "aé日bc";
        assert_eq!(join(&[]), "");
        assert_eq!(join(&[null(), part("x", 1, 0), null()]), "");
        assert_eq!(join(&[part(t, 1, 5)]), "é日");
        // One text three times, between others of one byte and of none.
        let parts = [
            part("<", 0, 1),
            part(t, 0, 8),
            null(),
            part(t, 0, 8),
            part(t, 7, 1),
            part(t, 0, 8),
        ];
        assert_eq!(join(&parts), "<aé日bcaé日bccaé日bc");
        // Long enough to carry a table of positions.
        let long: Vec<Str> = (0..100).map(|_| part(t, 0, 8)).collect();
        assert_eq!(join(&long), t.repeat(100));
    }

    // The address sanitizer reports the request itself.
    #[cfg(not(agl_sanitize))]
    #[test]
    #[should_panic(expected = "out of memory")]
    fn parts_longer_together_than_the_address_space_stop_as_out_of_memory() {
        let _g = crate::count::serial();
        // Their sum wraps to 1. `agl_rt_str_parts`'s body; an `extern "C"`
        // frame cannot unwind.
        let max = i64::MAX as usize;
        let parts = [part("", 0, max), part("", 0, max), part("", 0, 3)];
        joined(&mut part("", 0, 0), &parts);
    }

    #[test]
    fn hex_takes_either_case_and_refuses_an_odd_length_or_a_bad_digit() {
        let mut out = [0u8; 3];
        assert!(from_hex_into(b"ff0A6f", &mut out));
        assert_eq!(out, [0xff, 0x0a, 0x6f]);
        assert!(!from_hex_into(b"abc", &mut out));
        assert!(!from_hex_into(b"0g", &mut out));
        let mut hex = [0u8; 6];
        to_hex_into(&[0x00, 0xff, 0x1a], &mut hex);
        assert_eq!(&hex, b"00ff1a");
    }
}
