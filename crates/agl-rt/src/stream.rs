//! Stream readers over memory, package sources and other readers, and
//! writers over package sinks and other writers (DOC-SPEC 13, "Streams";
//! designs 743, 749, 757), a port of `agl-interp`'s `natives/stream.rs`
//! `Reader` and `Writer`.
//!
//! A `Memory` and a `Reader` are counted objects; the emitted code holds
//! a pointer to one. A reader owns its source: a `Memory`, another
//! reader, or a box `{ count, value }` of a package type. Such a reader
//! is stepped: it gives [`NEED`] and the emitted code calls the type's
//! `fill` directly, until `boxed()` gives it a thunk to call (design
//! 759). Its buffer is a counted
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
/// A stepped package reader in the chain needs its `fill` called: the
/// emitted driver calls it directly, supplies the result and calls the
/// member again, which goes on where it stopped (design 759). Outside
/// every code a member, `copy_to` or a writer gives otherwise.
pub(crate) const NEED: i32 = 16;

/// What a fill thunk returns besides a buffer length.
pub(crate) const FILL_NONE: i64 = -1;
pub(crate) const FILL_ERR: i64 = -2;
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
    kind: Kind,
    /// A package source's fill thunk once `boxed()` set it; until then
    /// the package reader is stepped.
    fill: Option<Fill>,
    /// The `max` a stepped reader's [`NEED`] asked for.
    want: i64,
    /// A stepped reader's fill result, supplied by the emitted driver:
    /// the thunk's return and, when it is not negative, its buffer.
    supplied: Option<(i64, Str)>,
    /// The progress a member kept when it returned [`NEED`], taken back
    /// when it is called again. One member runs on a reader at a time.
    saved: Option<Saved>,
}

/// What a reader's source is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Memory,
    /// Another reader, read with its `read`.
    Nested,
    /// A box `{ count, value }` of a package source type.
    Package,
}

/// A member's local progress over refills: which member kept it, the
/// bytes it gathered and, for `copy_to`, the bytes it copied.
struct Saved {
    member: Member,
    acc: Gathered,
    total: i64,
}

/// The member that kept a [`Saved`]. `peek` and `read_exact` share
/// [`Member::TopUp`]: what `top_up` gathers is the same for both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Member {
    Line,
    TopUp,
    Until,
    All,
    Copy,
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
    crate::sys::bytes(s)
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

fn new_reader(src: *mut u8, src_drop: Drop, kind: Kind, size: i64) -> *mut Reader {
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
            kind,
            fill: None,
            want: 0,
            supplied: None,
            saved: None,
        });
    }
    r
}

/// `Reader.over` or `Reader.sized` of memory `m`, of which the reader
/// takes one more owner; `size` is the buffer (ST-3).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_memory(m: *mut Memory, size: i64) -> *mut Reader {
    count::retain(m.cast());
    new_reader(m.cast(), Some(agl_rt_memory_drop), Kind::Memory, size)
}

/// `Reader.over` or `Reader.sized` of reader `inner`, of which the reader
/// takes one more owner: its refills are `inner`'s reads, and dropping or
/// closing the reader drops its owner of `inner` (ST-1).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_reader(inner: *mut Reader, size: i64) -> *mut Reader {
    count::retain(inner.cast());
    new_reader(inner.cast(), Some(agl_rt_reader_drop), Kind::Nested, size)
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
/// holds (its abandon). The reader is stepped: the emitted code calls
/// its type's `fill` when a member gives [`NEED`] (design 759).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_package(b: *mut u8, drop: Drop, size: i64) -> *mut Reader {
    new_reader(b, drop, Kind::Package, size)
}

/// The reader at the end of `r`'s chain of nested readers.
fn innermost(mut r: *mut Reader) -> *mut Reader {
    // SAFETY: a live reader, whose open nested source is a live reader.
    unsafe {
        while (*r).kind == Kind::Nested && !(*r).src.is_null() {
            r = (*r).src.cast();
        }
    }
    r
}

/// After a member of `r` gave [`NEED`]: the value in the box of the
/// stepped package reader in `r`'s chain that asked, with the `max` it
/// wants at `max`, for the emitted code to call its `fill` with. Null
/// when no reader in the chain is a package one, which a [`NEED`] rules
/// out.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_needy(r: *mut Reader, max: *mut i64) -> *mut u8 {
    let s = innermost(r);
    // SAFETY: a live reader and a slot for the count; the box's value
    // follows its count word.
    unsafe {
        if (*s).kind != Kind::Package || (*s).src.is_null() {
            return core::ptr::null_mut();
        }
        max.write((*s).want);
        (*s).src.add(8)
    }
}

/// Hands the stepped reader in `r`'s chain the result of the `fill` the
/// emitted code called for its [`NEED`]: `n` as a fill thunk returns
/// it, and the buffer at `out` when `n` is not negative. Its next refill
/// takes it as if its thunk had just returned it.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_supply(r: *mut Reader, n: i64, out: *const Str) {
    let s = innermost(r);
    // SAFETY: a live reader; the thunk wrote a buffer at `out` when it
    // gave a length.
    unsafe {
        let buf = if n >= 0 { out.read() } else { empty() };
        if let Some((_, old)) = (*s).supplied.replace((n, buf)) {
            agl_rt_str_release(old.ptr);
        }
        (*s).want = 0;
    }
}

/// `Reader.boxed`: the package reader at the end of `r`'s chain calls
/// its `fill` through thunk `fill` from now on, the one indirect call per
/// refill DOC-SPEC 13 allows `boxed()`. A chain over memory is unchanged.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_reader_boxed(r: *mut Reader, fill: Fill) {
    let s = innermost(r);
    // SAFETY: a live reader.
    unsafe {
        if (*s).kind == Kind::Package {
            (*s).fill = Some(fill);
        }
    }
}

/// Keeps `member`'s `acc` and `total` on `r` for its next call, and
/// gives [`NEED`].
fn save(r: *mut Reader, member: Member, acc: Gathered, total: i64) -> i32 {
    // SAFETY: a live reader, whose kept progress the member's `resume`
    // took on entry.
    unsafe { (*r).saved = Some(Saved { member, acc, total }) };
    NEED
}

/// The progress `member` kept on `r` when it gave [`NEED`], if any.
///
/// The emitted driver calls the member again once it has supplied the
/// fill. Another task may run in between, in the `fill` or at the driver's
/// preemption check, but none that can call a member on `r`: a reader is a
/// resource, with one owner. So what is kept is the calling member's.
/// Progress another member kept is released, not resumed, should that
/// premise ever break.
fn resume(r: *mut Reader, member: Member) -> Option<Saved> {
    // SAFETY: a live reader.
    let s = unsafe { (*r).saved.take() }?;
    if s.member == member {
        return Some(s);
    }
    agl_rt_str_release(s.acc.p);
    None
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
        if let Some((_, b)) = (*r).supplied.take() {
            agl_rt_str_release(b.ptr);
        }
        if let Some(s) = (*r).saved.take() {
            agl_rt_str_release(s.acc.p);
        }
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
    let (src, fill, kind) = unsafe { ((*r).src, (*r).fill, (*r).kind) };
    if src.is_null() {
        return NONE;
    }
    let n = match (kind, fill) {
        (Kind::Nested, _) => return agl_rt_reader_read(src.cast(), max, out, err, site),
        (Kind::Memory, _) => {
            return if memory_take(src.cast(), max, out) {
                SOME
            } else {
                NONE
            };
        }
        // SAFETY: the box's value follows its count word.
        (Kind::Package, Some(fill)) => fill(unsafe { src.add(8) }, out, max, err, site),
        // A stepped reader: the result the driver supplied, else ask.
        // SAFETY: a live reader and a slot for a `Str`.
        (Kind::Package, None) => match unsafe { (*r).supplied.take() } {
            Some((n, buf)) => {
                if n >= 0 {
                    // SAFETY: a slot for a `Str`.
                    unsafe { out.write(buf) };
                }
                n
            }
            None => {
                // SAFETY: a live reader.
                unsafe { (*r).want = max };
                return NEED;
            }
        },
    };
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
        crate::positions::filled(self.p, self.cap, self.len);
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
        #[cfg(test)]
        tests::note_copied(b.len() + if need > self.cap { self.len } else { 0 });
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
    let mut acc = resume(r, Member::Line).map_or_else(Gathered::new, |s| s.acc);
    let line = loop {
        match refill(r, err, site) {
            SOME => {}
            NONE if acc.len > 0 => break acc.done(),
            NEED => return save(r, Member::Line, acc, 0),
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
    // Resumed, the unread bytes are in `acc` already.
    let mut acc = resume(r, Member::TopUp).map_or_else(
        || {
            let mut a = Gathered::new();
            a.push(buffered(r));
            a
        },
        |s| s.acc,
    );
    let st = loop {
        let mut got = empty();
        let st = src_fill(r, size.max(want - acc.len as i64), &mut got, err, site);
        if st == NEED {
            return save(r, Member::TopUp, acc, 0);
        }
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
    let mut acc = resume(r, Member::Until).map_or_else(Gathered::new, |s| s.acc);
    loop {
        match refill(r, err, site) {
            SOME => {}
            NONE if acc.len > 0 => break,
            NEED => return save(r, Member::Until, acc, 0),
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
    let mut acc = resume(r, Member::All).map_or_else(Gathered::new, |s| s.acc);
    loop {
        let mut got = empty();
        match agl_rt_reader_read(r, size, &mut got, err, site) {
            SOME => {}
            NONE => break,
            NEED => return save(r, Member::All, acc, 0),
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
    let mut total: i64 = resume(r, Member::Copy).map_or(0, |s| s.total);
    loop {
        let mut data = empty();
        match agl_rt_reader_read(r, chunk.max(1), &mut data, err, site) {
            SOME => {}
            NONE => {
                // SAFETY: a slot for the count.
                unsafe { out.write(total) };
                return OK;
            }
            NEED => return save(r, Member::Copy, Gathered::new(), total),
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

    /// A buffer of more than 256 bytes says how long its text is, not how
    /// much room it has.
    #[test]
    fn gathered_bytes_know_their_own_length() {
        let _g = crate::count::serial();
        for n in [255, 256, 257, 300, 511, 513] {
            let mut a = Gathered::new();
            for _ in 0..n {
                a.push(b"x");
            }
            let long = a.cap > 256;
            let s = a.done();
            assert_eq!(s.len, n);
            if long {
                assert_eq!(crate::positions::unread_len(s.ptr), Some(n as usize));
            }
            assert_eq!(crate::positions::len(&s), n as usize);
            agl_rt_str_release(s.ptr);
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
        assert_eq!((OK, KEPT, NEED), (0, 8, 16));
        assert_eq!((FILL_NONE, FILL_ERR, FILL_TRAP), (-1, -2, -3));
    }

    #[test]
    fn a_line_strips_its_newline_and_a_last_line_needs_none() {
        let _g = crate::count::serial();
        let want: Vec<Result<Vec<u8>, i32>> = ["one", "two", "", "last"]
            .iter()
            .map(|s| Ok(s.as_bytes().to_vec()))
            .collect();
        assert_eq!(lines(b"one\ntwo\r\n\nlast", 8192), want);
        assert_eq!(lines(b"one\ntwo\r\n\nlast", 2), want);
    }

    #[test]
    fn a_line_that_is_not_utf8_is_consumed() {
        let _g = crate::count::serial();
        assert_eq!(
            lines(b"\xff\nok\n", 3),
            vec![Err(NOT_UTF8), Ok(b"ok".to_vec())]
        );
    }

    #[test]
    fn a_read_gives_at_most_the_buffer_then_refills() {
        let _g = crate::count::serial();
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
        let _g = crate::count::serial();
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
        let _g = crate::count::serial();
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
        let _g = crate::count::serial();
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

    std::thread_local! {
        /// The bytes [`Gathered::push`] copied: appended, and moved when
        /// its buffer grew.
        static COPIED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    pub(super) fn note_copied(n: usize) {
        COPIED.with(|c| c.set(c.get() + n));
    }

    /// A box `{ count, value }` whose value is a counter at 0.
    fn counter_box() -> *mut u8 {
        let b = new_obj(16);
        // SAFETY: a fresh box: its count word, then the counter.
        unsafe {
            b.cast::<i64>().write(1);
            b.add(8).cast::<i64>().write(0);
        }
        b
    }

    /// Calls `call` until it gives no [`NEED`], each time calling `fill`
    /// for the stepped reader in `r`'s chain and supplying its result, as
    /// the emitted driver does (design 759). With no `fill`, a [`NEED`]
    /// fails the test.
    fn drive(r: *mut Reader, fill: Option<Fill>, e: *mut u8, mut call: impl FnMut() -> i32) -> i32 {
        loop {
            let st = call();
            if st != NEED {
                return st;
            }
            let fill = fill.expect("a boxed reader never asks");
            let mut max = 0;
            let v = agl_rt_reader_needy(r, &mut max);
            assert!(!v.is_null());
            let mut buf = empty();
            let k = fill(v, &mut buf, max, e, 0);
            agl_rt_reader_supply(r, k, &buf);
        }
    }

    /// A package `fill` giving one digit a call, the next of a counter
    /// kept in the box's value.
    extern "C" fn digit(v: *mut u8, out: *mut Str, _max: i64, _err: *mut u8, _site: i32) -> i64 {
        // SAFETY: the box's value is the counter; `out` is a slot.
        unsafe {
            let n = v.cast::<i64>().read();
            v.cast::<i64>().write(n + 1);
            out.write(text(&[b'0' + (n % 10) as u8]));
        }
        1
    }

    /// A million one-byte fills topped up into one buffer copy each byte
    /// a bounded number of times, the reader boxed or stepped: a stepped
    /// `top_up` keeps what it gathered across its [`NEED`]s rather than
    /// copying it again on each call.
    #[test]
    fn a_top_up_over_one_byte_fills_is_linear_and_in_order() {
        let _g = count::serial();
        let n: i64 = 1_000_000;
        for boxed in [true, false] {
            let live = count::stats()[0];
            let r = agl_rt_reader_package(counter_box(), None, 1);
            if boxed {
                agl_rt_reader_boxed(r, digit);
            }
            let mut err = [0u8; 64];
            let e = err.as_mut_ptr();
            let mut out = empty();
            COPIED.with(|c| c.set(0));
            let fill = (!boxed).then_some(digit as Fill);
            let st = drive(r, fill, e, || {
                agl_rt_reader_read_exact(r, n, &mut out, e, 0)
            });
            assert_eq!(st, SOME, "boxed {boxed}");
            // Appending is `n`; regrowing by doubling moves under `n` more.
            let copied = COPIED.with(std::cell::Cell::get);
            assert!(copied < 3 * n as usize, "boxed {boxed}: {copied} copied");
            let got = view(&out);
            assert_eq!(got.len(), n as usize);
            assert_eq!(got.get(..12), Some(&b"012345678901"[..]));
            agl_rt_str_release(out.ptr);
            count::release(r.cast(), Some(agl_rt_reader_drop));
            assert_eq!(count::stats()[0], live, "boxed {boxed}");
        }
    }

    /// A stepped reader dropped with a member's progress and a supplied
    /// fill waiting on it releases both, and a second `supply` releases
    /// the first: nothing is left live.
    #[test]
    fn a_stepped_reader_dropped_mid_member_leaves_nothing_live() {
        let _g = count::serial();
        let live = count::stats()[0];
        let r = agl_rt_reader_package(counter_box(), None, 4);
        let mut err = [0u8; 8];
        let e = err.as_mut_ptr();
        let mut out = empty();
        assert_eq!(agl_rt_reader_read_line(r, &mut out, e, 0), NEED);
        agl_rt_reader_supply(r, 2, &text(b"ab"));
        // The line has `ab` gathered when it asks again.
        assert_eq!(agl_rt_reader_read_line(r, &mut out, e, 0), NEED);
        agl_rt_reader_supply(r, 1, &text(b"c"));
        agl_rt_reader_supply(r, 1, &text(b"d"));
        count::release(r.cast(), Some(agl_rt_reader_drop));
        assert_eq!(count::stats()[0], live);
    }

    /// Progress one member kept is released, not resumed, by another.
    #[test]
    fn a_member_does_not_resume_another_members_progress() {
        let _g = count::serial();
        let live = count::stats()[0];
        let r = agl_rt_reader_package(counter_box(), None, 4);
        let mut err = [0u8; 8];
        let e = err.as_mut_ptr();
        let mut out = empty();
        assert_eq!(agl_rt_reader_read_line(r, &mut out, e, 0), NEED);
        agl_rt_reader_supply(r, 2, &text(b"ab"));
        assert_eq!(agl_rt_reader_read_line(r, &mut out, e, 0), NEED);
        agl_rt_reader_supply(r, 3, &text(b"cd;"));
        let semi = i64::from(b';');
        assert_eq!(agl_rt_reader_read_until(r, semi, 20, &mut out, e, 0), SOME);
        assert_eq!(view(&out), b"cd;");
        agl_rt_str_release(out.ptr);
        count::release(r.cast(), Some(agl_rt_reader_drop));
        assert_eq!(count::stats()[0], live);
    }

    /// `needy` finds no stepped reader in a chain over memory, nor in a
    /// package reader once closed, and leaves `max` alone.
    #[test]
    fn needy_is_null_with_no_open_package_reader() {
        let _g = count::serial();
        let live = count::stats()[0];
        let d = text(b"x");
        let m = agl_rt_memory(&d);
        agl_rt_str_release(d.ptr);
        let over_memory = agl_rt_reader_memory(m, 4);
        count::release(m.cast(), Some(agl_rt_memory_drop));
        let closed = agl_rt_reader_package(counter_box(), None, 4);
        agl_rt_reader_close(closed);
        for r in [over_memory, closed] {
            let mut max = 7;
            assert!(agl_rt_reader_needy(r, &mut max).is_null());
            assert_eq!(max, 7);
            count::release(r.cast(), Some(agl_rt_reader_drop));
        }
        assert_eq!(count::stats()[0], live);
    }

    /// One call of [`scripted`]: its bytes, at most `max` of them, or
    /// `None` for an error.
    const SCRIPT: [Option<&[u8]>; 11] = [
        Some(b"one\ntw"),
        Some(b"o\nabcdefgh"),
        Some(b"ij;kl"),
        Some(b"mn"),
        None,
        Some(b"pq\nrs"),
        Some(b"tuv"),
        None,
        Some(b"wxyz"),
        Some(b""),
        Some(b"end\n"),
    ];

    std::thread_local! {
        /// Each `max` [`scripted`] was called with.
        static MAXES: std::cell::RefCell<Vec<i64>> = const { std::cell::RefCell::new(Vec::new()) };
    }

    /// A package `fill` following [`SCRIPT`] by the call count in the
    /// box's value; past it, the end. An empty step breaks the contract.
    extern "C" fn scripted(v: *mut u8, out: *mut Str, max: i64, err: *mut u8, _site: i32) -> i64 {
        MAXES.with(|m| m.borrow_mut().push(max));
        // SAFETY: the box's value is the counter; `out` is a slot and
        // `err` one of 8 bytes here.
        unsafe {
            let n = v.cast::<i64>().read();
            v.cast::<i64>().write(n + 1);
            match SCRIPT.get(n as usize) {
                None => FILL_NONE,
                Some(None) => {
                    err.cast::<i64>().write(99);
                    FILL_ERR
                }
                Some(Some(b)) => {
                    let b = b.get(..(max as usize).min(b.len())).unwrap_or_default();
                    out.write(text(b));
                    b.len() as i64
                }
            }
        }
    }

    /// Every refilling member in turn over a reader over a package
    /// source of [`scripted`], nested in a second reader when `nested`:
    /// each member's code and bytes, and the `max` of every fill. Stepped
    /// unless `boxed`, a Rust driver standing for the emitted one.
    fn script_run(boxed: bool, nested: bool) -> (Vec<(i32, Vec<u8>)>, Vec<i64>) {
        MAXES.with(|m| m.borrow_mut().clear());
        let b = new_obj(16);
        // SAFETY: a fresh box: its count word, then the counter.
        unsafe {
            b.cast::<i64>().write(1);
            b.add(8).cast::<i64>().write(0);
        }
        let inner = agl_rt_reader_package(b, None, 3);
        let r = if nested {
            let r = agl_rt_reader_reader(inner, 4);
            count::release(inner.cast(), Some(agl_rt_reader_drop));
            r
        } else {
            inner
        };
        if boxed {
            agl_rt_reader_boxed(r, scripted);
        }
        let w = new_writer(
            sink_box(),
            None,
            Some((note_drain, no_finish)),
            2,
            (8, None, None),
        );
        let mut err = [0u8; 8];
        let e = err.as_mut_ptr();
        let mut got = Vec::new();
        for step in 0..12 {
            let mut out = empty();
            let mut n: i64 = 0;
            let call = || match step {
                0 | 1 | 6 | 11 => agl_rt_reader_read_line(r, &mut out, e, 0),
                2 => agl_rt_reader_peek(r, 4, &mut out, e, 0),
                3 => agl_rt_reader_read_exact(r, 5, &mut out, e, 0),
                4 => agl_rt_reader_read_until(r, i64::from(b';'), 20, &mut out, e, 0),
                5 => agl_rt_reader_read(r, 2, &mut out, e, 0),
                7 => agl_rt_copy_to(r, w, 3, &mut n, e, 0),
                8 => agl_rt_reader_read(r, 9, &mut out, e, 0),
                9 => agl_rt_reader_read_all(r, 100, &mut out, e, 0),
                _ => agl_rt_reader_peek(r, 2, &mut out, e, 0),
            };
            let st = drive(r, (!boxed).then_some(scripted as Fill), e, call);
            let bytes = match (st, step) {
                (OK, 7) => n.to_string().into_bytes(),
                (SOME, _) => view(&out).to_vec(),
                _ => Vec::new(),
            };
            got.push((st, bytes));
        }
        agl_rt_reader_drop(r.cast());
        agl_rt_writer_drop(w.cast());
        (got, MAXES.with(|m| m.borrow().clone()))
    }

    /// Design 759: a stepped reader, its `fill` called by a driver, gives
    /// every member the same bytes and codes, and asks for the same `max`
    /// each time, as the same reader calling its thunk; an error mid-line
    /// and a broken contract included.
    #[test]
    fn a_stepped_reader_reads_as_a_boxed_one() {
        let _g = count::serial();
        for nested in [false, true] {
            let boxed = script_run(true, nested);
            let stepped = script_run(false, nested);
            assert_eq!(stepped, boxed, "nested {nested}");
            let codes: Vec<i32> = boxed.0.iter().map(|(c, _)| *c).collect();
            assert!(codes.contains(&ERR), "{codes:?}");
            assert!(codes.contains(&CONTRACT), "{codes:?}");
            // A fill drops what passes its `max`: 3 for the inner buffer,
            // 4 when the outer one reads past it.
            let first: &[u8] = if nested { b"one" } else { b"oneo" };
            assert_eq!(boxed.0.first().map(|(_, b)| b.as_slice()), Some(first));
        }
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
