//! Stream readers over memory, package sources and other readers (DOC-SPEC
//! 13, "Streams"; designs 743, 749), a port of `agl-interp`'s
//! `natives/stream.rs` `Reader`.
//!
//! A `Memory` and a `Reader` are counted objects; the emitted code holds
//! a pointer to one. A reader owns its source: a `Memory`, another
//! reader, or a box `{ count, value }` of a package type whose `fill` the
//! reader calls through an emitted thunk (BK-49). Its buffer is a counted
//! text buffer, never written once made, so a drop releases only counted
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
/// `Err(stream.Ended)`: a `read_exact` short of its count (ST-11).
pub(crate) const ENDED: i32 = 6;
/// `Failed("more than <max> bytes")`: a `read_all` past its `max` (ST-9);
/// the emitter writes the reason from the `max` it passed.
pub(crate) const TOO_LONG: i32 = 7;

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

/// A buffered reader: `buf` is what the last refill or top-up gave, its
/// first `at` bytes consumed.
#[repr(C)]
pub struct Reader {
    count: i64,
    buf: Str,
    at: i64,
    size: i64,
    /// The source object, null once closed.
    src: *mut u8,
    src_drop: Drop,
    /// `None` for a `Memory` or a reader.
    fill: Option<Fill>,
    /// Whether the source is another reader, read with its `read`.
    nested: bool,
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

fn new_reader(
    src: *mut u8,
    src_drop: Drop,
    fill: Option<Fill>,
    nested: bool,
    size: i64,
) -> *mut Reader {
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
            nested,
        });
    }
    r
}

/// `Reader.over` or `Reader.sized` of memory `m`, of which the reader
/// takes one more owner; `size` is the buffer (ST-3).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_memory(m: *mut Memory, size: i64) -> *mut Reader {
    count::retain(m.cast());
    new_reader(m.cast(), Some(agl_rt_memory_drop), None, false, size)
}

/// `Reader.over` or `Reader.sized` of reader `inner`, of which the reader
/// takes one more owner: its refills are `inner`'s reads, and dropping or
/// closing the reader drops its owner of `inner` (ST-1).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_reader(inner: *mut Reader, size: i64) -> *mut Reader {
    count::retain(inner.cast());
    new_reader(inner.cast(), Some(agl_rt_reader_drop), None, true, size)
}

/// `Memory.fill(mut buffer, max:)`: up to `max` of `m`'s bytes into
/// `out`, [`SOME`] or [`NONE`]; the emitted member writes the buffer.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_memory_fill(
    m: *mut Memory,
    max: i64,
    out: *mut Str,
    _err: *mut u8,
    _site: i32,
) -> i32 {
    if memory_take(m, max, out) { SOME } else { NONE }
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
    new_reader(b, drop, Some(fill), false, size)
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
/// `max` bytes (ST-5); an inner reader's codes pass through unchanged.
fn src_fill(r: *mut Reader, max: i64, out: *mut Str, err: *mut u8, site: i32) -> i32 {
    // SAFETY: a live reader.
    let (src, fill, nested) = unsafe { ((*r).src, (*r).fill, (*r).nested) };
    if src.is_null() {
        return NONE;
    }
    if nested {
        return agl_rt_reader_read(src.cast(), max, out, err, site);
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
        install(r, new);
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
    fn new() -> Gathered {
        Gathered {
            p: core::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    /// The bytes gathered, as an owned `Str`.
    fn done(self) -> Str {
        Str {
            ptr: self.p,
            off: 0,
            len: self.len as i64,
        }
    }

    /// Appends `b`, doubling the buffer when it is full.
    fn push(&mut self, b: &[u8]) {
        if b.is_empty() {
            return;
        }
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
    let mut acc = Gathered::new();
    let line = loop {
        match refill(r, err, site) {
            SOME => {}
            NONE if acc.len > 0 => break acc.done(),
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
            break acc.done();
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

/// Makes `r`'s buffer hold at least `want` unread bytes, or all the
/// source has left, asking it for `max(size, want - have)` each time
/// (ST-24): [`SOME`], or the error code of the refill that failed, the
/// bytes topped up so far kept (ST-22, ST-25). The unread bytes and every
/// fill are gathered into one fresh buffer, installed once at the end: a
/// read's bytes share the old one's storage, which is never written.
fn top_up(r: *mut Reader, want: i64, err: *mut u8, site: i32) -> i32 {
    let have = buffered(r).len() as i64;
    if have >= want {
        return SOME;
    }
    // SAFETY: a live reader.
    let size = unsafe { (*r).size };
    let mut acc = Gathered::new();
    acc.push(buffered(r));
    let st = loop {
        let mut got = empty();
        let st = src_fill(r, size.max(want - acc.len as i64), &mut got, err, site);
        if st != SOME {
            break st;
        }
        if acc.len == 0 && view(&got).len() as i64 >= want {
            // One fill is the whole buffer: it becomes it, uncopied.
            install(r, got);
            return SOME;
        }
        acc.push(view(&got));
        agl_rt_str_release(got.ptr);
        if acc.len as i64 >= want {
            break SOME;
        }
    };
    if acc.len as i64 > have {
        install(r, acc.done());
    } else {
        agl_rt_str_release(acc.p);
    }
    if st == NONE { SOME } else { st }
}

/// Makes `buf` `r`'s buffer, every byte of it unread.
fn install(r: *mut Reader, buf: Str) {
    // SAFETY: a live reader; the new buffer replaces the old.
    unsafe {
        agl_rt_str_release((*r).buf.ptr);
        (*r).buf = buf;
        (*r).at = 0;
    }
}

/// The next `n` unread bytes of `r` into `out`, sharing its buffer, and
/// consumed when `consume` says.
fn hand_out(r: *mut Reader, n: i64, consume: bool, out: *mut Str) {
    // SAFETY: a live reader, `n` within its unread bytes, and a slot.
    unsafe {
        out.write(slice(&(*r).buf, (*r).at, n));
        if consume {
            (*r).at += n;
        }
    }
}

/// `Reader.peek(count)`: up to `count` bytes, topped up past the buffer
/// size as needed, none consumed (ST-10). Gives [`SOME`] or an error code.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_peek(
    r: *mut Reader,
    count: i64,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    let st = top_up(r, count, err, site);
    if st != SOME {
        return st;
    }
    let n = (buffered(r).len() as i64).min(count);
    hand_out(r, n, false, out);
    SOME
}

/// `Reader.read_exact(count)`: exactly `count` bytes; fewer left gives
/// [`ENDED`] with what was left consumed (ST-11).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_read_exact(
    r: *mut Reader,
    count: i64,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    let st = top_up(r, count, err, site);
    if st != SOME {
        return st;
    }
    let have = buffered(r).len() as i64;
    if have < count {
        // SAFETY: a live reader.
        unsafe { (*r).at += have };
        return ENDED;
    }
    hand_out(r, count, true, out);
    SOME
}

/// `Reader.read_until(delimiter, max:)`: bytes up to and including the
/// first `delimiter`, at most `max` of them; [`NONE`] at the end (ST-8).
/// An error mid-gather drops the bytes gathered (ST-21).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_read_until(
    r: *mut Reader,
    delimiter: i64,
    max: i64,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    let d = u8::try_from(delimiter).ok();
    let max = usize::try_from(max).unwrap_or(0);
    let mut acc = Gathered::new();
    loop {
        match refill(r, err, site) {
            SOME => {}
            NONE if acc.len > 0 => break,
            st => {
                agl_rt_str_release(acc.p);
                return st;
            }
        }
        let room = max.saturating_sub(acc.len);
        let have = buffered(r);
        let cut = d.and_then(|d| have.iter().position(|b| *b == d));
        let (n, found) = match cut {
            Some(p) if p < room => (p + 1, true),
            _ => (have.len().min(room), false),
        };
        if acc.len == 0 && (found || n >= max) {
            hand_out(r, n as i64, true, out);
            return SOME;
        }
        acc.push(have.get(..n).unwrap_or_default());
        // SAFETY: a live reader.
        unsafe { (*r).at += n as i64 };
        if found || acc.len >= max {
            break;
        }
    }
    // SAFETY: a slot for a `Str`.
    unsafe { out.write(acc.done()) };
    SOME
}

/// `Reader.read_all(max:)`: everything to the end, read a buffer at a
/// time (ST-3); past `max` bytes gives [`TOO_LONG`], the chunks read
/// consumed (ST-9, ST-23).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_read_all(
    r: *mut Reader,
    max: i64,
    out: *mut Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    let max = usize::try_from(max).unwrap_or(0);
    // SAFETY: a live reader.
    let size = unsafe { (*r).size };
    let mut acc = Gathered::new();
    loop {
        let mut got = empty();
        match agl_rt_reader_read(r, size, &mut got, err, site) {
            SOME => {}
            NONE => break,
            st => {
                agl_rt_str_release(acc.p);
                return st;
            }
        }
        acc.push(view(&got));
        agl_rt_str_release(got.ptr);
        if acc.len > max {
            agl_rt_str_release(acc.p);
            return TOO_LONG;
        }
    }
    // SAFETY: a slot for a `Str`.
    unsafe { out.write(acc.done()) };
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
            (NONE, SOME, ERR, CONTRACT, NOT_UTF8, TRAP, ENDED, TOO_LONG),
            (0, 1, 2, 3, 4, 5, 6, 7)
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

    #[test]
    fn a_growing_peek_leaves_bytes_read_before_it_alone() {
        let m = agl_rt_memory(&text(b"abcdefgh"));
        let r = agl_rt_reader_memory(m, 2);
        let mut err = [0u8; 64];
        let (mut a, mut p, mut c) = (empty(), empty(), empty());
        assert_eq!(agl_rt_reader_read(r, 1, &mut a, err.as_mut_ptr(), 0), SOME);
        assert_eq!(agl_rt_reader_peek(r, 5, &mut p, err.as_mut_ptr(), 0), SOME);
        assert_eq!(agl_rt_reader_read(r, 10, &mut c, err.as_mut_ptr(), 0), SOME);
        assert_eq!(
            (view(&a), view(&p), view(&c)),
            (&b"a"[..], &b"bcdef"[..], &b"bcdef"[..])
        );
    }

    #[test]
    fn read_exact_short_ends_and_read_all_past_max_leaves_the_rest() {
        let mut err = [0u8; 64];
        let r = agl_rt_reader_memory(agl_rt_memory(&text(b"abc")), 2);
        let mut out = empty();
        assert_eq!(
            agl_rt_reader_read_exact(r, i64::MAX, &mut out, err.as_mut_ptr(), 0),
            ENDED
        );
        assert_eq!(
            agl_rt_reader_read(r, 9, &mut out, err.as_mut_ptr(), 0),
            NONE
        );
        let r = agl_rt_reader_memory(agl_rt_memory(&text(b"abcdefg")), 3);
        assert_eq!(
            agl_rt_reader_read_all(r, 4, &mut out, err.as_mut_ptr(), 0),
            TOO_LONG
        );
        assert_eq!(
            agl_rt_reader_read(r, 9, &mut out, err.as_mut_ptr(), 0),
            SOME
        );
        assert_eq!(view(&out), b"g");
    }

    #[test]
    fn read_until_gathers_over_a_one_byte_buffer() {
        let mut err = [0u8; 64];
        let r = agl_rt_reader_memory(agl_rt_memory(&text(b"ab;cd")), 1);
        let mut got = Vec::new();
        loop {
            let mut out = empty();
            match agl_rt_reader_read_until(r, i64::from(b';'), 10, &mut out, err.as_mut_ptr(), 0) {
                SOME => got.push(view(&out).to_vec()),
                st => {
                    assert_eq!(st, NONE);
                    break;
                }
            }
            agl_rt_str_release(out.ptr);
        }
        assert_eq!(got, [b"ab;".to_vec(), b"cd".to_vec()]);
        agl_rt_reader_drop(r.cast());
    }

    #[test]
    fn a_top_up_over_one_byte_fills_is_linear_and_in_order() {
        /// A package `fill` giving one digit a call, the next of a counter
        /// kept in the box's value.
        extern "C" fn digit(
            v: *mut u8,
            out: *mut Str,
            _max: i64,
            _err: *mut u8,
            _site: i32,
        ) -> i64 {
            // SAFETY: the box's value is the counter; `out` is a slot.
            unsafe {
                let n = v.cast::<i64>().read();
                v.cast::<i64>().write(n + 1);
                out.write(text(&[b'0' + (n % 10) as u8]));
            }
            1
        }
        let b = new_obj(16);
        // SAFETY: a fresh box: its count word, then the counter.
        unsafe {
            b.cast::<i64>().write(1);
            b.add(8).cast::<i64>().write(0);
        }
        let r = agl_rt_reader_package(b, None, digit, 1);
        let mut err = [0u8; 64];
        let mut out = empty();
        // Copying every byte buffered so far on each fill took seconds
        // here; gathering them once takes milliseconds.
        let n = 1_000_000;
        let start = std::time::Instant::now();
        assert_eq!(
            agl_rt_reader_read_exact(r, n, &mut out, err.as_mut_ptr(), 0),
            SOME
        );
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
        let got = view(&out);
        assert_eq!(got.len(), n as usize);
        assert_eq!(got.get(..12), Some(&b"012345678901"[..]));
        agl_rt_str_release(out.ptr);
        agl_rt_reader_drop(r.cast());
    }
}
