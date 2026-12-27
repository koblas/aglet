//! JSON text for `json.encode` and `http.json` (DOC-SPEC 13, "Time and
//! JSON"; design 803): the writer the emitted encoders drive, its text
//! forms ported from `agl-interp`'s `natives/json.rs` and `jsontext.rs`.
//!
//! An encoder `(ptr w, ptr value)` writes the scalar parts of the value
//! and pushes the rest as pieces, last first; [`agl_rt_jw_run`] drains
//! them, so encoding takes constant native stack at any depth (JS-9). A
//! piece points into the encoded value, which the caller keeps alive
//! until the run ends.

use crate::Str;
use crate::grow::Grow;
use crate::sys::{alloc, free_raw};
use core::ptr::null_mut;

/// An encoder: writes the value at the pointer, pushing its parts.
pub type Enc = extern "C" fn(*mut Writer, *const u8);

/// One piece of work: a value and its encoder, or text of `n` bytes.
#[derive(Clone, Copy)]
struct Piece {
    enc: Option<Enc>,
    p: *const u8,
    n: usize,
}

/// The output so far and the pieces still to write.
pub struct Writer {
    out: Grow<u8>,
    work: Grow<Piece>,
    /// Where the entries of the tables being written are in `out`
    /// ([`sort_piece`]).
    marks: Grow<usize>,
}

fn writer<'a>(w: *mut Writer) -> &'a mut Writer {
    // SAFETY: the emitted code passes the writer `agl_rt_jw_new` made.
    unsafe { &mut *w }
}

impl Writer {
    fn text(&mut self, t: &'static [u8]) {
        self.work.push(Piece {
            enc: None,
            p: t.as_ptr(),
            n: t.len(),
        });
    }

    fn value(&mut self, enc: Option<Enc>, p: *const u8) {
        self.work.push(Piece { enc, p, n: 0 });
    }

    /// Drains the pieces into the output.
    fn run(&mut self) {
        let me: *mut Writer = self;
        while let Some(piece) = self.work.pop() {
            match piece.enc {
                Some(enc) => enc(me, piece.p),
                None => {
                    // SAFETY: a text piece is `n` static bytes.
                    let t = unsafe { core::slice::from_raw_parts(piece.p, piece.n) };
                    self.out.extend(t);
                }
            }
        }
    }
}

/// Appends `s` as a JSON string: `"` and `\` escaped, control characters
/// as `\n`, `\r`, `\t` or `\u00XX`, everything else as it is.
pub(crate) fn write_str(s: &[u8], out: &mut Grow<u8>) {
    out.push(b'"');
    for &b in s {
        match b {
            b'"' => out.extend(b"\\\""),
            b'\\' => out.extend(b"\\\\"),
            b'\n' => out.extend(b"\\n"),
            b'\r' => out.extend(b"\\r"),
            b'\t' => out.extend(b"\\t"),
            b if b < 0x20 => {
                let hex = b"0123456789abcdef";
                out.extend(b"\\u00");
                out.push(hex.get(usize::from(b >> 4)).copied().unwrap_or(b'0'));
                out.push(hex.get(usize::from(b & 15)).copied().unwrap_or(b'0'));
            }
            b => out.push(b),
        }
    }
    out.push(b'"');
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Appends `data` as standard padded base64.
fn write_base64(data: &[u8], out: &mut Grow<u8>) {
    for chunk in data.chunks(3) {
        let b = |i: usize| u32::from(chunk.get(i).copied().unwrap_or(0));
        let n = (b(0) << 16) | (b(1) << 8) | b(2);
        for k in 0..4 {
            if k <= chunk.len() {
                let idx = (n >> (18 - 6 * k)) & 63;
                out.push(B64.get(idx as usize).copied().unwrap_or(b'='));
            } else {
                out.push(b'=');
            }
        }
    }
}

/// `f` as a JSON number, or as `"NaN"`, `"Infinity"` or `"-Infinity"`
/// (decision JS-4).
fn write_float(f: f64, is32: bool, out: &mut Grow<u8>) {
    if f.is_nan() {
        out.extend(b"\"NaN\"");
    } else if f == f64::INFINITY {
        out.extend(b"\"Infinity\"");
    } else if f == f64::NEG_INFINITY {
        out.extend(b"\"-Infinity\"");
    } else {
        let mut b = crate::float::Buf::new();
        crate::float::float_text(f, is32, &mut b);
        out.extend(b.as_bytes());
    }
}

/// Starts encoding: an empty writer.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_new() -> *mut Writer {
    let w = alloc(size_of::<Writer>()).cast::<Writer>();
    // SAFETY: a fresh block sized for a `Writer`.
    unsafe {
        w.write(Writer {
            out: Grow::new(),
            work: Grow::new(),
            marks: Grow::new(),
        });
    }
    w
}

/// Writes the `n` bytes at `p` as they are.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_raw(w: *mut Writer, p: *const u8, n: i64) {
    // SAFETY: the emitted code passes `n` bytes of a constant.
    let t = unsafe { core::slice::from_raw_parts(p, n.max(0) as usize) };
    writer(w).out.extend(t);
}

/// Pushes text piece `p` of `n` bytes, a constant.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_text(w: *mut Writer, p: *const u8, n: i64) {
    writer(w).work.push(Piece {
        enc: None,
        p,
        n: n.max(0) as usize,
    });
}

/// Pushes the value at `p`, which `enc` writes.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_push(w: *mut Writer, enc: Enc, p: *const u8) {
    writer(w).value(Some(enc), p);
}

#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_bool(w: *mut Writer, b: bool) {
    writer(w)
        .out
        .extend(if b { b"true" as &[u8] } else { b"false" });
}

/// Writes `v`, read as unsigned when `unsigned` is set.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_int(w: *mut Writer, v: i64, unsigned: i32) {
    let mut buf = [0u8; 24];
    let at = if unsigned != 0 {
        crate::decimal(v.cast_unsigned(), false, &mut buf)
    } else {
        crate::decimal(v.unsigned_abs(), v < 0, &mut buf)
    };
    writer(w).out.extend(buf.get(at..).unwrap_or_default());
}

/// Writes `v`, a `Float32`'s value when `is32` is set (JS-4).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_float(w: *mut Writer, v: f64, is32: i32) {
    write_float(v, is32 != 0, &mut writer(w).out);
}

/// Writes string `s` quoted and escaped.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_str(w: *mut Writer, s: *const Str) {
    write_str(crate::sys::bytes(s), &mut writer(w).out);
}

/// Writes the `Char` of code point `c` as a string of one character.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_char(w: *mut Writer, c: u32) {
    let c = char::from_u32(c).unwrap_or_default();
    write_str(c.encode_utf8(&mut [0; 4]).as_bytes(), &mut writer(w).out);
}

/// Writes bytes `s` as quoted base64.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_bytes(w: *mut Writer, s: *const Str) {
    let out = &mut writer(w).out;
    out.push(b'"');
    write_base64(crate::sys::bytes(s), out);
    out.push(b'"');
}

/// Writes instant `ns` as quoted RFC 3339 text.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_instant(w: *mut Writer, ns: i64) {
    let mut b = crate::time::Buf::new();
    crate::time::write_rfc3339(ns, &mut b);
    write_str(b.as_bytes(), &mut writer(w).out);
}

/// An object key: the string at `p`, quoted.
extern "C" fn key_piece(w: *mut Writer, p: *const u8) {
    write_str(crate::sys::bytes(p.cast()), &mut writer(w).out);
}

/// Writes `[` and pushes the items of list `l` (`esize` bytes apart),
/// each written by `enc`, then `]`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_list(w: *mut Writer, l: *mut u8, esize: i64, enc: Enc) {
    let me = writer(w);
    let n = if l.is_null() { 0 } else { crate::list::len(l) };
    let esize = esize.max(0) as usize;
    me.out.push(b'[');
    me.text(b"]");
    for i in (0..n).rev() {
        me.value(Some(enc), crate::list::at(l, esize, i));
        if i > 0 {
            me.text(b",");
        }
    }
}

/// Notes how much is written: a table's entry or its key begins or ends.
extern "C" fn mark_piece(w: *mut Writer, _: *const u8) {
    let me = writer(w);
    me.marks.push(me.out.len());
}

/// The entries of a table are written, a mark at the start, the end of the
/// key and the end of each: sorts them, commas between, and drops their
/// marks. Where the piece points is how many there are, no address.
extern "C" fn sort_piece(w: *mut Writer, n: *const u8) {
    let me = writer(w);
    let from = me.marks.len().saturating_sub(n.addr() * 3);
    let mut spans = Grow::new();
    let marks = me.marks.as_slice().get(from..).unwrap_or_default();
    for &[start, key, end] in marks.as_chunks::<3>().0 {
        spans.push((start, key, end));
    }
    crate::table::sort_texts(&mut me.out, &mut spans);
    spans.free();
    me.marks.truncate(from);
}

/// Writes the entries, `esize` bytes each, of table `h` in the order of the
/// text of their keys (DOC-SPEC 13, "Order in `Map` and `Set`", rule 6): a
/// `Set`'s items by `venc` (`mode` 0); a `Map` as an object, its `String`
/// keys at the entry's start (1); or as an array of `[key, value]` pairs,
/// the key by `kenc` (2). The value is `voff` bytes into an entry.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_table(
    w: *mut Writer,
    h: *mut u8,
    esize: i64,
    kenc: Option<Enc>,
    venc: Enc,
    voff: i64,
    mode: i32,
) {
    let me = writer(w);
    let voff = voff.max(0) as usize;
    let (open, close): (u8, &'static [u8]) = if mode == 1 {
        (b'{', b"}")
    } else {
        (b'[', b"]")
    };
    me.out.push(open);
    me.text(close);
    if h.is_null() {
        return;
    }
    let n = crate::table::agl_rt_table_len(h).max(0) as usize;
    me.value(Some(sort_piece), core::ptr::without_provenance(n));
    let mark = |me: &mut Writer| me.value(Some(mark_piece), null_mut());
    for e in crate::table::entries(h, esize) {
        let v = e.wrapping_add(voff).cast_const();
        // Pushed in the reverse of the order they are written in.
        mark(me);
        match mode {
            0 => {
                mark(me);
                me.value(Some(venc), e);
            }
            1 => {
                me.value(Some(venc), v);
                me.text(b":");
                mark(me);
                me.value(Some(key_piece), e);
            }
            _ => {
                me.text(b"]");
                me.value(Some(venc), v);
                me.text(b",");
                mark(me);
                me.value(kenc, e);
                me.text(b"[");
            }
        }
        mark(me);
    }
}

/// Drains the pieces, writes the text to `out` as a new string and frees
/// the writer.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jw_run(w: *mut Writer, out: *mut Str) {
    let me = writer(w);
    me.run();
    let t = me.out.as_slice();
    let b = crate::count::text_buf(t.len());
    // SAFETY: a fresh buffer of `t.len()` bytes.
    unsafe { core::ptr::copy_nonoverlapping(t.as_ptr(), b, t.len()) };
    crate::sys::put_str(out, b, t.len());
    me.out.free();
    me.work.free();
    me.marks.free();
    free_raw(w.cast());
}

// ---- reading: `json.decode` and `json.parse` ----
//
// The reader builds a document: an arena of nodes over one byte buffer,
// a container's children contiguous in `kids` (an object's as key, value
// pairs, its keys string nodes). Emitted decoders walk it by node index
// (an `i64`) and report a failure through an [`JErr`], the messages and
// path exactly as `agl-interp`'s `DecodeError` gives them (JS-8).

/// The deepest nesting the reader accepts (JS-9).
const MAX_DEPTH: usize = 1_000;

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const NUM: u8 = 3;
const STR: u8 = 4;
const ARR: u8 = 5;
const OBJ: u8 = 6;

/// A JSON value: a scalar's text at `at` (`n` bytes) in `Doc::text`, or a
/// container's `n` items (members) from `at` in `Doc::kids`.
#[derive(Clone, Copy)]
struct Node {
    kind: u8,
    at: usize,
    n: usize,
}

/// A read JSON text.
pub struct Doc {
    nodes: Grow<Node>,
    kids: Grow<usize>,
    text: Grow<u8>,
    root: usize,
}

impl Doc {
    fn node(&self, n: i64) -> Node {
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        self.nodes.as_slice().get(n).copied().unwrap_or(Node {
            kind: NULL,
            at: 0,
            n: 0,
        })
    }

    /// The text of scalar `n`.
    fn bytes(&self, n: i64) -> &[u8] {
        let nd = self.node(n);
        self.text
            .as_slice()
            .get(nd.at..nd.at.saturating_add(nd.n))
            .unwrap_or_default()
    }

    /// Child `i` of container `n`.
    fn kid(&self, n: i64, i: usize) -> i64 {
        let nd = self.node(n);
        let k = self.kids.as_slice().get(nd.at.saturating_add(i)).copied();
        k.map_or(-1, |k| k as i64)
    }

    fn free(&mut self) {
        self.nodes.free();
        self.kids.free();
        self.text.free();
    }
}

fn doc<'a>(d: *mut Doc) -> &'a mut Doc {
    // SAFETY: the emitted code passes the document `agl_rt_jd_read` made.
    unsafe { &mut *d }
}

/// Why a text does not decode: the message, and the path's segments,
/// innermost first, each `/` and its escaped text, ending at `ends`.
pub struct JErr {
    msg: Grow<u8>,
    segs: Grow<u8>,
    ends: Grow<usize>,
}

fn jerr<'a>(e: *mut JErr) -> &'a mut JErr {
    // SAFETY: the emitted code passes the error `agl_rt_je_new` made.
    unsafe { &mut *e }
}

impl JErr {
    fn key(&mut self, k: &[u8]) {
        self.segs.push(b'/');
        for &b in k {
            match b {
                b'~' => self.segs.extend(b"~0"),
                b'/' => self.segs.extend(b"~1"),
                b => self.segs.push(b),
            }
        }
        self.ends.push(self.segs.len());
    }

    fn index(&mut self, i: u64) {
        let mut buf = [0u8; 24];
        let at = crate::decimal(i, false, &mut buf);
        self.segs.push(b'/');
        self.segs.extend(buf.get(at..).unwrap_or_default());
        self.ends.push(self.segs.len());
    }

    /// The path, outermost first (RFC 6901).
    fn path(&self, out: &mut Grow<u8>) {
        let ends = self.ends.as_slice();
        let segs = self.segs.as_slice();
        for (i, &end) in ends.iter().enumerate().rev() {
            let start = if i == 0 {
                0
            } else {
                ends.get(i - 1).copied().unwrap_or(0)
            };
            out.extend(segs.get(start..end).unwrap_or_default());
        }
    }

    fn free(&mut self) {
        self.msg.free();
        self.segs.free();
        self.ends.free();
    }
}

/// `n` in decimal.
fn put_decimal(n: u64, neg: bool, out: &mut Grow<u8>) {
    let mut buf = [0u8; 24];
    let at = crate::decimal(n, neg, &mut buf);
    out.extend(buf.get(at..).unwrap_or_default());
}

/// An object with more members than this checks a new key against a
/// hash set of its keys rather than each key in turn (decision JS-5).
const SET_FROM: usize = 16;

/// The hash set of the keys of the object whose children start at
/// `start` in `pending`: `cap` slots, a power of two, from `at` in
/// `slots`, `len` of them full.
#[derive(Clone, Copy)]
struct KeySet {
    start: usize,
    at: usize,
    cap: usize,
    len: usize,
}

/// SplitMix64's finalizer.
fn mix(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Key `k`'s hash under `seed`.
fn key_hash(seed: u64, k: &[u8]) -> u64 {
    let mut h = seed ^ k.len() as u64;
    for c in k.chunks(8) {
        let w = c
            .iter()
            .enumerate()
            .fold(0u64, |w, (i, &b)| w | u64::from(b) << (8 * i));
        h = mix(h ^ w);
    }
    mix(h)
}

/// Counts the keys and slots a duplicate check looks at, for the tests.
#[cfg(test)]
fn probed() {
    PROBES.with(|p| p.set(p.get() + 1));
}

#[cfg(not(test))]
fn probed() {}

#[cfg(test)]
std::thread_local! {
    static PROBES: core::cell::Cell<usize> = const { core::cell::Cell::new(0) };
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
    doc: Doc,
    /// The children of the open containers, outermost first.
    pending: Grow<usize>,
    /// Each open container: an object, and where its children start in
    /// `pending`.
    frames: Grow<(bool, usize)>,
    /// The key sets of the open objects past [`SET_FROM`] members,
    /// outermost first; only the innermost open object gains members, so
    /// its set is the last, and its slots the last in `slots`.
    sets: Grow<KeySet>,
    /// Every set's slots: a key's hash and its node plus one, or 0.
    slots: Grow<(u64, usize)>,
    /// Varies the key hash from read to read.
    seed: u64,
    msg: Grow<u8>,
}

type Read<T> = Result<T, ()>;

impl Reader<'_> {
    fn err<T>(&mut self, message: &[u8]) -> Read<T> {
        self.msg.extend(message);
        Err(())
    }

    fn ws(&mut self) {
        while self
            .b
            .get(self.at)
            .is_some_and(|c| matches!(c, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.at += 1;
        }
    }

    fn peek(&self) -> Option<u8> {
        self.b.get(self.at).copied()
    }

    fn add(&mut self, kind: u8, at: usize, n: usize) -> usize {
        self.doc.nodes.push(Node { kind, at, n });
        self.doc.nodes.len() - 1
    }

    fn word(&mut self, w: &[u8], kind: u8) -> Read<usize> {
        if self.b.get(self.at..self.at.saturating_add(w.len())) == Some(w) {
            self.at += w.len();
            Ok(self.add(kind, 0, 0))
        } else {
            self.err(b"expected a value")
        }
    }

    fn digits(&mut self) -> usize {
        let s = self.at;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.at += 1;
        }
        self.at - s
    }

    fn number(&mut self) -> Read<usize> {
        let begin = self.at;
        if self.peek() == Some(b'-') {
            self.at += 1;
        }
        match self.peek() {
            Some(b'0') => self.at += 1,
            Some(c) if c.is_ascii_digit() => {
                self.digits();
            }
            _ => return self.err(b"expected a digit"),
        }
        if self.peek() == Some(b'.') {
            self.at += 1;
            if self.digits() == 0 {
                return self.err(b"expected a digit after `.`");
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.at += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.at += 1;
            }
            if self.digits() == 0 {
                return self.err(b"expected a digit in the exponent");
            }
        }
        let start = self.doc.text.len();
        let t = self.b.get(begin..self.at).unwrap_or_default();
        self.doc.text.extend(t);
        Ok(self.add(NUM, start, self.at - begin))
    }

    fn hex4(&mut self) -> Read<u32> {
        let Some(s) = self.b.get(self.at..self.at.saturating_add(4)) else {
            return self.err(b"expected four hex digits");
        };
        let mut n = 0;
        for &c in s {
            let Some(d) = char::from(c).to_digit(16) else {
                return self.err(b"expected four hex digits");
            };
            n = n * 16 + d;
        }
        self.at += 4;
        Ok(n)
    }

    /// A string node, the reader on its opening quote.
    fn string(&mut self) -> Read<usize> {
        self.at += 1;
        let start = self.doc.text.len();
        loop {
            let Some(c) = self.peek() else {
                return self.err(b"unterminated string");
            };
            self.at += 1;
            match c {
                b'"' => break,
                b'\\' => {
                    let Some(e) = self.peek() else {
                        return self.err(b"unterminated string");
                    };
                    self.at += 1;
                    let ch = match e {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.escape()?,
                        _ => return self.err(b"an unknown escape"),
                    };
                    let mut buf = [0; 4];
                    self.doc.text.extend(ch.encode_utf8(&mut buf).as_bytes());
                }
                c if c < 0x20 => return self.err(b"a control character in a string"),
                c => self.doc.text.push(c),
            }
        }
        let s = self.doc.text.as_slice().get(start..).unwrap_or_default();
        // The text is a `String` and an escape adds a scalar: the bytes
        // are UTF-8 already.
        debug_assert!(core::str::from_utf8(s).is_ok());
        let n = s.len();
        Ok(self.add(STR, start, n))
    }

    /// The scalar of a `\u` escape, the reader past the `u`; a surrogate
    /// pair takes two escapes.
    fn escape(&mut self) -> Read<char> {
        let hi = self.hex4()?;
        let code = if (0xD800..0xDC00).contains(&hi) {
            if self.b.get(self.at..self.at.saturating_add(2)) != Some(b"\\u") {
                return self.err(b"a lone surrogate");
            }
            self.at += 2;
            let lo = self.hex4()?;
            if !(0xDC00..0xE000).contains(&lo) {
                return self.err(b"a lone surrogate");
            }
            0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
        } else {
            hi
        };
        match char::from_u32(code) {
            Some(ch) => Ok(ch),
            None => self.err(b"a lone surrogate"),
        }
    }

    /// `"key" :`, the reader on the first byte of the key.
    fn key(&mut self) -> Read<usize> {
        if self.peek() != Some(b'"') {
            return self.err(b"expected a string key");
        }
        let k = self.string()?;
        self.ws();
        if self.peek() != Some(b':') {
            return self.err(b"expected `:`");
        }
        self.at += 1;
        Ok(k)
    }

    /// The node of the container `frame` ends.
    fn close(&mut self, (obj, start): (bool, usize)) -> usize {
        let at = self.doc.kids.len();
        let kids = self.pending.as_slice().get(start..).unwrap_or_default();
        let n = if obj { kids.len() / 2 } else { kids.len() };
        self.doc.kids.extend(kids);
        self.pending.truncate(start);
        if obj
            && self
                .sets
                .as_slice()
                .last()
                .is_some_and(|s| s.start == start)
            && let Some(s) = self.sets.pop()
        {
            self.slots.truncate(s.at);
        }
        self.add(if obj { OBJ } else { ARR }, at, n)
    }

    fn parse(&mut self) -> Read<usize> {
        loop {
            self.ws();
            let mut value = match self.peek() {
                Some(c @ (b'{' | b'[')) => {
                    if self.frames.len() >= MAX_DEPTH {
                        return self.err(b"nested too deeply");
                    }
                    self.at += 1;
                    self.ws();
                    let obj = c == b'{';
                    if self.peek() == Some(if obj { b'}' } else { b']' }) {
                        self.at += 1;
                        let at = self.doc.kids.len();
                        self.add(if obj { OBJ } else { ARR }, at, 0)
                    } else {
                        let start = self.pending.len();
                        if obj {
                            let key = self.key()?;
                            self.pending.push(key);
                        }
                        self.frames.push((obj, start));
                        continue;
                    }
                }
                Some(b'"') => self.string()?,
                Some(b't') => self.word(b"true", TRUE)?,
                Some(b'f') => self.word(b"false", FALSE)?,
                Some(b'n') => self.word(b"null", NULL)?,
                Some(b'-' | b'0'..=b'9') => self.number()?,
                Some(_) => return self.err(b"expected a value"),
                None => return self.err(b"unexpected end of text"),
            };
            // Close every container the value completes.
            loop {
                self.ws();
                let Some(frame) = self.frames.pop() else {
                    return Ok(value);
                };
                self.pending.push(value);
                let (obj, start) = frame;
                match (self.peek(), obj) {
                    (Some(b','), _) => {
                        self.at += 1;
                        if obj {
                            self.ws();
                            let begin = self.at;
                            let key = self.key()?;
                            if self.seen(start, key) {
                                self.at = begin;
                                let mut q = Grow::new();
                                write_str(self.doc.bytes(key as i64), &mut q);
                                self.msg.extend(b"duplicate key ");
                                self.msg.extend(q.as_slice());
                                q.free();
                                return Err(());
                            }
                            self.pending.push(key);
                        }
                        self.frames.push(frame);
                        break;
                    }
                    (Some(b']'), false) | (Some(b'}'), true) => {
                        self.at += 1;
                        value = self.close(frame);
                    }
                    (_, false) => return self.err(b"expected `,` or `]`"),
                    (_, true) => return self.err(b"expected `,` or `}`"),
                }
            }
        }
    }

    /// Whether an earlier member of the object whose children start at
    /// `start` has key `key` (decision JS-5).
    /// Past [`SET_FROM`] members the object's key set answers, built
    /// from its keys so far the first time; the key joins it when new.
    fn seen(&mut self, start: usize, key: usize) -> bool {
        let kids = self.pending.as_slice().get(start..).unwrap_or_default();
        if self.sets.as_slice().last().is_none_or(|s| s.start != start) {
            if kids.len() / 2 < SET_FROM {
                let k = self.doc.bytes(key as i64);
                return kids.iter().step_by(2).any(|&o| {
                    probed();
                    self.doc.bytes(o as i64) == k
                });
            }
            self.sets.push(KeySet {
                start,
                at: self.slots.len(),
                cap: 0,
                len: 0,
            });
            let mut i = start;
            while let Some(&o) = self.pending.as_slice().get(i) {
                self.set_put(o);
                i += 2;
            }
        }
        self.set_put(key)
    }

    /// Puts key node `key` in the innermost key set unless an equal key
    /// is there: whether one was.
    fn set_put(&mut self, key: usize) -> bool {
        let Some(mut s) = self.sets.pop() else {
            return false;
        };
        if s.len.saturating_add(1).saturating_mul(2) > s.cap {
            self.set_grow(&mut s);
        }
        let k = self.doc.bytes(key as i64);
        let h = key_hash(self.seed, k);
        let mask = s.cap - 1;
        let mut i = h as usize & mask;
        let found = loop {
            probed();
            let Some(slot) = self.slots.as_mut_slice().get_mut(s.at + i) else {
                break false;
            };
            match *slot {
                (_, 0) => {
                    *slot = (h, key + 1);
                    s.len += 1;
                    break false;
                }
                (sh, n) if sh == h && self.doc.bytes(n as i64 - 1) == k => break true,
                _ => i = (i + 1) & mask,
            }
        };
        self.sets.push(s);
        found
    }

    /// Doubles set `s`'s slots, the last in `slots`, rehashing its keys.
    fn set_grow(&mut self, s: &mut KeySet) {
        let cap = s.cap.saturating_mul(2).max(4 * SET_FROM);
        let fresh = self.slots.len();
        for _ in 0..cap {
            self.slots.push((0, 0));
        }
        let mask = cap - 1;
        for j in s.at..s.at + s.cap {
            let Some(&(h, n)) = self.slots.as_slice().get(j) else {
                break;
            };
            if n == 0 {
                continue;
            }
            let mut i = h as usize & mask;
            loop {
                probed();
                match self.slots.as_mut_slice().get_mut(fresh + i) {
                    Some(slot) if slot.1 == 0 => {
                        *slot = (h, n);
                        break;
                    }
                    Some(_) => i = (i + 1) & mask,
                    None => break,
                }
            }
        }
        self.slots.as_mut_slice().copy_within(fresh.., s.at);
        self.slots.truncate(s.at + cap);
        s.cap = cap;
    }
}

/// Reads `text`: the document, or `None` with the message, its place
/// appended as `agl-interp`'s `ParseError::describe` gives it, in `msg`.
fn read(text: &[u8], msg: &mut Grow<u8>) -> Option<Doc> {
    let mut r = Reader {
        b: text,
        at: 0,
        doc: Doc {
            nodes: Grow::new(),
            kids: Grow::new(),
            text: Grow::new(),
            root: 0,
        },
        pending: Grow::new(),
        frames: Grow::new(),
        sets: Grow::new(),
        slots: Grow::new(),
        // Where the text is, so the hash is not fixed in advance; weaker
        // than the interpreter's randomly keyed SipHash.
        seed: mix(text.as_ptr() as u64),
        msg: Grow::new(),
    };
    let mut got = r.parse();
    if let Ok(root) = got {
        r.ws();
        if r.at != r.b.len() {
            got = r.err(b"text after the value");
        } else {
            r.doc.root = root;
        }
    }
    r.pending.free();
    r.frames.free();
    r.sets.free();
    r.slots.free();
    if got.is_ok() {
        r.msg.free();
        return Some(r.doc);
    }
    let before = text.get(..r.at).unwrap_or(text);
    let line = before.iter().filter(|&&c| c == b'\n').count() + 1;
    let last = before.rsplit(|&c| c == b'\n').next().unwrap_or_default();
    let col = last.iter().filter(|&&c| c & 0xC0 != 0x80).count() + 1;
    msg.extend(r.msg.as_slice());
    msg.extend(b" at line ");
    put_decimal(line as u64, false, msg);
    msg.extend(b", column ");
    put_decimal(col as u64, false, msg);
    r.msg.free();
    r.doc.free();
    None
}

/// What node `n` is, for a message: an array with its length.
fn kind_text(d: &Doc, n: i64, out: &mut Grow<u8>) {
    let nd = d.node(n);
    match nd.kind {
        NULL => out.extend(b"null"),
        FALSE | TRUE => out.extend(b"a boolean"),
        NUM => out.extend(b"a number"),
        STR => out.extend(b"a string"),
        ARR if nd.n == 0 => out.extend(b"an empty array"),
        ARR if nd.n == 1 => out.extend(b"an array of 1 item"),
        ARR => {
            out.extend(b"an array of ");
            put_decimal(nd.n as u64, false, out);
            out.extend(b" items");
        }
        _ => out.extend(b"an object"),
    }
}

/// `expected <what>, found <kind of n>`.
fn wrong_kind(e: &mut JErr, what: &[u8], d: &Doc, n: i64) {
    e.msg.extend(b"expected ");
    e.msg.extend(what);
    e.msg.extend(b", found ");
    kind_text(d, n, &mut e.msg);
}

/// Number text for a message, cut to 40 characters (ASCII).
fn shown(text: &[u8], out: &mut Grow<u8>) {
    match text.get(..40) {
        Some(head) if text.len() > 40 => {
            out.extend(head);
            out.extend("…".as_bytes());
        }
        _ => out.extend(text),
    }
}

/// The value of JSON number text when it is a whole number (decision
/// JS-7): `Err(())` when it is not whole, `Ok(None)` when it is past 39
/// digits. Exact: no detour through a float.
pub(crate) fn whole(text: &[u8]) -> Result<Option<i128>, ()> {
    let (neg, rest) = match text.split_first() {
        Some((b'-', r)) => (true, r),
        _ => (false, text),
    };
    let (mant, exp): (&[u8], &[u8]) = match rest.iter().position(|&c| c == b'e' || c == b'E') {
        Some(at) => (
            rest.get(..at).unwrap_or_default(),
            rest.get(at + 1..).unwrap_or_default(),
        ),
        None => (rest, b"0"),
    };
    let (int, frac): (&[u8], &[u8]) = match mant.iter().position(|&c| c == b'.') {
        Some(at) => (
            mant.get(..at).unwrap_or_default(),
            mant.get(at + 1..).unwrap_or_default(),
        ),
        None => (mant, b""),
    };
    // The exponent saturates: past ±10^18 only its sign matters.
    let (eneg, edigits) = match exp.split_first() {
        Some((b'-', d)) => (true, d),
        Some((b'+', d)) => (false, d),
        _ => (false, exp),
    };
    let mut e: i64 = 0;
    for &c in edigits {
        e = e.saturating_mul(10).saturating_add(i64::from(c - b'0'));
    }
    if eneg {
        e = -e;
    }
    let digit = |i: usize| -> u8 {
        if i < int.len() {
            int.get(i).copied().unwrap_or(b'0')
        } else {
            frac.get(i - int.len()).copied().unwrap_or(b'0')
        }
    };
    let total = int.len() + frac.len();
    let start = (0..total).find(|&i| digit(i) != b'0').unwrap_or(total);
    let mut end = total;
    let mut scale = e.saturating_sub(i64::try_from(frac.len()).unwrap_or(i64::MAX));
    while end > start && digit(end - 1) == b'0' {
        end -= 1;
        scale = scale.saturating_add(1);
    }
    if end == start {
        return Ok(Some(0));
    }
    if scale < 0 {
        return Err(());
    }
    if i64::try_from(end - start)
        .unwrap_or(i64::MAX)
        .saturating_add(scale)
        > 39
    {
        return Ok(None);
    }
    let mut n: i128 = 0;
    for i in start..end {
        n = match n
            .checked_mul(10)
            .and_then(|n| n.checked_add(i128::from(digit(i) - b'0')))
        {
            Some(n) => n,
            None => return Ok(None),
        };
    }
    for _ in 0..scale {
        n = match n.checked_mul(10) {
            Some(n) => n,
            None => return Ok(None),
        };
    }
    Ok(Some(if neg { -n } else { n }))
}

/// Padded standard base64 only (SR-11): the bytes, or `false`.
fn from_base64(b: &[u8], out: &mut Grow<u8>) -> bool {
    if !b.len().is_multiple_of(4) {
        return false;
    }
    let groups = b.len() / 4;
    for (g, quad) in b.chunks(4).enumerate() {
        let pad = quad.iter().rev().take_while(|c| **c == b'=').count();
        if pad > 2 || (pad > 0 && g + 1 != groups) {
            return false;
        }
        let mut n: u32 = 0;
        for (k, c) in quad.iter().enumerate() {
            let v = if k >= 4 - pad {
                0
            } else {
                match B64.iter().position(|x| x == c) {
                    Some(v) => v as u32,
                    None => return false,
                }
            };
            n = (n << 6) | v;
        }
        let [_, x, y, z] = n.to_be_bytes();
        let unused = match pad {
            1 => n & 0xff,
            2 => n & 0xffff,
            _ => 0,
        };
        if unused != 0 {
            return false;
        }
        out.extend([x, y, z].get(..3 - pad).unwrap_or_default());
    }
    true
}

/// A new string of `b` in `out`.
fn new_str(out: *mut Str, b: &[u8]) {
    let p = crate::count::text_buf(b.len());
    // SAFETY: a fresh buffer of `b.len()` bytes.
    unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()) };
    crate::sys::put_str(out, p, b.len());
}

/// The `n` bytes at `p`, a constant the emitted code passes.
fn konst<'a>(p: *const u8, n: i64) -> &'a [u8] {
    // SAFETY: the emitted code passes `n` bytes of a constant.
    unsafe { core::slice::from_raw_parts(p, n.max(0) as usize) }
}

/// A new, empty error.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_new() -> *mut JErr {
    let e = alloc(size_of::<JErr>()).cast::<JErr>();
    // SAFETY: a fresh block sized for a `JErr`.
    unsafe {
        e.write(JErr {
            msg: Grow::new(),
            segs: Grow::new(),
            ends: Grow::new(),
        });
    }
    e
}

/// Frees error `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_free(e: *mut JErr) {
    jerr(e).free();
    free_raw(e.cast());
}

/// The message and the path of `e` as new strings; frees `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_finish(e: *mut JErr, msg: *mut Str, path: *mut Str) {
    let me = jerr(e);
    new_str(msg, me.msg.as_slice());
    let mut p = Grow::new();
    me.path(&mut p);
    new_str(path, p.as_slice());
    p.free();
    agl_rt_je_free(e);
}

/// Sets the message to the `n` bytes at `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_msg(e: *mut JErr, p: *const u8, n: i64) {
    jerr(e).msg.extend(konst(p, n));
}

/// `missing field "<name>"`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_missing(e: *mut JErr, p: *const u8, n: i64) {
    let me = jerr(e);
    me.msg.extend(b"missing field ");
    write_str(konst(p, n), &mut me.msg);
}

/// Whether `v` is within `lo..=hi`, all three read unsigned when
/// `unsigned` is set; else `false` with `<v> is not a <name>` in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_refine_int(
    e: *mut JErr,
    v: i64,
    unsigned: i32,
    lo: i64,
    hi: i64,
    p: *const u8,
    n: i64,
) -> bool {
    let wide = |x: i64| {
        if unsigned != 0 {
            i128::from(x.cast_unsigned())
        } else {
            i128::from(x)
        }
    };
    if wide(v) >= wide(lo) && wide(v) <= wide(hi) {
        return true;
    }
    let me = jerr(e);
    if unsigned != 0 {
        put_decimal(v.cast_unsigned(), false, &mut me.msg);
    } else {
        put_decimal(v.unsigned_abs(), v < 0, &mut me.msg);
    }
    me.msg.extend(b" is not a ");
    me.msg.extend(konst(p, n));
    false
}

/// `<shown> is not a <name>`, `shown` given whole when it is at most 60
/// bytes and as `the value` otherwise, as `agl run`'s `debug_within(v,
/// 60)` gives it (design 814, BK-85). `None` is a text known to be over
/// 60 bytes without rendering it.
fn refine_failed(me: &mut JErr, shown: Option<&[u8]>, name: &[u8]) {
    put_shown(me, shown);
    me.msg.extend(b" is not a ");
    me.msg.extend(name);
}

/// Adds a value's `string.debug` text to the message, cut as
/// [`refine_failed`] cuts it.
fn put_shown(me: &mut JErr, shown: Option<&[u8]>) {
    match shown {
        Some(s) if s.len() <= 60 => me.msg.extend(s),
        _ => me.msg.extend(b"the value"),
    }
}

/// Adds to the message of `e` a field's value, whose `string.debug` text is
/// `shown`, for a record whose invariant is false (design 937).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_shown(e: *mut JErr, shown: *const Str) {
    put_shown(jerr(e), Some(crate::sys::bytes(shown)));
}

/// A refinement check failed on a value whose `string.debug` text is
/// `shown`: `<shown> is not a <name>` in `e`, the name the `n` bytes at `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_refine(e: *mut JErr, shown: *const Str, p: *const u8, n: i64) {
    refine_failed(jerr(e), Some(crate::sys::bytes(shown)), konst(p, n));
}

/// A refinement check failed on a value whose `string.debug` text is
/// known to be over 60 bytes (a collection of at least 21 items):
/// `the value is not a <name>` in `e`, the name the `n` bytes at `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_refine_value(e: *mut JErr, p: *const u8, n: i64) {
    refine_failed(jerr(e), None, konst(p, n));
}

/// Whether `v` lies in a `Float in` range by DOC-SPEC 4's order: NaN sorts
/// above every number, so it lies in a range with no upper bound and in no
/// other; `-0.0` equals `0.0`. No bound is NaN. The order is `agl-interp`
/// `value.rs`'s `float_cmp`, which `agl run` checks the range with; keep
/// the two in step.
fn float_within(v: f64, lo: Option<f64>, hi: Option<f64>, hi_incl: bool) -> bool {
    lo.is_none_or(|l| v.is_nan() || v >= l)
        && hi.is_none_or(|h| !v.is_nan() && if hi_incl { v <= h } else { v < h })
}

/// Whether `v` (a `Float32` widened when `is32`) lies in `lo..hi`, a
/// bound present when its flag is set and `hi` included when `hi_incl`;
/// else `false` with `<v> is not a <name>` in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_refine_float(
    e: *mut JErr,
    v: f64,
    is32: i32,
    has_lo: i32,
    lo: f64,
    has_hi: i32,
    hi: f64,
    hi_incl: i32,
    p: *const u8,
    n: i64,
) -> bool {
    let lo = (has_lo != 0).then_some(lo);
    let hi = (has_hi != 0).then_some(hi);
    if float_within(v, lo, hi, hi_incl != 0) {
        return true;
    }
    let mut shown = crate::float::Buf::new();
    crate::float::float_debug(v, is32 != 0, &mut shown);
    refine_failed(jerr(e), Some(shown.as_bytes()), konst(p, n));
    false
}

/// Adds path segment index `i`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_index(e: *mut JErr, i: i64) {
    jerr(e).index(i.max(0).cast_unsigned());
}

/// Adds path segment key: the `n` bytes at `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_name(e: *mut JErr, p: *const u8, n: i64) {
    jerr(e).key(konst(p, n));
}

/// Adds path segment key: the name of member `i` of object `n`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_member(e: *mut JErr, d: *mut Doc, n: i64, i: i64) {
    let d = doc(d);
    let k = d.kid(
        n,
        usize::try_from(i).unwrap_or(usize::MAX).saturating_mul(2),
    );
    jerr(e).key(d.bytes(k));
}

/// `unknown tag "<tag>"` at key `tag`, the tag string node `t`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_je_unknown_tag(e: *mut JErr, d: *mut Doc, t: i64) {
    let (me, d) = (jerr(e), doc(d));
    me.msg.extend(b"unknown tag ");
    write_str(d.bytes(t), &mut me.msg);
    me.key(b"tag");
}

/// Reads `text`: a document, or null with the failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_read(text: *const Str, e: *mut JErr) -> *mut Doc {
    let Some(d) = read(crate::sys::bytes(text), &mut jerr(e).msg) else {
        return null_mut();
    };
    let p = alloc(size_of::<Doc>()).cast::<Doc>();
    // SAFETY: a fresh block sized for a `Doc`.
    unsafe { p.write(d) };
    p
}

/// Frees document `d`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_free(d: *mut Doc) {
    doc(d).free();
    free_raw(d.cast());
}

/// The top value of `d`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_root(d: *mut Doc) -> i64 {
    doc(d).root as i64
}

/// What node `n` is: 0 null, 1 false, 2 true, 3 a number, 4 a string, 5
/// an array, 6 an object.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_kind(d: *mut Doc, n: i64) -> i32 {
    i32::from(doc(d).node(n).kind)
}

/// Item `i` of array `n`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_item(d: *mut Doc, n: i64, i: i64) -> i64 {
    doc(d).kid(n, usize::try_from(i).unwrap_or(usize::MAX))
}

/// The key (a string node) of member `i` of object `n`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_key(d: *mut Doc, n: i64, i: i64) -> i64 {
    let i = usize::try_from(i).unwrap_or(usize::MAX);
    doc(d).kid(n, i.saturating_mul(2))
}

/// The value of member `i` of object `n`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_val(d: *mut Doc, n: i64, i: i64) -> i64 {
    let i = usize::try_from(i).unwrap_or(usize::MAX);
    doc(d).kid(n, i.saturating_mul(2).saturating_add(1))
}

/// The value of the member of object `n` named by the `len` bytes at `p`,
/// or -1.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_member(d: *mut Doc, n: i64, p: *const u8, len: i64) -> i64 {
    let (d, name) = (doc(d), konst(p, len));
    (0..d.node(n).n)
        .find(|&i| d.bytes(d.kid(n, 2 * i)) == name)
        .map_or(-1, |i| d.kid(n, 2 * i + 1))
}

/// Whether string node `n` is the `len` bytes at `p`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_str_is(d: *mut Doc, n: i64, p: *const u8, len: i64) -> bool {
    doc(d).bytes(n) == konst(p, len)
}

/// The length of `n` when it is what `what` asks, else -1 with the
/// failure in `e`: 0 an array; 1 an object; 2 an array of `want` items;
/// 3 an array (of pairs); 4 an array of 1 item (`null` is the caller's);
/// 5 an empty array.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_expect(d: *mut Doc, n: i64, e: *mut JErr, what: i32, want: i64) -> i64 {
    let (d, e) = (doc(d), jerr(e));
    let nd = d.node(n);
    let len = nd.n as i64;
    let ok = match what {
        1 => nd.kind == OBJ,
        2 => nd.kind == ARR && len == want,
        4 => nd.kind == ARR && len == 1,
        5 => nd.kind == ARR && len == 0,
        _ => nd.kind == ARR,
    };
    if ok {
        return len;
    }
    match what {
        1 => wrong_kind(e, b"an object", d, n),
        2 => {
            let mut w = Grow::new();
            w.extend(b"an array of ");
            put_decimal(want.max(0).cast_unsigned(), false, &mut w);
            w.extend(b" items");
            wrong_kind(e, w.as_slice(), d, n);
            w.free();
        }
        3 => wrong_kind(e, b"an array of pairs", d, n),
        4 => wrong_kind(e, b"null or an array of 1 item", d, n),
        5 => wrong_kind(e, b"an empty array", d, n),
        _ => wrong_kind(e, b"an array", d, n),
    }
    -1
}

/// The tag string node of sum object `n`, or -1 with the failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_tag(d: *mut Doc, n: i64, e: *mut JErr) -> i64 {
    let t = agl_rt_jd_member(d, n, b"tag".as_ptr(), 3);
    let (d, e) = (doc(d), jerr(e));
    if t < 0 {
        e.msg.extend(b"missing field \"tag\"");
        return -1;
    }
    if d.node(t).kind != STR {
        wrong_kind(e, b"a string", d, t);
        e.key(b"tag");
        return -1;
    }
    t
}

/// Boolean `n`: 0 or 1, or -1 with the failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_bool(d: *mut Doc, n: i64, e: *mut JErr) -> i32 {
    let d = doc(d);
    match d.node(n).kind {
        FALSE => 0,
        TRUE => 1,
        _ => {
            wrong_kind(jerr(e), b"a boolean", d, n);
            -1
        }
    }
}

/// String `n` of one character as its code point, or -1 with the failure in
/// `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_char(d: *mut Doc, n: i64, e: *mut JErr) -> i32 {
    let (d, e) = (doc(d), jerr(e));
    if d.node(n).kind != STR {
        wrong_kind(e, b"a string of one character", d, n);
        return -1;
    }
    let mut cs = core::str::from_utf8(d.bytes(n)).unwrap_or_default().chars();
    match (cs.next(), cs.next()) {
        (Some(c), None) => u32::from(c).cast_signed(),
        _ => {
            e.msg.extend(b"expected a string of one character");
            -1
        }
    }
}

/// Whole number `n` within `lo..=hi` (`hi` read unsigned when `unsigned`
/// is set) into `out`, or `false` with the failure in `e`; `name` names
/// the type (JS-7).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_int(
    d: *mut Doc,
    n: i64,
    e: *mut JErr,
    lo: i64,
    hi: i64,
    unsigned: i32,
    name: *const u8,
    nlen: i64,
    out: *mut i64,
) -> bool {
    let (d, e) = (doc(d), jerr(e));
    if d.node(n).kind != NUM {
        wrong_kind(e, b"a number", d, n);
        return false;
    }
    let hi = if unsigned != 0 {
        i128::from(hi.cast_unsigned())
    } else {
        i128::from(hi)
    };
    let t = d.bytes(n);
    match whole(t) {
        Err(()) => {
            shown(t, &mut e.msg);
            e.msg.extend(b" is not a whole number");
            false
        }
        Ok(Some(v)) if v >= i128::from(lo) && v <= hi => {
            // SAFETY: the emitted code passes an `i64` slot.
            unsafe { out.write(v as i64) };
            true
        }
        Ok(_) => {
            shown(t, &mut e.msg);
            e.msg.extend(b" is out of range for `");
            e.msg.extend(konst(name, nlen));
            e.msg.push(b'`');
            false
        }
    }
}

/// Number `n` as a `Float` (`Float32` when `is32` is set) into `out`, or
/// `"NaN"`, `"Infinity"` or `"-Infinity"` (JS-4); else `false` with the
/// failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_float(
    d: *mut Doc,
    n: i64,
    e: *mut JErr,
    is32: i32,
    out: *mut f64,
) -> bool {
    let (d, e) = (doc(d), jerr(e));
    let t = d.bytes(n);
    let v = match d.node(n).kind {
        NUM => {
            let s = core::str::from_utf8(t).unwrap_or("x");
            let f = if is32 != 0 {
                s.parse::<f32>().ok().map(f64::from)
            } else {
                s.parse::<f64>().ok()
            };
            match f {
                Some(f) if f.is_finite() => f,
                _ => {
                    shown(t, &mut e.msg);
                    e.msg.extend(if is32 != 0 {
                        b" is out of range for `Float32`" as &[u8]
                    } else {
                        b" is out of range for `Float`"
                    });
                    return false;
                }
            }
        }
        STR => match t {
            b"NaN" => f64::NAN,
            b"Infinity" => f64::INFINITY,
            b"-Infinity" => f64::NEG_INFINITY,
            _ => {
                e.msg
                    .extend(b"expected a number, or \"NaN\", \"Infinity\" or \"-Infinity\"");
                return false;
            }
        },
        _ => {
            wrong_kind(e, b"a number", d, n);
            return false;
        }
    };
    // SAFETY: the emitted code passes an `f64` slot.
    unsafe { out.write(v) };
    true
}

/// `bytes.to_base64(b)`: standard padded base64, a new string to `out`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_to_base64(out: *mut Str, b: *const Str) {
    let mut g = Grow::new();
    write_base64(crate::sys::bytes(b), &mut g);
    new_str(out, g.as_slice());
    g.free();
}

/// `bytes.from_base64(s)`: true with the bytes in `out`; false with `out`
/// empty, for text other than padded standard base64 (SR-11).
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_from_base64(out: *mut Str, s: *const Str) -> bool {
    let mut g = Grow::new();
    let ok = from_base64(crate::sys::bytes(s), &mut g);
    if ok {
        new_str(out, g.as_slice());
    } else {
        // `None` holds no buffer, so nothing is made to release.
        crate::sys::put_str(out, core::ptr::null(), 0);
    }
    g.free();
    ok
}

/// String `n` into `out` as a new `String` (`mode` 0) or, read as
/// base64, `Bytes` (1); else `false` with the failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_text(
    d: *mut Doc,
    n: i64,
    e: *mut JErr,
    mode: i32,
    out: *mut Str,
) -> bool {
    let (d, e) = (doc(d), jerr(e));
    if d.node(n).kind != STR {
        wrong_kind(e, b"a string", d, n);
        return false;
    }
    if mode == 0 {
        new_str(out, d.bytes(n));
        return true;
    }
    let mut b = Grow::new();
    let ok = from_base64(d.bytes(n), &mut b);
    if ok {
        new_str(out, b.as_slice());
    } else {
        e.msg.extend(b"expected base64 text");
    }
    b.free();
    ok
}

/// RFC 3339 string `n` as an `Instant`'s nanoseconds into `out`, else
/// `false` with the failure in `e`.
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_jd_instant(d: *mut Doc, n: i64, e: *mut JErr, out: *mut i64) -> bool {
    let (d, e) = (doc(d), jerr(e));
    if d.node(n).kind != STR {
        wrong_kind(e, b"a string", d, n);
        return false;
    }
    match crate::time::parse_rfc3339(d.bytes(n)) {
        Some(ns) => {
            // SAFETY: the emitted code passes an `i64` slot.
            unsafe { out.write(ns) };
            true
        }
        None => {
            e.msg.extend(b"expected RFC 3339 text");
            false
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn text(g: &Grow<u8>) -> String {
        String::from_utf8(g.as_slice().to_vec()).unwrap()
    }

    #[test]
    fn strings_escape_as_agl_run_writes_them() {
        let mut g = Grow::new();
        write_str(
            "q\"b\\n\n\t\r\u{8}\u{C}/\u{1}\u{1F}\u{7F}é".as_bytes(),
            &mut g,
        );
        assert_eq!(
            text(&g),
            "\"q\\\"b\\\\n\\n\\t\\r\\u0008\\u000c/\\u0001\\u001f\u{7F}é\""
        );
        g.free();
    }

    /// The cases `agl-llvm`'s `quoted` is held to as well.
    const ESCAPES: &[(&str, &str)] = include!("../testdata/json_escapes.rs");

    #[test]
    fn strings_escape_as_the_compiler_quotes_keys() {
        for (s, want) in ESCAPES {
            let mut g = Grow::new();
            write_str(s.as_bytes(), &mut g);
            assert_eq!(text(&g), *want, "{s:?}");
            g.free();
        }
    }

    /// `b` read as padded base64: the bytes, or `None`.
    fn unbase64(b: &str) -> Option<Vec<u8>> {
        let mut g = Grow::new();
        let ok = from_base64(b.as_bytes(), &mut g);
        let out = ok.then(|| g.as_slice().to_vec());
        g.free();
        out
    }

    #[test]
    fn base64_reads_padded_standard_text_only() {
        assert_eq!(unbase64("aGk="), Some(b"hi".to_vec()));
        assert_eq!(unbase64("aA=="), Some(b"h".to_vec()));
        assert_eq!(unbase64(""), Some(Vec::new()));
        // Three `=`; padding before the last group; bits past the bytes.
        for bad in ["a===", "aGk=aGk=", "aGl=", "aB==", "aGk", "a!k="] {
            assert_eq!(unbase64(bad), None, "{bad}");
        }
    }

    #[test]
    fn base64_pads_each_tail_length() {
        for (data, want) in [("", ""), ("h", "aA=="), ("hi", "aGk="), ("hi!", "aGkh")] {
            let mut g = Grow::new();
            write_base64(data.as_bytes(), &mut g);
            assert_eq!(text(&g), want);
            g.free();
        }
    }

    #[test]
    fn float_ranges_place_nan_last_and_zero_unsigned() {
        let nan = f64::NAN;
        assert!(float_within(nan, Some(0.0), None, false));
        assert!(!float_within(nan, None, Some(f64::INFINITY), true));
        assert!(float_within(-0.0, Some(0.0), Some(1.0), false));
        assert!(float_within(-0.0, None, Some(0.0), true));
        assert!(!float_within(-0.0, None, Some(0.0), false));
        assert!(!float_within(1.0, Some(0.0), Some(1.0), false));
        assert!(float_within(1.0, Some(0.0), Some(1.0), true));
        assert!(!float_within(
            f64::NEG_INFINITY,
            Some(-1.0e300),
            None,
            false
        ));
        let tenth = f64::from(0.1f32);
        assert!(!float_within(tenth, Some(0.0), Some(0.1), true));
    }

    #[test]
    fn refinement_text_over_60_bytes_is_the_value() {
        let mut e = JErr {
            msg: Grow::new(),
            segs: Grow::new(),
            ends: Grow::new(),
        };
        refine_failed(&mut e, Some(&[b'x'; 60]), b"T");
        assert_eq!(text(&e.msg), format!("{} is not a T", "x".repeat(60)));
        e.msg.truncate(0);
        refine_failed(&mut e, Some(&[b'x'; 61]), b"T");
        assert_eq!(text(&e.msg), "the value is not a T");
        e.msg.truncate(0);
        refine_failed(&mut e, None, b"T");
        assert_eq!(text(&e.msg), "the value is not a T");
        e.free();
    }

    #[test]
    fn special_floats_are_strings() {
        let mut g = Grow::new();
        for f in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.5, 2.0] {
            write_float(f, false, &mut g);
            g.push(b' ');
        }
        assert_eq!(text(&g), "\"NaN\" \"Infinity\" \"-Infinity\" 1.5 2.0 ");
        g.free();
    }

    extern "C" fn int_enc(w: *mut Writer, p: *const u8) {
        // SAFETY: the test pushes pointers to `i64`s.
        agl_rt_jw_int(w, unsafe { p.cast::<i64>().read() }, 0);
    }

    /// `t` read: the tree in a compact form, or the message.
    fn parse(t: &str) -> String {
        let mut msg = Grow::new();
        let out = match read(t.as_bytes(), &mut msg) {
            Some(mut d) => {
                let s = dump(&d, d.root as i64);
                d.free();
                s
            }
            None => text(&msg),
        };
        msg.free();
        out
    }

    fn dump(d: &Doc, n: i64) -> String {
        let nd = d.node(n);
        let s = |n| String::from_utf8(d.bytes(n).to_vec()).unwrap();
        match nd.kind {
            NULL => "null".into(),
            FALSE => "false".into(),
            TRUE => "true".into(),
            NUM => s(n),
            STR => format!("{:?}", s(n)),
            ARR => {
                let xs: Vec<String> = (0..nd.n).map(|i| dump(d, d.kid(n, i))).collect();
                format!("[{}]", xs.join(","))
            }
            _ => {
                let ms: Vec<String> = (0..nd.n)
                    .map(|i| format!("{}:{}", s(d.kid(n, 2 * i)), dump(d, d.kid(n, 2 * i + 1))))
                    .collect();
                format!("{{{}}}", ms.join(","))
            }
        }
    }

    #[test]
    fn reads_every_form() {
        assert_eq!(
            parse(" {\"a\": [1, -2.5e3, \"s\\n\", true, null], \"b\": {}} "),
            "{a:[1,-2.5e3,\"s\\n\",true,null],b:{}}"
        );
        assert_eq!(parse("\"\\u00e9\\ud83d\\ude00\""), "\"é😀\"");
        assert_eq!(parse("[]"), "[]");
        assert_eq!(parse("[[1,[2]],{\"x\":[3]}]"), "[[1,[2]],{x:[3]}]");
    }

    #[test]
    fn rejects_what_is_not_json() {
        assert_eq!(parse("{\"a\": }"), "expected a value at line 1, column 7");
        assert_eq!(parse("[1] x"), "text after the value at line 1, column 5");
        assert_eq!(parse("01"), "text after the value at line 1, column 2");
        assert_eq!(parse("\"\\ud800\""), "a lone surrogate at line 1, column 8");
        assert_eq!(
            parse("\"\\u+0e9\""),
            "expected four hex digits at line 1, column 4"
        );
        assert_eq!(parse(""), "unexpected end of text at line 1, column 1");
        assert_eq!(parse("[\n é x"), "expected a value at line 2, column 2");
        assert_eq!(
            parse("{\"a\":1, \"a\":2}"),
            "duplicate key \"a\" at line 1, column 9"
        );
        for (t, want) in [
            ("-", "expected a digit at line 1, column 2"),
            ("1e", "expected a digit in the exponent at line 1, column 3"),
            ("1.", "expected a digit after `.` at line 1, column 3"),
            ("[1,2,]", "expected a value at line 1, column 6"),
            ("[1 2]", "expected `,` or `]` at line 1, column 4"),
            ("{\"a\":1,}", "expected a string key at line 1, column 8"),
            ("{\"a\" 1}", "expected `:` at line 1, column 6"),
            ("{1:1}", "expected a string key at line 1, column 2"),
            (
                "{\"a\":1 \"b\":2}",
                "expected `,` or `}` at line 1, column 8",
            ),
        ] {
            assert_eq!(parse(t), want, "{t}");
        }
    }

    /// An object of `n` members `"k0":0` on, `extra` after the last.
    fn object(n: usize, extra: &str) -> String {
        let ms: Vec<String> = (0..n).map(|i| format!("\"k{i}\":0")).collect();
        format!("{{{}{extra}}}", ms.join(","))
    }

    /// `t` read, and how many keys and slots its duplicate checks saw.
    fn parse_probed(t: &str) -> (String, usize) {
        PROBES.with(|p| p.set(0));
        let out = parse(t);
        (out, PROBES.with(|p| p.get()))
    }

    #[test]
    fn a_large_object_checks_each_key_once() {
        let n = 200_000;
        let (out, probes) = parse_probed(&object(n, ""));
        assert!(out.starts_with("{k0:0,k1:0,"));
        // A scan of the earlier keys would look at about n * n / 2.
        assert!(probes < 8 * n, "{probes} probes for {n} keys");
    }

    #[test]
    fn a_large_object_names_the_duplicate_where_it_stands() {
        for (n, dup) in [(1_000, 3), (100, 0), (17, 16), (16, 15), (5_000, 4_999)] {
            let t = object(n, &format!(",\"k{dup}\":1"));
            let col = t.rfind(&format!("\"k{dup}\"")).unwrap() + 1;
            assert_eq!(
                parse(&t),
                format!("duplicate key \"k{dup}\" at line 1, column {col}"),
                "{n} keys, k{dup} again"
            );
        }
    }

    #[test]
    fn nested_objects_keep_their_keys_apart() {
        // An inner object of the outer's names, itself past the set
        // size, then outer members that grow the outer set again.
        let inner = object(40, "");
        let outer: Vec<String> = (0..100)
            .map(|i| match i {
                30 => format!("\"k{i}\":{inner}"),
                _ => format!("\"k{i}\":0"),
            })
            .collect();
        let ok = format!("{{{}}}", outer.join(","));
        assert!(parse(&ok).starts_with("{k0:0,"));
        let bad = format!("{{{},\"k31\":1}}", outer.join(","));
        let col = bad.rfind("\"k31\"").unwrap() + 1;
        assert_eq!(
            parse(&bad),
            format!("duplicate key \"k31\" at line 1, column {col}")
        );
        let inner_dup = format!("{{\"k0\":{}}}", object(40, ",\"k39\":1"));
        let col = inner_dup.rfind("\"k39\"").unwrap() + 1;
        assert_eq!(
            parse(&inner_dup),
            format!("duplicate key \"k39\" at line 1, column {col}")
        );
    }

    #[test]
    fn deep_nesting_stops_cleanly() {
        let deep = "[".repeat(MAX_DEPTH + 1);
        assert!(parse(&deep).starts_with("nested too deeply"));
        let ok = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        assert!(parse(&ok).starts_with("[[["));
    }

    #[test]
    fn whole_numbers_come_from_the_text() {
        assert_eq!(whole(b"9007199254740993"), Ok(Some(9_007_199_254_740_993)));
        assert_eq!(whole(b"1e2"), Ok(Some(100)));
        assert_eq!(whole(b"100.0"), Ok(Some(100)));
        assert_eq!(whole(b"-0"), Ok(Some(0)));
        assert_eq!(whole(b"1.5"), Err(()));
        assert_eq!(whole(b"1e999999999999999999999"), Ok(None));
        assert_eq!(whole(b"1e-999999999999999999999"), Err(()));
    }

    #[test]
    fn pointer_segments_escape_and_run_outermost_first() {
        let e = agl_rt_je_new();
        let me = jerr(e);
        me.key(b"a/b~c");
        me.index(3);
        let mut p = Grow::new();
        me.path(&mut p);
        assert_eq!(text(&p), "/3/a~1b~0c");
        p.free();
        agl_rt_je_free(e);
    }

    /// What `start` writes, drained by [`agl_rt_jw_run`].
    pub(crate) fn encoded(start: impl FnOnce(*mut Writer)) -> String {
        let w = agl_rt_jw_new();
        start(w);
        let mut out = Str {
            ptr: null_mut(),
            off: 0,
            len: 0,
        };
        agl_rt_jw_run(w, &mut out);
        String::from_utf8(crate::sys::bytes(&out).to_vec()).unwrap()
    }

    /// A `List` of `xs`, `size_of::<T>()` bytes apart.
    pub(crate) fn list_of<T: Copy>(xs: &[T]) -> *mut u8 {
        let es = size_of::<T>();
        let l = crate::list::new(xs.len(), es);
        for (i, &x) in xs.iter().enumerate() {
            // SAFETY: the list has room for `xs.len()` items of `es` bytes.
            unsafe { crate::list::at(l, es, i).cast::<T>().write(x) };
        }
        crate::list::set_len(l, xs.len());
        l
    }

    pub(crate) extern "C" fn int_of(w: *mut Writer, p: *const u8) {
        int_enc(w, p);
    }

    extern "C" fn int_list_enc(w: *mut Writer, p: *const u8) {
        // SAFETY: the test's outer list holds list pointers.
        agl_rt_jw_list(w, unsafe { p.cast::<*mut u8>().read() }, 8, int_enc);
    }

    #[test]
    fn lists_write_their_items_in_order_at_any_nesting() {
        let _g = crate::count::serial();
        let ints = list_of(&[1i64, -2, 3]);
        assert_eq!(encoded(|w| agl_rt_jw_list(w, ints, 8, int_enc)), "[1,-2,3]");
        let empty = list_of::<i64>(&[]);
        assert_eq!(encoded(|w| agl_rt_jw_list(w, empty, 8, int_enc)), "[]");
        assert_eq!(encoded(|w| agl_rt_jw_list(w, null_mut(), 8, int_enc)), "[]");
        let outer = list_of(&[ints, empty, null_mut(), list_of(&[7i64])]);
        assert_eq!(
            encoded(|w| agl_rt_jw_list(w, outer, 8, int_list_enc)),
            "[[1,-2,3],[],[],[7]]"
        );
    }
}
