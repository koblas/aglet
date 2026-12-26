//! Character positions in a `String` (DOC-SPEC 13; design 1004): `len`,
//! `slice` and `find` count characters, and in a long text each costs the
//! same wherever it falls.
//!
//! A string buffer with room for more than [`BLOCK`] bytes has a word before
//! its count, `{ text, count, bytes… }`, that says what is known of its
//! bytes. Its low three bits are the state: not looked at yet, all ASCII,
//! not all ASCII, or not all ASCII with a [`Table`]. The rest is how many
//! bytes there are, or where the table is.
//!
//! What the word says is a function of bytes that never change once a
//! program can see them, so tasks may ask at once: whoever learns more swaps
//! it in, and a thread whose swap failed goes by what it finds. Literals are
//! read-only data that the compiler emits in a final state (`agl-llvm`'s
//! `emit/literal.rs`, which must agree with the layout here).

use crate::sys::bytes;
use crate::{Str, count as counts, races};
use core::sync::atomic::{AtomicI64, Ordering};

/// The bytes of a block. A buffer with room for no more has no word, and a
/// view of no more is walked, so it never looks for one.
pub(crate) const BLOCK: usize = 256;

/// The bits of the word that hold its state.
const STATE: i64 = 7;
/// Nothing has looked at the bytes.
const UNREAD: i64 = 0;
/// Every byte is ASCII, so a position is a byte's. Final.
const ASCII: i64 = 1;
/// Some byte is not ASCII.
const MIXED: i64 = 2;
/// The rest is the address of the text's table, a counted object. Final.
const TABLE: i64 = 3;
/// The rest is how far a literal's table is from this word. Final.
const LITERAL: i64 = 7;

/// The word of a buffer of `n` bytes that nothing has looked at.
pub(crate) fn unread(n: usize) -> i64 {
    (n as i64) << 3 | UNREAD
}

/// The word of the buffer whose bytes start at `b`, one with room for more
/// than [`BLOCK`].
fn word<'a>(b: *const u8) -> &'a AtomicI64 {
    // SAFETY: the word stands before the count, which stands before `b`.
    unsafe { AtomicI64::from_ptr(b.cast_mut().sub(16).cast()) }
}

/// The new buffer at `b`, of `room` bytes, holds only `len`.
pub(crate) fn filled(b: *mut u8, room: usize, len: usize) {
    if room > BLOCK {
        word(b).store(unread(len), Ordering::Relaxed);
    }
}

/// Swaps what is known of the buffer at `b` from `seen` to `known`: the
/// word as it then stands, which another thread may have changed first.
fn swap(b: *const u8, seen: i64, known: i64) -> i64 {
    let w = word(b);
    match races::atomic(|| w.compare_exchange(seen, known, Ordering::Release, Ordering::Acquire)) {
        Ok(_) => known,
        Err(now) => now,
    }
}

/// Looks through the buffer at `b`, whose word is `seen`, up to its first
/// byte that is not ASCII: its word from now on.
#[cold]
fn mark(b: *const u8, seen: i64) -> i64 {
    let n = (seen >> 3) as usize;
    races::reads(b, n);
    #[cfg(test)]
    tests::note_read(n);
    // SAFETY: the buffer holds `n` bytes.
    let all = unsafe { core::slice::from_raw_parts(b, n) };
    let state = if all.is_ascii() { ASCII } else { MIXED };
    swap(b, seen, seen & !STATE | state)
}

/// Where characters start in a buffer that is not all ASCII, cut into blocks
/// of [`BLOCK`] bytes: `{ count, chars, blocks, before[…], block_of[…] }`,
/// all 8-byte words. A character starts at each byte that does not continue
/// one, so this holds for bytes that are not UTF-8 too, which may stand
/// around a view that is (`Bytes.to_string`).
struct Table<'a> {
    /// How many characters there are.
    chars: usize,
    /// How many start before each block.
    before: &'a [u64],
    /// The block that holds each [`BLOCK`]th character.
    block_of: &'a [u64],
}

/// The words of a table before its arrays.
const HEAD: usize = 3;

impl Table<'_> {
    /// The table at `t`.
    ///
    /// # Safety
    /// [`build`] filled it, or the compiler, and it lives as long as this.
    #[inline(always)]
    unsafe fn at<'a>(t: *const u64) -> Table<'a> {
        // SAFETY: the words are those the lengths before them say.
        unsafe {
            let chars = t.add(1).read() as usize;
            let blocks = t.add(2).read() as usize;
            let arrays = t.add(HEAD);
            Table {
                chars,
                before: core::slice::from_raw_parts(arrays, blocks),
                block_of: core::slice::from_raw_parts(arrays.add(blocks), chars.div_ceil(BLOCK)),
            }
        }
    }

    /// How many characters start before byte `at` of buffer `b`.
    #[inline(always)]
    fn before(&self, b: &[u8], at: usize) -> usize {
        let k = at / BLOCK;
        // The end of a text that ends with a block starts no other.
        let Some(before) = self.before.get(k) else {
            return self.chars;
        };
        *before as usize + count(b.get(k * BLOCK..at).unwrap_or_default())
    }
}

/// A view of a buffer that has a table.
struct Tabled<'a> {
    table: Table<'a>,
    /// The buffer up to the view's end, where in it the view starts, and how
    /// many characters start before each of the two.
    b: &'a [u8],
    off: usize,
    first: usize,
    last: usize,
}

impl<'a> Tabled<'a> {
    #[inline(always)]
    fn of(s: &Str, table: Table<'a>) -> Tabled<'a> {
        let (off, end) = (s.off as usize, (s.off + s.len) as usize);
        // SAFETY: the view is of the buffer, whose bytes start at `ptr`.
        let b = unsafe { core::slice::from_raw_parts(s.ptr, end) };
        let (first, last) = (table.before(b, off), table.before(b, end));
        Tabled {
            table,
            b,
            off,
            first,
            last,
        }
    }

    /// Where in the view its character `n` starts, or its end.
    #[inline(always)]
    fn byte(&self, n: usize) -> usize {
        // Of the buffer's characters.
        let n = self.first.saturating_add(n);
        let end = self.b.len() - self.off;
        if n >= self.last {
            return end;
        }
        let near = self.table.block_of.get(n / BLOCK).copied().unwrap_or(0);
        // The view is UTF-8, so from its own start on a block holds at least
        // a quarter as many characters as bytes, and few are stepped over.
        let mut k = (near as usize).max(self.off / BLOCK);
        while let Some(next) = self.table.before.get(k + 1)
            && *next as usize <= n
        {
            #[cfg(test)]
            tests::note_read(8);
            k += 1;
        }
        let (at, before) = match self.table.before.get(k) {
            Some(before) if k * BLOCK > self.off => (k * BLOCK, *before as usize),
            _ => (self.off, self.first),
        };
        at + walk(self.b.get(at..).unwrap_or_default(), n - before) - self.off
    }
}

/// Makes the table of the buffer at `b`, whose word is `seen`, in one pass:
/// its word from now on.
#[cold]
fn build(b: *const u8, seen: i64) -> i64 {
    let n = (seen >> 3) as usize;
    races::reads(b, n);
    // SAFETY: the buffer holds `n` bytes.
    let all = unsafe { core::slice::from_raw_parts(b, n) };
    let blocks = n.div_ceil(BLOCK);
    // A text has at least as many bytes as characters.
    let p = counts::new_table(8 * (HEAD + 2 * blocks));
    let t = p.cast::<u64>();
    let (mut chars, mut j) = (0, 0);
    for (k, part) in all.chunks(BLOCK).enumerate() {
        // SAFETY: `k` is under `blocks`, and `j` stays under a `BLOCK`th of
        // the characters, rounded up.
        unsafe {
            t.add(HEAD + k).write(chars as u64);
            chars += count(part);
            while j * BLOCK < chars {
                t.add(HEAD + blocks + j).write(k as u64);
                j += 1;
            }
        }
    }
    // SAFETY: the head, after the count.
    unsafe {
        t.add(1).write(chars as u64);
        t.add(2).write(blocks as u64);
    }
    publish(b, seen, p)
}

/// Makes `t` the table of the buffer at `b`, whose word was `seen`, unless
/// another thread changed that first, and then frees it: the buffer's word.
fn publish(b: *const u8, seen: i64, t: *mut u8) -> i64 {
    let known = t.expose_provenance() as i64 | TABLE;
    let now = swap(b, seen, known);
    if now == known {
        counts::table_made();
    } else {
        counts::free_obj(t);
    }
    now
}

/// The long buffer at `b` is freed: its table goes with it.
pub(crate) fn freed(b: *const u8) {
    let known = word(b).load(Ordering::Relaxed);
    if known & STATE == TABLE {
        counts::free_obj(address(known));
    }
}

/// The table a word in state [`TABLE`] names.
fn address(known: i64) -> *mut u8 {
    core::ptr::with_exposed_provenance_mut((known & !STATE) as usize)
}

/// What a call may do to learn more of a long text.
#[derive(Clone, Copy, PartialEq, Eq)]
enum May {
    /// Go by what is known.
    Look,
    /// Look through the buffer once. Allocates nothing.
    Mark,
    /// That, or make its table if one look found it mixed.
    Build,
}

/// How the positions of a view are found.
enum How<'a> {
    /// By its bytes, one after another.
    Walk,
    /// Each character is a byte.
    Ascii,
    Table(Tabled<'a>),
}

/// How to find positions in `s`, whose bytes are `b`.
#[inline(always)]
fn how<'a>(s: &Str, b: &[u8], may: May) -> How<'a> {
    if b.len() <= BLOCK {
        return How::Walk;
    }
    let mut known = races::atomic(|| word(s.ptr).load(Ordering::Acquire));
    match known & STATE {
        UNREAD if may != May::Look => known = mark(s.ptr, known),
        MIXED if may == May::Build => known = build(s.ptr, known),
        _ => {}
    }
    let table = match known & STATE {
        ASCII => return How::Ascii,
        TABLE => address(known).cast_const(),
        // SAFETY: the literal's table is that far from its word.
        LITERAL => unsafe { s.ptr.sub(16).offset((known & !STATE) as isize) },
        _ => return How::Walk,
    };
    // SAFETY: the table lives as long as the buffer, which the caller's `s`
    // owns.
    How::Table(Tabled::of(s, unsafe { Table::at(table.cast()) }))
}

/// A slice of no more characters than this walks to its end from its start.
const NEAR: usize = 64;

/// How many characters `s` has. Allocates nothing, as `@noalloc` promises
/// (NA-14), so it never makes a table (BK-136).
pub(crate) fn len(s: &Str) -> usize {
    let b = bytes(s);
    match how(s, b, May::Mark) {
        How::Walk => count(b),
        How::Ascii => b.len(),
        How::Table(t) => t.last - t.first,
    }
}

/// How many characters of `s` start before its byte `at`, where `find` has
/// its match: to look through the text would read past that (DOC-SPEC 13).
pub(crate) fn before(s: &Str, at: usize) -> usize {
    let b = bytes(s);
    match how(s, b, May::Look) {
        How::Walk => count(b.get(..at).unwrap_or_default()),
        How::Ascii => at,
        // As cheap as asking the table.
        How::Table(_) if at <= BLOCK => count(b.get(..at).unwrap_or_default()),
        How::Table(t) => t.table.before(t.b, t.off + at) - t.first,
    }
}

/// The bytes of `s` where characters `from` and `to` start; its end for one
/// it does not have, and no less than the first for the second.
pub(crate) fn slice(s: &Str, from: usize, to: usize) -> (usize, usize) {
    let b = bytes(s);
    let to = to.max(from);
    match how(s, b, May::Build) {
        How::Walk => {
            let start = walk(b, from);
            let rest = b.get(start..).unwrap_or_default();
            (start, start + walk(rest, to - from))
        }
        How::Ascii => (from.min(b.len()), to.min(b.len())),
        How::Table(t) => {
            let start = t.byte(from);
            if to - from <= NEAR {
                let rest = b.get(start..).unwrap_or_default();
                return (start, start + walk(rest, to - from));
            }
            (start, t.byte(to))
        }
    }
}

/// How many characters start in `b`: the bytes that are not `0b10xx_xxxx`.
fn count(b: &[u8]) -> usize {
    #[cfg(test)]
    tests::note_read(b.len());
    let mut n = 0;
    // A sum of bytes, which the compiler makes a vector's; 128 of them fit.
    for part in b.chunks(128) {
        let sum: u8 = part.iter().map(|c| u8::from(c & 0xC0 != 0x80)).sum();
        n += usize::from(sum);
    }
    n
}

/// Where character `n` starts in `b`, or its end when it has no more than
/// `n`.
fn walk(b: &[u8], mut n: usize) -> usize {
    let (words, _) = b.as_chunks::<8>();
    let mut at = 0;
    for w in words {
        let w = u64::from_le_bytes(*w);
        // The top bit of each byte that continues a character.
        let more = w & !(w << 1) & 0x8080_8080_8080_8080;
        let starts = 8 - more.count_ones() as usize;
        if starts > n {
            break;
        }
        n -= starts;
        at += 8;
    }
    for c in b.get(at..).unwrap_or_default() {
        if c & 0xC0 != 0x80 {
            if n == 0 {
                break;
            }
            n -= 1;
        }
        at += 1;
    }
    #[cfg(test)]
    tests::note_read(at);
    at
}

/// The bytes that the buffer at `b`, one of more than [`BLOCK`], says it
/// holds, before its text was asked anything.
#[cfg(test)]
pub(crate) fn unread_len(b: *const u8) -> Option<usize> {
    let w = word(b).load(Ordering::Relaxed);
    (w & STATE == UNREAD).then_some((w >> 3) as usize)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::count::{agl_rt_str_release, serial, text_buf};
    use core::cell::Cell;

    std::thread_local! {
        static READ: Cell<usize> = const { Cell::new(0) };
    }

    /// Notes that `n` bytes of a text or its table were read.
    pub(super) fn note_read(n: usize) {
        READ.with(|r| r.set(r.get() + n));
    }

    /// The bytes `f` read of a text or its table.
    fn reads<R>(f: impl FnOnce() -> R) -> usize {
        let before = READ.with(Cell::get);
        let _ = f();
        READ.with(Cell::get) - before
    }

    /// A new buffer that holds `b`, whole.
    fn text(b: &[u8]) -> Str {
        let ptr = text_buf(b.len());
        // SAFETY: `ptr` holds `b.len()` bytes.
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), ptr, b.len()) };
        Str {
            ptr,
            off: 0,
            len: b.len() as i64,
        }
    }

    /// Bytes `from..to` of `s`.
    fn view(s: &Str, from: usize, to: usize) -> Str {
        Str {
            ptr: s.ptr,
            off: s.off + from as i64,
            len: (to - from) as i64,
        }
    }

    fn tables() -> i64 {
        counts::tables()
    }

    /// xorshift64.
    fn next(x: &mut u64) -> usize {
        *x ^= *x << 13;
        *x ^= *x >> 7;
        *x ^= *x << 17;
        (*x >> 8) as usize
    }

    /// `n` characters of one to four bytes, drawn from `x`.
    fn mixed(x: &mut u64, n: usize) -> String {
        let of = ['a', ' ', 'é', 'ß', '日', '本', '𝄞', 'z'];
        (0..n).map(|_| of[next(x) % of.len()]).collect()
    }

    /// Every answer about `s` is what its characters say.
    fn agrees(s: &Str) {
        let t = std::str::from_utf8(bytes(s)).unwrap().to_string();
        let mut at: Vec<usize> = t.char_indices().map(|(i, _)| i).collect();
        let n = at.len();
        at.push(t.len());
        let byte = |k: usize| at[k.min(n)];
        assert_eq!(len(s), n);
        for k in 0..=n + 2 {
            for wide in [0, 1, 64, 65, 1000] {
                assert_eq!(slice(s, k, k + wide), (byte(k), byte(k + wide)), "{k}");
            }
            if k <= n {
                assert_eq!(before(s, byte(k)), k);
            }
        }
        assert_eq!(slice(s, 3, 1), (byte(3), byte(3)));
        assert_eq!(slice(s, 1, usize::MAX), (byte(1), t.len()));
        assert_eq!(slice(s, usize::MAX, usize::MAX), (t.len(), t.len()));
    }

    #[test]
    fn a_walk_stops_at_the_character_asked_for() {
        let s = "aé日𝄞 plain text";
        for k in 0..=s.chars().count() + 1 {
            let at = s.char_indices().nth(k).map_or(s.len(), |(i, _)| i);
            assert_eq!(walk(s.as_bytes(), k), at, "{k}");
            assert_eq!(count(&s.as_bytes()[..at]), k.min(s.chars().count()));
        }
        // Bytes that start no character before the first.
        assert_eq!(walk(b"\x80\x80\x80\x80\x80\x80\x80\x80\x80a", 0), 9);
        assert_eq!(count(&[b'x'; 1000]), 1000);
    }

    #[test]
    fn answers_are_those_of_a_plain_walk() {
        let _g = serial();
        let x = &mut 7u64;
        for n in [0, 1, 80, 255, 256, 257, 258, 700, 2000] {
            let s = text(mixed(x, n).as_bytes());
            agrees(&s);
            agl_rt_str_release(s.ptr);
            let s = text("x".repeat(n).as_bytes());
            agrees(&s);
            agl_rt_str_release(s.ptr);
        }
        // Texts that end on a block, with and without a last character over
        // several bytes.
        for tail in ["x", "é", "日", "𝄞"] {
            let s = text(format!("{}{tail}", "é".repeat(256 - 2)).as_bytes());
            agrees(&s);
            agl_rt_str_release(s.ptr);
            let s = text(format!("é{}{tail}", "x".repeat(510 - tail.len())).as_bytes());
            assert_eq!(s.len, 512);
            agrees(&s);
            agl_rt_str_release(s.ptr);
        }
    }

    #[test]
    fn a_view_answers_from_its_own_start_whatever_stands_around_it() {
        let _g = serial();
        let x = &mut 11u64;
        for pad in [0x80, 0xff, b'a', 0xe6] {
            for around in [0, 1, 255, 256, 2000] {
                let t = mixed(x, 700);
                let mut b = vec![pad; around];
                b.extend(t.as_bytes());
                b.extend(vec![pad; around]);
                let s = text(&b);
                agrees(&view(&s, around, around + t.len()));
                // A view of the view, from the first character past the
                // middle of a block.
                let from = (300..).find(|i| t.is_char_boundary(*i)).unwrap();
                let to = (900..).find(|i| t.is_char_boundary(*i)).unwrap();
                agrees(&view(&s, around + from, around + to));
                agl_rt_str_release(s.ptr);
            }
        }
    }

    /// The most bytes a call may read of a long text that has its table:
    /// a block for each lookup, and a walk.
    const MOST: usize = 5 * BLOCK;

    #[test]
    fn a_position_costs_the_same_anywhere_in_a_long_text() {
        let _g = serial();
        let x = &mut 3u64;
        for t in ["x".repeat(1 << 20), mixed(x, 420_000)] {
            let n = t.chars().count();
            let s = text(t.as_bytes());
            // The first looks may each read all of it.
            len(&s);
            slice(&s, 0, 1);
            for k in [0, 1, n / 2, n - 1, n] {
                assert!(reads(|| slice(&s, k, k + 1)) <= MOST, "slice at {k}");
                assert!(reads(|| slice(&s, k, n)) <= MOST, "rest from {k}");
                assert!(reads(|| slice(&s, 0, k)) <= MOST, "head to {k}");
            }
            assert!(reads(|| len(&s)) <= MOST, "len");
            assert!(reads(|| before(&s, t.len())) <= MOST, "find");
            agl_rt_str_release(s.ptr);
        }
    }

    #[test]
    fn a_search_counts_no_further_than_its_match_and_makes_nothing() {
        let _g = serial();
        let s = text("é".repeat(1 << 19).as_bytes());
        let had = tables();
        for at in [0, 2, 1000, 1 << 19] {
            assert_eq!(reads(|| assert_eq!(before(&s, at), at / 2)), at);
        }
        // Once the text is known to be mixed, `find` still makes no table.
        len(&s);
        assert_eq!(reads(|| before(&s, 1000)), 1000);
        assert_eq!(tables(), had);
        agl_rt_str_release(s.ptr);
    }

    #[test]
    fn only_a_slice_of_text_known_to_be_mixed_makes_a_table() {
        let _g = serial();
        let live = counts::stats()[0];
        let had = tables();
        let s = text("é".repeat(400).as_bytes());
        for _ in 0..3 {
            len(&s);
        }
        assert_eq!(tables(), had, "`len` allocates nothing (BK-136)");
        slice(&s, 1, 2);
        assert_eq!(tables(), had + 1, "`len` found it mixed");
        slice(&s, 1, 2);
        slice(&view(&s, 100, 700), 1, 200);
        assert_eq!(tables(), had + 1);
        agl_rt_str_release(s.ptr);
        // One slice, its bounds far apart, is one look; ASCII and short
        // text need no table.
        let once = text("é".repeat(400).as_bytes());
        slice(&once, 1, 300);
        agl_rt_str_release(once.ptr);
        for t in ["x".repeat(800), "é".repeat(128)] {
            let s = text(t.as_bytes());
            for _ in 0..3 {
                slice(&s, 1, 100);
            }
            agl_rt_str_release(s.ptr);
        }
        assert_eq!(tables(), had + 1);
        assert_eq!(counts::stats()[0], live, "tables go with their buffers");
    }

    #[test]
    fn two_threads_that_ask_at_once_leave_one_table() {
        let g = serial();
        let live = counts::stats()[0];
        let t = mixed(&mut 5u64, 5000);
        let (n, end) = (t.chars().count(), t.len());
        for _ in 0..200 {
            let had = tables();
            let s = text(t.as_bytes());
            let at = s.ptr.expose_provenance();
            let start = std::sync::Barrier::new(2);
            std::thread::scope(|scope| {
                for _ in 0..2 {
                    scope.spawn(|| {
                        let _held = g.lent();
                        let s = Str {
                            ptr: core::ptr::with_exposed_provenance(at),
                            off: 0,
                            len: end as i64,
                        };
                        start.wait();
                        for _ in 0..4 {
                            assert_eq!(slice(&s, n - 1, n).1, end);
                            assert_eq!(slice(&s, 0, 1).0, 0);
                            assert_eq!(len(&s), n);
                        }
                    });
                }
            });
            assert_eq!(tables(), had + 1);
            agl_rt_str_release(s.ptr);
            assert_eq!(counts::stats()[0], live);
        }
    }

    #[test]
    fn a_table_that_comes_second_is_freed_and_the_first_stays() {
        let _g = serial();
        let t = mixed(&mut 9u64, 600);
        let s = text(t.as_bytes());
        let seen = mark(s.ptr, word(s.ptr).load(Ordering::Relaxed));
        assert_eq!(seen & STATE, MIXED);
        let (live, had) = (counts::stats()[0], tables());
        let first = build(s.ptr, seen);
        assert_eq!(first & STATE, TABLE);
        // Threads that read the word before the first was there.
        assert_eq!(build(s.ptr, seen), first);
        assert_eq!(mark(s.ptr, seen & !STATE), first);
        assert_eq!(word(s.ptr).load(Ordering::Relaxed), first);
        assert_eq!((counts::stats()[0], tables()), (live + 1, had + 1));
        agrees(&s);
        agl_rt_str_release(s.ptr);
        assert_eq!(counts::stats()[0], live - 1);
    }

    #[test]
    fn a_long_buffer_knows_its_length_from_the_start() {
        let _g = serial();
        for n in [257, 4096] {
            let b = text_buf(n);
            assert_eq!(unread_len(b), Some(n));
            agl_rt_str_release(b);
        }
    }
}
