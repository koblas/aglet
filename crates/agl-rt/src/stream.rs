//! Stream readers over memory, package sources and other readers, and
//! writers over package sinks and other writers (DOC-SPEC 13, "Streams";
//! designs 743, 749, 757), a port of `agl-interp`'s `natives/stream.rs`
//! `Reader` and `Writer`.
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
    if n == FILL_NONE {
        return NONE;
    }
    let st = thunk_code(n, SOME);
    if st == SOME && (n == 0 || n > max) {
        // SAFETY: the thunk wrote the buffer to `out`.
        agl_rt_str_release(unsafe { (*out).ptr });
        return CONTRACT;
    }
    st
}

/// A package thunk's return `n` (`fill`, `drain`, `finish`) as a member's
/// code: [`ERR`] for `-2`, [`TRAP`] for `-3` or below, `ok` otherwise.
fn thunk_code(n: i64, ok: i32) -> i32 {
    match n {
        FILL_ERR => ERR,
        n if n <= FILL_TRAP => TRAP,
        _ => ok,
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
#[repr(C)]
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

/// `Ok(())`, or `Ok(n)` of `copy_to` with `n` at its `out`.
pub(crate) const OK: i32 = 0;
/// The writer's kept error, copied to the member's `err`: the caller
/// takes an owner of its copy, the writer keeps its own (ST-17).
pub(crate) const KEPT: i32 = 8;

/// A package sink's drain: the bytes at `data` to the value at `v`,
/// called from the member at location `site`. `0` for `Ok(())`; `-2`
/// with the error moved to `err`; `-3` for a trap, noted pending.
pub(crate) type DrainFn = extern "C" fn(*mut u8, *const Str, *mut u8, i32) -> i64;

/// A package sink's finish, which takes the value at `v`: codes as
/// [`DrainFn`].
pub(crate) type FinishFn = extern "C" fn(*mut u8, *mut u8, i32) -> i64;

/// A buffered writer (ST-3): `buf` holds what no drain took yet, a fresh
/// text buffer after each drain, which may keep the one it was given.
/// The kept error, `err_bytes` of it, follows the struct; `err_retain`
/// and `err_drop` add and drop an owner of what it holds.
#[repr(C)]
pub struct Writer {
    count: i64,
    buf: Gathered,
    size: i64,
    /// A box `{ count, value }` of a package sink, or an inner writer;
    /// null once finished.
    snk: *mut u8,
    snk_drop: Drop,
    /// `None` for an inner writer, drained with its `write`.
    drain: Option<DrainFn>,
    finish: Option<FinishFn>,
    broken: bool,
    err_bytes: i64,
    err_retain: Drop,
    err_drop: Drop,
}

fn new_writer(
    snk: *mut u8,
    snk_drop: Drop,
    fns: Option<(DrainFn, FinishFn)>,
    size: i64,
    err: (i64, Drop, Drop),
) -> *mut Writer {
    let (err_bytes, err_retain, err_drop) = err;
    let bytes = core::mem::size_of::<Writer>() + usize::try_from(err_bytes).unwrap_or(0);
    let w: *mut Writer = new_obj(bytes).cast();
    // SAFETY: a fresh block the size of a `Writer` and its kept error.
    unsafe {
        w.write(Writer {
            count: 1,
            buf: Gathered::new(),
            size: size.max(1),
            snk,
            snk_drop,
            drain: fns.map(|f| f.0),
            finish: fns.map(|f| f.1),
            broken: false,
            err_bytes: err_bytes.max(0),
            err_retain,
            err_drop,
        });
    }
    w
}

/// Where writer `w`'s kept error lives.
fn kept_at(w: *mut Writer) -> *mut u8 {
    // SAFETY: the kept error follows the struct in the same block.
    unsafe { w.cast::<u8>().add(core::mem::size_of::<Writer>()) }
}

/// Copies `w`'s kept error to `err`: [`KEPT`].
fn give_kept(w: *mut Writer, err: *mut u8) -> i32 {
    // SAFETY: a broken writer; `err` is a slot for the error.
    unsafe { core::ptr::copy_nonoverlapping(kept_at(w), err, (*w).err_bytes as usize) };
    KEPT
}

/// `Writer.over` of a package sink: `b` is a box `{ count, value }` the
/// writer takes, `drop` releases what the value holds (its abandon),
/// `drain` and `finish` the thunks of its type's members. `err` is the
/// size of `stream.Error | Cancelled` and its retain and release.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_package(
    b: *mut u8,
    drop: Drop,
    drain: DrainFn,
    finish: FinishFn,
    size: i64,
    err_bytes: i64,
    err_retain: Drop,
    err_drop: Drop,
) -> *mut Writer {
    let err = (err_bytes, err_retain, err_drop);
    new_writer(b, drop, Some((drain, finish)), size, err)
}

/// `Writer.over` of writer `inner`, of which the writer takes one more
/// owner: its drains are `inner`'s writes, its finish `inner`'s finish.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_writer(
    inner: *mut Writer,
    size: i64,
    err_bytes: i64,
    err_retain: Drop,
    err_drop: Drop,
) -> *mut Writer {
    count::retain(inner.cast());
    let err = (err_bytes, err_retain, err_drop);
    new_writer(inner.cast(), Some(agl_rt_writer_drop), None, size, err)
}

/// The last owner of writer `w` went: its buffer and kept error are
/// released and its sink abandoned, running no sink code (ST-1). Only
/// releases: a crossing walk calls it too.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_drop(w: *mut u8) {
    let w: *mut Writer = w.cast();
    // SAFETY: a writer whose last owner went.
    unsafe {
        count::release((*w).snk, (*w).snk_drop);
        agl_rt_str_release((*w).buf.p);
        if (*w).broken
            && let Some(d) = (*w).err_drop
        {
            d(kept_at(w));
        }
    }
}

/// Drains `data` into `w`'s sink. A failure breaks the writer, which
/// keeps the error (ST-17): [`OK`], [`KEPT`] or [`TRAP`].
fn writer_drain(w: *mut Writer, data: *const Str, err: *mut u8, site: i32) -> i32 {
    // SAFETY: a live writer.
    let (snk, drain) = unsafe { ((*w).snk, (*w).drain) };
    if snk.is_null() {
        return OK;
    }
    let st = match drain {
        // SAFETY: the box's value follows its count word.
        Some(f) => thunk_code(f(unsafe { snk.add(8) }, data, err, site), OK),
        None => agl_rt_writer_write(snk.cast(), data, err, site),
    };
    if st == OK || st == TRAP {
        return st;
    }
    // SAFETY: a live writer; `err` holds the error, `err_bytes` of it.
    unsafe {
        core::ptr::copy_nonoverlapping(err, kept_at(w), (*w).err_bytes as usize);
        (*w).broken = true;
        // An inner writer's error is a copy: this writer takes an owner.
        if st == KEPT
            && let Some(r) = (*w).err_retain
        {
            r(kept_at(w));
        }
    }
    KEPT
}

/// `Writer.write(data)` (also `drain`, `write_string`): buffered, the
/// buffer drained first when `data` would pass its size, and `data`
/// drained directly when at least that size (ST-3, ST-30).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_write(
    w: *mut Writer,
    data: *const Str,
    err: *mut u8,
    site: i32,
) -> i32 {
    // SAFETY: a live writer; the emitted code passes a live `Str`.
    let (broken, held, size, d) = unsafe { ((*w).broken, (*w).buf.len, (*w).size, &*data) };
    if broken {
        return give_kept(w, err);
    }
    if (held as i64).saturating_add(d.len) > size {
        let st = agl_rt_writer_flush(w, err, site);
        if st != OK {
            return st;
        }
        if d.len >= size {
            return writer_drain(w, data, err, site);
        }
    }
    // SAFETY: a live writer.
    unsafe { (*w).buf.push(view(d)) };
    OK
}

/// `Writer.flush()`: drains the buffer when it holds anything.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_flush(w: *mut Writer, err: *mut u8, site: i32) -> i32 {
    // SAFETY: a live writer.
    let (broken, held) = unsafe { ((*w).broken, (*w).buf.len) };
    if broken {
        return give_kept(w, err);
    }
    if held == 0 {
        return OK;
    }
    // SAFETY: a live writer; the buffer goes to the drain whole.
    let data = unsafe { core::mem::replace(&mut (*w).buf, Gathered::new()).done() };
    let st = writer_drain(w, &data, err, site);
    agl_rt_str_release(data.ptr);
    st
}

/// `Writer.finish()`: flushes, then finishes the sink: [`OK`], [`ERR`]
/// (the sink's finish failed), [`KEPT`] or [`TRAP`]. The sink is gone
/// after, unless the flush failed: then the writer's last owner abandons
/// it. The writer itself goes with its last owner.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_writer_finish(w: *mut Writer, err: *mut u8, site: i32) -> i32 {
    let st = agl_rt_writer_flush(w, err, site);
    if st != OK {
        return st;
    }
    // SAFETY: a live writer, whose sink nothing uses after `finish`.
    let (snk, finish) = unsafe {
        let s = (*w).snk;
        (*w).snk = core::ptr::null_mut();
        (s, (*w).finish)
    };
    if snk.is_null() {
        return OK;
    }
    match finish {
        Some(f) => {
            // SAFETY: the box's value follows its count word.
            let n = f(unsafe { snk.add(8) }, err, site);
            // The thunk took the value: the box goes without its drop.
            count::release(snk, None);
            thunk_code(n, OK)
        }
        None => {
            let st = agl_rt_writer_finish(snk.cast(), err, site);
            if st == KEPT {
                // `err` is a copy of the inner writer's kept error, which
                // it must hold until the caller takes its own owner: the
                // writer's last owner abandons the inner one.
                // SAFETY: a live writer.
                unsafe { (*w).snk = snk };
            } else {
                count::release(snk, Some(agl_rt_writer_drop));
            }
            st
        }
    }
}

/// `r.copy_to(w)`: reads `r` up to `chunk` bytes at a time, the default
/// buffer the emitter passes (its `BUFFER`), and writes each chunk to
/// `w`, a chunk read before `w` is asked (ST-29); no flush (ST-12). At
/// the end [`OK`] with the bytes copied at `out`; otherwise the reader's
/// or the writer's code.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_copy_to(
    r: *mut Reader,
    w: *mut Writer,
    chunk: i64,
    out: *mut i64,
    err: *mut u8,
    site: i32,
) -> i32 {
    let mut total: i64 = 0;
    loop {
        let mut data = empty();
        match agl_rt_reader_read(r, chunk.max(1), &mut data, err, site) {
            SOME => {}
            NONE => {
                // SAFETY: a slot for the count.
                unsafe { out.write(total) };
                return OK;
            }
            st => return st,
        }
        total = total.saturating_add(data.len);
        let st = agl_rt_writer_write(w, &data, err, site);
        agl_rt_str_release(data.ptr);
        if st != OK {
            return st;
        }
    }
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
        assert_eq!((OK, KEPT), (0, 8));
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

    std::thread_local! {
        /// The lengths a test sink was drained with.
        static DRAINED: std::cell::RefCell<Vec<i64>> = const { std::cell::RefCell::new(Vec::new()) };
        /// Retains and drops of a kept error, by the test helpers.
        static KEPT_OPS: std::cell::Cell<(i64, i64)> = const { std::cell::Cell::new((0, 0)) };
    }

    extern "C" fn note_drain(_v: *mut u8, data: *const Str, _err: *mut u8, _site: i32) -> i64 {
        // SAFETY: the writer passes a live `Str`.
        let n = unsafe { (*data).len };
        DRAINED.with(|d| d.borrow_mut().push(n));
        0
    }

    extern "C" fn refuse_drain(_v: *mut u8, data: *const Str, err: *mut u8, _site: i32) -> i64 {
        // SAFETY: as `note_drain`; `err` is a slot of 8 bytes here.
        let n = unsafe { (*data).len };
        DRAINED.with(|d| d.borrow_mut().push(n));
        unsafe { err.cast::<i64>().write(77) };
        -2
    }

    extern "C" fn no_finish(_v: *mut u8, _err: *mut u8, _site: i32) -> i64 {
        panic!("a test sink was finished");
    }

    extern "C" fn refuse_finish(_v: *mut u8, err: *mut u8, _site: i32) -> i64 {
        // SAFETY: `err` is a slot of 8 bytes here.
        unsafe { err.cast::<i64>().write(78) };
        -2
    }

    /// A package sink's finish that fails gives [`ERR`] with its error,
    /// and the sink's box goes all the same: the thunk took the value.
    #[test]
    fn a_failed_package_finish_gives_err_and_frees_the_sink_box() {
        let _g = count::serial();
        let kept = (8, None, None);
        let b = sink_box();
        let w = new_writer(b, None, Some((note_drain, refuse_finish)), 8, kept);
        let live = count::stats()[0];
        crate::sys::LAST_FREED.store(core::ptr::null_mut(), core::sync::atomic::Ordering::Relaxed);
        let mut err = [0u8; 8];
        assert_eq!(agl_rt_writer_finish(w, err.as_mut_ptr(), 0), ERR);
        assert_eq!(i64::from_ne_bytes(err), 78);
        let freed = crate::sys::LAST_FREED.load(core::sync::atomic::Ordering::Relaxed);
        assert_eq!(freed, b);
        assert_eq!(count::stats()[0], live - 1);
        count::release(w.cast(), Some(agl_rt_writer_drop));
    }

    extern "C" fn retain_kept(_p: *mut u8) {
        KEPT_OPS.with(|k| k.set((k.get().0 + 1, k.get().1)));
    }

    /// A nested `finish` whose inner flush fails gives the inner writer's
    /// kept error, still held: the outer writer's last owner drops it.
    #[test]
    fn a_nested_finish_keeps_the_inner_error_until_the_writer_goes() {
        let _g = count::serial();
        DRAINED.with(|d| d.borrow_mut().clear());
        KEPT_OPS.with(|k| k.set((0, 0)));
        let kept = (
            8,
            Some(retain_kept as extern "C" fn(*mut u8)),
            Some(drop_kept as extern "C" fn(*mut u8)),
        );
        let inner = new_writer(sink_box(), None, Some((refuse_drain, no_finish)), 4, kept);
        let outer = agl_rt_writer_writer(inner, 4, kept.0, kept.1, kept.2);
        count::release(inner.cast(), Some(agl_rt_writer_drop));
        let mut err = [0u8; 8];
        assert_eq!(write(outer, 1, &mut err), OK);
        assert_eq!(agl_rt_writer_finish(outer, err.as_mut_ptr(), 0), KEPT);
        assert_eq!(i64::from_ne_bytes(err), 77);
        assert_eq!(KEPT_OPS.with(|k| k.get()), (0, 0));
        count::release(outer.cast(), Some(agl_rt_writer_drop));
        assert_eq!(KEPT_OPS.with(|k| k.get()), (0, 1));
    }

    extern "C" fn drop_kept(_p: *mut u8) {
        KEPT_OPS.with(|k| k.set((k.get().0, k.get().1 + 1)));
    }

    fn sink_box() -> *mut u8 {
        let b = new_obj(16);
        // SAFETY: a fresh box: its count word, then an unused value.
        unsafe { b.cast::<i64>().write(1) };
        b
    }

    fn write(w: *mut Writer, n: usize, err: &mut [u8; 8]) -> i32 {
        let s = text(&vec![b'x'; n]);
        let st = agl_rt_writer_write(w, &s, err.as_mut_ptr(), 0);
        agl_rt_str_release(s.ptr);
        st
    }

    /// ST-3 and ST-30: the buffer drains only when a write would pass it,
    /// and a write at least its size then drains directly.
    #[test]
    fn a_writer_drains_when_a_write_would_pass_its_buffer() {
        let _g = count::serial();
        DRAINED.with(|d| d.borrow_mut().clear());
        let kept = (8, None, None);
        let w = new_writer(sink_box(), None, Some((note_drain, no_finish)), 8, kept);
        let mut err = [0u8; 8];
        for n in [5, 4, 8] {
            assert_eq!(write(w, n, &mut err), OK);
        }
        agl_rt_writer_drop(w.cast());
        let w = new_writer(sink_box(), None, Some((note_drain, no_finish)), 8, kept);
        assert_eq!(write(w, 8, &mut err), OK);
        assert_eq!(agl_rt_writer_flush(w, err.as_mut_ptr(), 0), OK);
        assert_eq!(agl_rt_writer_flush(w, err.as_mut_ptr(), 0), OK);
        agl_rt_writer_drop(w.cast());
        assert_eq!(DRAINED.with(|d| d.borrow().clone()), [5, 4, 8, 8]);
    }

    /// ST-17: a failed drain breaks a writer over a writer at both
    /// levels; each keeps an owner of the error, and later members give
    /// it without draining.
    #[test]
    fn a_failed_drain_breaks_both_writers_and_each_keeps_the_error() {
        let _g = count::serial();
        DRAINED.with(|d| d.borrow_mut().clear());
        KEPT_OPS.with(|k| k.set((0, 0)));
        let kept = (
            8,
            Some(retain_kept as extern "C" fn(*mut u8)),
            Some(drop_kept as extern "C" fn(*mut u8)),
        );
        let inner = new_writer(sink_box(), None, Some((refuse_drain, no_finish)), 4, kept);
        let outer = agl_rt_writer_writer(inner, 4, kept.0, kept.1, kept.2);
        count::release(inner.cast(), Some(agl_rt_writer_drop));
        let mut err = [0u8; 8];
        assert_eq!(write(outer, 9, &mut err), KEPT);
        assert_eq!(i64::from_ne_bytes(err), 77);
        assert_eq!(write(outer, 1, &mut err), KEPT);
        assert_eq!(agl_rt_writer_flush(outer, err.as_mut_ptr(), 0), KEPT);
        assert_eq!(DRAINED.with(|d| d.borrow().clone()), [9]);
        assert_eq!(KEPT_OPS.with(|k| k.get()), (1, 0));
        count::release(outer.cast(), Some(agl_rt_writer_drop));
        assert_eq!(KEPT_OPS.with(|k| k.get()), (1, 2));
    }
}
