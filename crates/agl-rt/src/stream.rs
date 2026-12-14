//! Stream readers over memory and package sources (DOC-SPEC 13, "Streams";
//! design 743), a port of `agl-interp`'s `natives/stream.rs` `Reader`.
//!
//! A `Memory` and a `Reader` are counted objects; the emitted code holds
//! a pointer to one. A reader owns its source: a `Memory`, or a box
//! `{ count, value }` of a package type whose `fill` the reader calls
//! through an emitted thunk (BK-49). Its buffer is a counted text buffer
//! holding what the last refill gave, so a drop releases only counted
//! storage and is a crossing walk's walker too (`count::cross`).
//!
//! Every read returns one of the codes below; the emitted member turns it
//! into the member's `Result`. Nothing here is a switch point (ST-6).

use crate::Str;
use crate::count::{self, Drop, agl_rt_str_release, new_obj, text_buf, text_retain};

/// `Ok(None)`: the source is at its end.
pub(crate) const NONE: i32 = 0;
/// `Ok(Some(_))`, written to the member's `out`.
pub(crate) const SOME: i32 = 1;
/// The source's own error, moved to the member's `err`.
pub(crate) const ERR: i32 = 2;
/// `Failed("fill broke its contract")` (ST-5).
pub(crate) const CONTRACT: i32 = 3;
/// `Failed("not UTF-8 text")` (ST-7).
pub(crate) const NOT_UTF8: i32 = 4;
/// A trap in a package `fill` is pending; the compiled caller raises it.
pub(crate) const TRAP: i32 = 5;

/// What a fill thunk returns besides a buffer length.
const FILL_NONE: i64 = -1;
const FILL_ERR: i64 = -2;
/// A trap is pending; any code below it is one too.
const FILL_TRAP: i64 = -3;

/// A package source's refill: up to `max` bytes from the value at `v`
/// into `out`, called from the member at location `site`. The new
/// buffer's length; `-1` for `Ok(None)`; `-2` with the error moved to
/// `err`; `-3` for a trap, noted pending.
pub(crate) type Fill = extern "C" fn(*mut u8, *mut Str, i64, *mut u8, i32) -> i64;

/// Bytes already held, read from `pos`.
#[repr(C)]
pub struct Memory {
    count: i64,
    data: Str,
    pos: i64,
}

/// A buffered reader: `buf` is what the last refill gave, its first `at`
/// bytes consumed.
#[repr(C)]
pub struct Reader {
    count: i64,
    buf: Str,
    at: i64,
    size: i64,
    /// The source object, null once closed.
    src: *mut u8,
    src_drop: Drop,
    /// `None` for a `Memory`.
    fill: Option<Fill>,
}

fn empty() -> Str {
    Str {
        ptr: core::ptr::null(),
        off: 0,
        len: 0,
    }
}

/// The bytes of `s`.
fn view<'a>(s: &Str) -> &'a [u8] {
    if s.ptr.is_null() || s.len <= 0 {
        return &[];
    }
    // SAFETY: a live `Str` whose buffer an owner holds while it is read.
    unsafe { core::slice::from_raw_parts(s.ptr.offset(s.off as isize), s.len as usize) }
}

/// `n` bytes of `s` from `from`, sharing its buffer (one more owner).
fn slice(s: &Str, from: i64, n: i64) -> Str {
    text_retain(s.ptr);
    Str {
        ptr: s.ptr,
        off: s.off + from,
        len: n,
    }
}

/// The length of a line's text without its `\n` or `\r\n` (ST-7).
fn strip_newline(b: &[u8]) -> usize {
    match b {
        [rest @ .., b'\r', b'\n'] | [rest @ .., b'\n'] => rest.len(),
        _ => b.len(),
    }
}

/// How much of `have` a line takes: up to and including its first `\n`,
/// and whether it found one.
fn line_part(have: &[u8]) -> (usize, bool) {
    match have.iter().position(|b| *b == b'\n') {
        Some(p) => (p + 1, true),
        None => (have.len(), false),
    }
}

/// `stream.memory(data)`: a source that owns one more owner of `data`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_memory(data: *const Str) -> *mut Memory {
    // SAFETY: the emitted code passes a live `Str`.
    let d = unsafe { &*data };
    text_retain(d.ptr);
    let m: *mut Memory = new_obj(core::mem::size_of::<Memory>()).cast();
    // SAFETY: a fresh block the size of a `Memory`.
    unsafe {
        m.write(Memory {
            count: 1,
            data: Str {
                ptr: d.ptr,
                off: d.off,
                len: d.len,
            },
            pos: 0,
        });
    }
    m
}

/// The last owner of memory `m` went: its bytes are released.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_memory_drop(m: *mut u8) {
    let m: *mut Memory = m.cast();
    // SAFETY: a memory whose last owner went.
    agl_rt_str_release(unsafe { (*m).data.ptr });
}

/// Up to `max` of memory `m`'s bytes into `out`; false at its end.
fn memory_take(m: *mut Memory, max: i64, out: *mut Str) -> bool {
    // SAFETY: a live memory; `out` is a slot for a `Str`.
    unsafe {
        let rest = (*m).data.len - (*m).pos;
        if rest <= 0 {
            return false;
        }
        let n = rest.min(max);
        out.write(slice(&(*m).data, (*m).pos, n));
        (*m).pos += n;
    }
    true
}

fn new_reader(src: *mut u8, src_drop: Drop, fill: Option<Fill>, size: i64) -> *mut Reader {
    let r: *mut Reader = new_obj(core::mem::size_of::<Reader>()).cast();
    // SAFETY: a fresh block the size of a `Reader`.
    unsafe {
        r.write(Reader {
            count: 1,
            buf: empty(),
            at: 0,
            size: size.max(1),
            src,
            src_drop,
            fill,
        });
    }
    r
}

/// `Reader.over` or `Reader.sized` of memory `m`, of which the reader
/// takes one more owner; `size` is the buffer (ST-3).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_memory(m: *mut Memory, size: i64) -> *mut Reader {
    count::retain(m.cast());
    new_reader(m.cast(), Some(agl_rt_memory_drop), None, size)
}

/// `Reader.over` or `Reader.sized` of a package source: `b` is a box
/// `{ count, value }` the reader takes, `drop` releases what the value
/// holds (its abandon), `fill` the thunk of its type's `fill`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_package(
    b: *mut u8,
    drop: Drop,
    fill: Fill,
    size: i64,
) -> *mut Reader {
    new_reader(b, drop, Some(fill), size)
}

/// The last owner of reader `r` went: its source is abandoned and its
/// buffer released (ST-1). Only releases: a crossing walk calls it too.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_drop(r: *mut u8) {
    let r: *mut Reader = r.cast();
    // SAFETY: a reader whose last owner went.
    unsafe {
        count::release((*r).src, (*r).src_drop);
        agl_rt_str_release((*r).buf.ptr);
    }
}

/// `Reader.close`: the source is abandoned and the buffer released now;
/// the reader itself goes with its last owner.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_close(r: *mut Reader) {
    // SAFETY: a live reader, which nothing reads after `close`.
    unsafe {
        let (src, drop, buf) = ((*r).src, (*r).src_drop, (*r).buf.ptr);
        (*r).src = core::ptr::null_mut();
        (*r).buf = empty();
        (*r).at = 0;
        count::release(src, drop);
        agl_rt_str_release(buf);
    }
}

/// Up to `max` bytes from `r`'s source into `out`: [`SOME`], [`NONE`],
/// or an error code. A package `fill`'s buffer must hold between one and
/// `max` bytes (ST-5).
fn src_fill(r: *mut Reader, max: i64, out: *mut Str, err: *mut u8, site: i32) -> i32 {
    // SAFETY: a live reader.
    let (src, fill) = unsafe { ((*r).src, (*r).fill) };
    if src.is_null() {
        return NONE;
    }
    let Some(fill) = fill else {
        return if memory_take(src.cast(), max, out) {
            SOME
        } else {
            NONE
        };
    };
    // SAFETY: the box's value follows its count word.
    let n = fill(unsafe { src.add(8) }, out, max, err, site);
    match n {
        FILL_NONE => NONE,
        FILL_ERR => ERR,
        n if n <= FILL_TRAP => TRAP,
        n if n == 0 || n > max => {
            // SAFETY: the thunk wrote the buffer to `out`.
            agl_rt_str_release(unsafe { (*out).ptr });
            CONTRACT
        }
        _ => SOME,
    }
}

/// The unread bytes of `r`'s buffer.
fn buffered<'a>(r: *mut Reader) -> &'a [u8] {
    // SAFETY: a live reader; `at` is within its buffer.
    let (all, at) = unsafe { (view(&(*r).buf), (*r).at) };
    all.get(at as usize..).unwrap_or_default()
}

/// Refills `r`'s buffer, when it is empty, with up to its size: the
/// source's bytes replace it (ST-4).
fn refill(r: *mut Reader, err: *mut u8, site: i32) -> i32 {
    if !buffered(r).is_empty() {
        return SOME;
    }
    let mut new = empty();
    // SAFETY: a live reader.
    let size = unsafe { (*r).size };
    let st = src_fill(r, size, &mut new, err, site);
    if st == SOME {
        // SAFETY: a live reader; the new buffer replaces the old.
        unsafe {
            agl_rt_str_release((*r).buf.ptr);
            (*r).buf = new;
            (*r).at = 0;
        }
    }
    st
}

/// `Reader.read(max)`: what the buffer holds, at most `max` bytes, or a
/// refill. A read at least as large as the buffer, with the buffer
/// empty, goes to the source directly (ST-3).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_read(
    r: *mut Reader,
    max: i64,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    // SAFETY: a live reader.
    let size = unsafe { (*r).size };
    if buffered(r).is_empty() && max >= size {
        return src_fill(r, max, out, err, site);
    }
    let st = refill(r, err, site);
    if st != SOME {
        return st;
    }
    let n = (buffered(r).len() as i64).min(max);
    // SAFETY: a live reader and a slot for a `Str`.
    unsafe {
        out.write(slice(&(*r).buf, (*r).at, n));
        (*r).at += n;
    }
    SOME
}

/// A line being gathered over refills: `len` bytes of a text buffer of
/// `cap` at `p`.
struct Gathered {
    p: *mut u8,
    len: usize,
    cap: usize,
}

impl Gathered {
    fn push(&mut self, b: &[u8]) {
        let need = self.len.saturating_add(b.len());
        if need > self.cap {
            let cap = need.max(self.cap.saturating_mul(2)).max(64);
            let p = text_buf(cap);
            if self.len > 0 {
                // SAFETY: the old buffer holds `len` bytes, the new `cap`.
                unsafe { core::ptr::copy_nonoverlapping(self.p, p, self.len) };
            }
            agl_rt_str_release(self.p);
            self.p = p;
            self.cap = cap;
        }
        // SAFETY: the buffer holds `cap >= len + b.len()` bytes.
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), self.p.add(self.len), b.len()) };
        self.len = need;
    }
}

/// `Reader.read_line()`: one line split as ST-7, without its `\n` or
/// `\r\n`; a last line with no newline is a line. A line that is not
/// UTF-8 is consumed and gives [`NOT_UTF8`]. An error mid-line drops
/// what the line had gathered (ST-20).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_read_line(
    r: *mut Reader,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    let mut acc = Gathered {
        p: core::ptr::null_mut(),
        len: 0,
        cap: 0,
    };
    let line = loop {
        match refill(r, err, site) {
            SOME => {}
            NONE if acc.len > 0 => {
                break Str {
                    ptr: acc.p,
                    off: 0,
                    len: acc.len as i64,
                };
            }
            st => {
                agl_rt_str_release(acc.p);
                return st;
            }
        }
        let have = buffered(r);
        let (n, found) = line_part(have);
        // SAFETY: a live reader.
        let at = unsafe { (*r).at };
        if found && acc.len == 0 {
            // SAFETY: a live reader.
            let line = slice(unsafe { &(*r).buf }, at, n as i64);
            // SAFETY: a live reader.
            unsafe { (*r).at = at + n as i64 };
            break line;
        }
        acc.push(have.get(..n).unwrap_or_default());
        // SAFETY: a live reader.
        unsafe { (*r).at = at + n as i64 };
        if found {
            break Str {
                ptr: acc.p,
                off: 0,
                len: acc.len as i64,
            };
        }
    };
    let text = view(&line);
    let keep = strip_newline(text);
    if !crate::utf8(text.get(..keep).unwrap_or_default()) {
        agl_rt_str_release(line.ptr);
        return NOT_UTF8;
    }
    // SAFETY: a slot for a `Str`.
    unsafe {
        out.write(Str {
            ptr: line.ptr,
            off: line.off,
            len: keep as i64,
        });
    }
    SOME
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &[u8]) -> Str {
        let p = text_buf(s.len());
        // SAFETY: `p` holds `s.len()` bytes.
        unsafe { core::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len()) };
        Str {
            ptr: p,
            off: 0,
            len: s.len() as i64,
        }
    }

    fn lines(data: &[u8], size: i64) -> Vec<Result<Vec<u8>, i32>> {
        let m = agl_rt_memory(&text(data));
        let r = agl_rt_reader_memory(m, size);
        let mut got = Vec::new();
        let mut err = [0u8; 64];
        loop {
            let mut out = empty();
            match agl_rt_reader_read_line(r, &mut out, err.as_mut_ptr(), 0) {
                SOME => got.push(Ok(view(&out).to_vec())),
                NONE => return got,
                st => got.push(Err(st)),
            }
        }
    }

    /// The emitter's `codes_keep_the_numbers_the_runtime_returns` pins
    /// the same numbers on its side.
    #[test]
    fn codes_keep_the_numbers_the_emitter_reads() {
        assert_eq!(
            (NONE, SOME, ERR, CONTRACT, NOT_UTF8, TRAP),
            (0, 1, 2, 3, 4, 5)
        );
        assert_eq!((FILL_NONE, FILL_ERR, FILL_TRAP), (-1, -2, -3));
    }

    #[test]
    fn a_line_strips_its_newline_and_a_last_line_needs_none() {
        let want: Vec<Result<Vec<u8>, i32>> = ["one", "two", "", "last"]
            .iter()
            .map(|s| Ok(s.as_bytes().to_vec()))
            .collect();
        assert_eq!(lines(b"one\ntwo\r\n\nlast", 8192), want);
        assert_eq!(lines(b"one\ntwo\r\n\nlast", 2), want);
    }

    #[test]
    fn a_line_that_is_not_utf8_is_consumed() {
        assert_eq!(
            lines(b"\xff\nok\n", 3),
            vec![Err(NOT_UTF8), Ok(b"ok".to_vec())]
        );
    }

    #[test]
    fn a_read_gives_at_most_the_buffer_then_refills() {
        let m = agl_rt_memory(&text(b"abcdefgh"));
        let r = agl_rt_reader_memory(m, 3);
        let mut err = [0u8; 64];
        let mut got = Vec::new();
        loop {
            let mut out = empty();
            if agl_rt_reader_read(r, 2, &mut out, err.as_mut_ptr(), 0) != SOME {
                break;
            }
            got.push(view(&out).to_vec());
        }
        let want: Vec<&[u8]> = vec![b"ab", b"c", b"de", b"f", b"gh"];
        assert_eq!(got, want);
    }
}
