//! The simulated world's file system (DOC-SPEC 13, "Files and network";
//! design 736): `agl-interp` `natives/fs.rs` and the path helpers of its
//! `world.rs` (decision SM-9), ported for `agl build` with the same checks
//! in the same order and the same reasons. Change one, change the other.
//!
//! The files are one table of nodes sorted by canonical path in byte
//! order, the order of `agl run`'s `BTreeMap<String, Node>`, made on first
//! use holding the root `""`: a directory modified at `EPOCH`. A path
//! resolves against the root; one that climbs above it is `Denied`. One
//! thread uses the table, and no reference is held across a switch.
//!
//! Each operation is one `extern "C"` function giving its outcome: `0` for
//! `Ok`, `1 + k` for variant `k` of `fs.Error` (`NotFound`, `Denied`,
//! `Exists`, `Failed`), whose field it writes to `out` as a new string.

use crate::sys::{alloc, free_raw, grow_raw};
use core::cmp::Ordering;
use core::ptr::null_mut;

const NOT_FOUND: i32 = 1;
const DENIED: i32 = 2;
const EXISTS: i32 = 3;
const FAILED: i32 = 4;

/// An operation's failure: its outcome and the variant's field, the path
/// as the caller wrote it or a reason.
#[derive(Debug, PartialEq)]
struct Fault<'a>(i32, &'a [u8]);

type Done<'a, T> = Result<T, Fault<'a>>;

fn not_found(p: &[u8]) -> Fault<'_> {
    Fault(NOT_FOUND, p)
}

fn denied(p: &[u8]) -> Fault<'_> {
    Fault(DENIED, p)
}

fn exists(p: &[u8]) -> Fault<'_> {
    Fault(EXISTS, p)
}

fn failed(why: &'static [u8]) -> Fault<'static> {
    Fault(FAILED, why)
}

/// Bytes in a block the table owns; the last holder frees it.
#[derive(Clone, Copy)]
struct Buf {
    ptr: *mut u8,
    len: usize,
}

impl Buf {
    const EMPTY: Buf = Buf {
        ptr: null_mut(),
        len: 0,
    };

    /// A copy of the parts, one after another.
    fn of(parts: &[&[u8]]) -> Buf {
        let len = parts.iter().map(|p| p.len()).sum();
        if len == 0 {
            return Buf::EMPTY;
        }
        let ptr = alloc(len);
        let mut at = 0;
        for p in parts {
            // SAFETY: `ptr` holds `len` bytes, `at + p.len()` of them so
            // far; the parts do not overlap the fresh block.
            unsafe { core::ptr::copy_nonoverlapping(p.as_ptr(), ptr.add(at), p.len()) };
            at += p.len();
        }
        Buf { ptr, len }
    }

    /// The bytes. The caller frees no block while it reads them.
    fn get<'a>(self) -> &'a [u8] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: a live block of `len` bytes.
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn free(self) {
        if !self.ptr.is_null() {
            free_raw(self.ptr);
        }
    }
}

/// A canonical path: `/`-separated segments, none empty, `.` or `..`;
/// the root is empty.
struct Path(Buf);

impl Path {
    fn get(&self) -> &[u8] {
        self.0.get()
    }
}

impl Drop for Path {
    fn drop(&mut self) {
        self.0.free();
    }
}

/// The canonical form of `path` under the root (`world::resolve`), with
/// `.` and empty segments dropped and `..` resolved: `None` when it climbs
/// above the root. It is never longer than `path`.
fn resolve(path: &[u8]) -> Option<Path> {
    let ptr = if path.is_empty() {
        null_mut()
    } else {
        alloc(path.len())
    };
    let mut at = Path(Buf { ptr, len: 0 });
    let buf: &mut [u8] = if ptr.is_null() {
        &mut []
    } else {
        // SAFETY: a fresh block of `path.len()` bytes, `at`'s alone.
        unsafe { core::slice::from_raw_parts_mut(ptr, path.len()) }
    };
    let mut n = 0;
    for seg in path.split(|&b| b == b'/') {
        match seg {
            b"" | b"." => {}
            b".." => {
                if n == 0 {
                    return None;
                }
                n = buf.get(..n)?.iter().rposition(|&b| b == b'/').unwrap_or(0);
            }
            s => {
                if n > 0 {
                    *buf.get_mut(n)? = b'/';
                    n += 1;
                }
                buf.get_mut(n..n + s.len())?.copy_from_slice(s);
                n += s.len();
            }
        }
    }
    at.0.len = n;
    Some(at)
}

/// The parent of a canonical path; the root's is itself.
fn parent(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(&[][..], |i| path.get(..i).unwrap_or_default())
}

/// The last segment of a canonical path.
fn base_name(path: &[u8]) -> &[u8] {
    path.iter()
        .rposition(|&b| b == b'/')
        .map_or(path, |i| path.get(i + 1..).unwrap_or_default())
}

/// What follows `at/` in `key` when `key` is under directory `at` (any
/// key under the root, itself included); `None` when it is not.
fn rest<'k>(key: &'k [u8], at: &[u8]) -> Option<&'k [u8]> {
    if at.is_empty() {
        return Some(key);
    }
    key.strip_prefix(at)?.strip_prefix(b"/")
}

/// How `key` orders against the prefix of the keys under `at`: `at/`, or
/// nothing for the root.
fn cmp_prefix(key: &[u8], at: &[u8]) -> Ordering {
    let slash: &[u8] = if at.is_empty() { b"" } else { b"/" };
    key.iter().cmp(at.iter().chain(slash))
}

/// A file (`dir` false) or a directory; a directory's `data` is empty.
#[derive(Clone, Copy)]
struct Node {
    key: Buf,
    data: Buf,
    dir: bool,
    modified: i64,
}

impl Node {
    fn free(self) {
        self.key.free();
        self.data.free();
    }
}

/// Nodes sorted by key, in a block of `cap`.
struct Table {
    ptr: *mut Node,
    len: usize,
    cap: usize,
}

impl Table {
    const fn empty() -> Table {
        Table {
            ptr: null_mut(),
            len: 0,
            cap: 0,
        }
    }

    /// A world's file system: the root alone, modified at `root`.
    fn new(root: i64) -> Table {
        let mut t = Table::empty();
        t.insert_at(
            0,
            Node {
                key: Buf::EMPTY,
                data: Buf::EMPTY,
                dir: true,
                modified: root,
            },
        );
        t
    }

    fn nodes(&self) -> &[Node] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: the first `len` nodes of the block are written.
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn nodes_mut(&mut self) -> &mut [Node] {
        if self.ptr.is_null() {
            return &mut [];
        }
        // SAFETY: the first `len` nodes of the block are written, and the
        // table is borrowed mutably.
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    fn find(&self, key: &[u8]) -> Result<usize, usize> {
        self.nodes().binary_search_by(|n| n.key.get().cmp(key))
    }

    fn get(&self, key: &[u8]) -> Option<Node> {
        let i = self.find(key).ok()?;
        self.nodes().get(i).copied()
    }

    fn is_dir(&self, key: &[u8]) -> bool {
        self.get(key).is_some_and(|n| n.dir)
    }

    fn insert_at(&mut self, i: usize, n: Node) {
        let i = i.min(self.len);
        if self.len == self.cap {
            let cap = self.cap.saturating_mul(2).max(8);
            let size = core::mem::size_of::<Node>();
            self.ptr = grow_raw(
                self.ptr.cast(),
                self.cap.saturating_mul(size),
                cap.saturating_mul(size),
            )
            .cast();
            self.cap = cap;
        }
        // SAFETY: `i <= len < cap`: nodes `i..len` move up one inside
        // the block, then `i` is written.
        unsafe {
            let p = self.ptr.add(i);
            core::ptr::copy(p, p.add(1), self.len - i);
            p.write(n);
        }
        self.len += 1;
    }

    /// Takes node `i` out; its blocks are the caller's.
    fn take_at(&mut self, i: usize) -> Option<Node> {
        let n = self.nodes().get(i).copied()?;
        // SAFETY: `i < len`: nodes `i + 1..len` move down one.
        unsafe {
            let p = self.ptr.add(i);
            core::ptr::copy(p.add(1), p, self.len - i - 1);
        }
        self.len -= 1;
        Some(n)
    }

    /// Puts `n` at its key, freeing the node it replaces.
    fn put(&mut self, n: Node) {
        match self.find(n.key.get()) {
            Ok(i) => {
                if let Some(old) = self.take_at(i) {
                    old.free();
                }
                self.insert_at(i, n);
            }
            Err(i) => self.insert_at(i, n),
        }
    }

    /// Where the keys under directory `at` start.
    fn first_under(&self, at: &[u8]) -> usize {
        self.nodes()
            .partition_point(|n| cmp_prefix(n.key.get(), at) == Ordering::Less)
    }

    /// The nodes under directory `at`, in key order, the root itself
    /// included when `at` is the root.
    fn under<'t>(&'t self, at: &'t [u8]) -> impl Iterator<Item = Node> + 't {
        let from = self.first_under(at);
        self.nodes()
            .get(from..)
            .unwrap_or_default()
            .iter()
            .copied()
            .take_while(move |n| rest(n.key.get(), at).is_some())
    }

    /// The children of directory `at`, in name order (`children`).
    fn children<'t>(&'t self, at: &'t [u8]) -> impl Iterator<Item = Node> + 't {
        self.under(at).filter(move |n| {
            rest(n.key.get(), at).is_some_and(|r| !r.is_empty() && !r.contains(&b'/'))
        })
    }

    /// The bytes of the file at `p`, which must be UTF-8 when `text`.
    fn read<'a>(&self, p: &'a [u8], text: bool) -> Done<'a, Buf> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        let data = match self.get(at.get()) {
            Some(n) if n.dir => return Err(failed(b"is a directory")),
            Some(n) => n.data,
            None => return Err(not_found(p)),
        };
        if text && core::str::from_utf8(data.get()).is_err() {
            return Err(failed(b"not UTF-8 text"));
        }
        Ok(data)
    }

    /// Writes `data` to the file at `p`: not over a directory, the root
    /// included, and under one.
    fn write<'a>(&mut self, p: &'a [u8], data: &[u8], now: i64) -> Done<'a, ()> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        if self.is_dir(at.get()) {
            return Err(failed(b"is a directory"));
        }
        if !self.is_dir(parent(at.get())) {
            return Err(not_found(p));
        }
        self.put(Node {
            key: Buf::of(&[at.get()]),
            data: Buf::of(&[data]),
            dir: false,
            modified: now,
        });
        Ok(())
    }

    /// The canonical path of directory `p`, for its children.
    fn list<'a>(&self, p: &'a [u8]) -> Done<'a, Path> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        match self.get(at.get()) {
            Some(n) if n.dir => Ok(at),
            Some(_) => Err(failed(b"not a directory")),
            None => Err(not_found(p)),
        }
    }

    fn stat<'a>(&self, p: &'a [u8]) -> Done<'a, (Path, Node)> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        match self.get(at.get()) {
            Some(n) => Ok((at, n)),
            None => Err(not_found(p)),
        }
    }

    /// Removes the file or empty directory at `p`; the root is not the
    /// view's to remove.
    fn remove<'a>(&mut self, p: &'a [u8]) -> Done<'a, ()> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        if at.get().is_empty() {
            return Err(denied(p));
        }
        let Ok(i) = self.find(at.get()) else {
            return Err(not_found(p));
        };
        if self.is_dir(at.get()) && self.children(at.get()).next().is_some() {
            return Err(failed(b"directory not empty"));
        }
        if let Some(n) = self.take_at(i) {
            n.free();
        }
        Ok(())
    }

    fn make_dir<'a>(&mut self, p: &'a [u8], now: i64) -> Done<'a, ()> {
        let at = resolve(p).ok_or_else(|| denied(p))?;
        if self.get(at.get()).is_some() {
            return Err(exists(p));
        }
        if !self.is_dir(parent(at.get())) {
            return Err(not_found(p));
        }
        self.put(Node {
            key: Buf::of(&[at.get()]),
            data: Buf::EMPTY,
            dir: true,
            modified: now,
        });
        Ok(())
    }

    /// Moves `from`, and what is under it, to `to`, over a file there:
    /// not the root, nor onto it or into its own subtree.
    fn rename<'a>(&mut self, from: &'a [u8], to: &'a [u8]) -> Done<'a, ()> {
        let src = resolve(from).ok_or_else(|| denied(from))?;
        let dst = resolve(to).ok_or_else(|| denied(to))?;
        let (s, d) = (src.get(), dst.get());
        if s.is_empty() || d.is_empty() || rest(d, s).is_some() {
            return Err(denied(to));
        }
        let Some(node) = self.get(s) else {
            return Err(not_found(from));
        };
        match self.get(d) {
            Some(x) if x.dir || node.dir => return Err(exists(to)),
            _ => {}
        }
        if !self.is_dir(parent(d)) {
            return Err(not_found(to));
        }
        // What is under `s` is one run of keys, and under `d` they keep
        // their order; nothing is under `d` yet (a directory onto one that
        // exists is `Exists`), and `d` is not under `s`, so the run's place
        // under `d` is outside it. One rotation moves the run there.
        let lo = self.first_under(s);
        let k = self.under(s).count();
        let hi = lo + k;
        let to_at = self.first_under(d);
        let at = if to_at <= lo {
            if let Some(span) = self.nodes_mut().get_mut(to_at..hi) {
                span.rotate_right(k.min(span.len()));
            }
            to_at
        } else {
            if let Some(span) = self.nodes_mut().get_mut(lo..to_at) {
                span.rotate_left(k.min(span.len()));
            }
            to_at - k
        };
        // The keys are not in order until each is rewritten.
        for n in self.nodes_mut().get_mut(at..at + k).unwrap_or_default() {
            let tail = rest(n.key.get(), s).unwrap_or_default();
            let key = Buf::of(&[d, b"/", tail]);
            n.key.free();
            n.key = key;
        }
        if let Ok(i) = self.find(s)
            && let Some(n) = self.take_at(i)
        {
            n.key.free();
        }
        self.put(Node {
            key: Buf::of(&[d]),
            ..node
        });
        Ok(())
    }
}

/// Where an `fs.Entry` goes, which the emitted code describes in this
/// order: the entry's size, then the offsets of its fields `name`, `size`
/// (`size_at`), `is_dir` (`dir`) and `modified`.
#[repr(C)]
pub struct Shape {
    entry_size: i64,
    name: i64,
    size_at: i64,
    dir: i64,
    modified: i64,
}

#[cfg(not(test))]
mod entry {
    use super::{Done, Fault, Node, Path, Shape, Table, base_name};
    use crate::Str;
    use crate::cap::EPOCH;
    use crate::count::text_buf;
    use crate::list;
    use crate::sys::{alloc, bytes, put_str};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, Ordering};

    static FILES: AtomicPtr<Table> = AtomicPtr::new(null_mut());

    /// The world's file system, made on first use.
    fn files<'a>() -> &'a mut Table {
        let mut t = FILES.load(Ordering::Relaxed);
        if t.is_null() {
            t = alloc(core::mem::size_of::<Table>()).cast();
            // SAFETY: a fresh block the size of a `Table`.
            unsafe { t.write(Table::new(EPOCH)) };
            FILES.store(t, Ordering::Relaxed);
        }
        // SAFETY: made above or before, and never freed.
        unsafe { &mut *t }
    }

    /// Writes a new string holding a copy of `b` to `out`.
    fn give(out: *mut Str, b: &[u8]) {
        let p = text_buf(b.len());
        // SAFETY: `p` holds `b.len()` bytes; `b` does not overlap it.
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len()) };
        put_str(out, p, b.len());
    }

    /// The outcome of `r`, its error's field written to `out`.
    fn outcome<T>(r: Done<'_, T>, out: *mut Str, ok: impl FnOnce(T)) -> i32 {
        match r {
            Ok(v) => {
                put_str(out, null_mut(), 0);
                ok(v);
                0
            }
            Err(Fault(k, field)) => {
                give(out, field);
                k
            }
        }
    }

    /// Writes the entry of `node` at `key` to `rec`, laid out as `shape`.
    fn put_entry(rec: *mut u8, shape: &Shape, key: &[u8], node: Node) {
        let size = if node.dir { 0 } else { node.data.len as i64 };
        let at = |off: i64| rec.wrapping_add(off.max(0) as usize);
        // SAFETY: `rec` is an `fs.Entry` the emitted `shape` describes.
        unsafe {
            let name = at(shape.name).cast::<Str>();
            let mut s = Str {
                ptr: null_mut(),
                off: 0,
                len: 0,
            };
            give(&mut s, base_name(key));
            name.write_unaligned(s);
            at(shape.size_at).cast::<i64>().write_unaligned(size);
            at(shape.dir).write(u8::from(node.dir));
            at(shape.modified)
                .cast::<i64>()
                .write_unaligned(node.modified);
        }
    }

    fn now() -> i64 {
        crate::cap::agl_rt_clock_now()
    }

    /// `Fs.read_string` (`text` set) or `Fs.read_bytes`: the bytes to `out`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_read(path: *const Str, text: i32, out: *mut Str) -> i32 {
        let r = files().read(bytes(path), text != 0);
        outcome(r, out, |data| give(out, data.get()))
    }

    /// `Fs.write_string` or `Fs.write_bytes` of `data`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_write(path: *const Str, data: *const Str, out: *mut Str) -> i32 {
        let r = files().write(bytes(path), bytes(data), now());
        outcome(r, out, |()| {})
    }

    /// `Fs.list`: a new list of the entries, laid out as `shape`, to `list`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_list(
        path: *const Str,
        list: *mut *mut u8,
        shape: *const Shape,
        out: *mut Str,
    ) -> i32 {
        let t = files();
        let r = t.list(bytes(path));
        outcome(r, out, |at: Path| {
            // SAFETY: the emitted code passes its shape.
            let shape = unsafe { &*shape };
            let esize = shape.entry_size.max(0) as usize;
            let n = t.children(at.get()).count();
            let l = list::new(n, esize);
            for (i, c) in t.children(at.get()).enumerate() {
                put_entry(list::at(l, esize, i), shape, c.key.get(), c);
            }
            list::set_len(l, n);
            // SAFETY: the emitted code passes a slot for the list.
            unsafe { list.write(l) };
        })
    }

    /// `Fs.stat`: the entry, laid out as `shape`, to `rec`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_stat(
        path: *const Str,
        rec: *mut u8,
        shape: *const Shape,
        out: *mut Str,
    ) -> i32 {
        let r = files().stat(bytes(path));
        outcome(r, out, |(at, n): (Path, Node)| {
            // SAFETY: the emitted code passes its shape.
            put_entry(rec, unsafe { &*shape }, at.get(), n);
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_remove(path: *const Str, out: *mut Str) -> i32 {
        outcome(files().remove(bytes(path)), out, |()| {})
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_make_dir(path: *const Str, out: *mut Str) -> i32 {
        outcome(files().make_dir(bytes(path), now()), out, |()| {})
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_rename(from: *const Str, to: *const Str, out: *mut Str) -> i32 {
        outcome(files().rename(bytes(from), bytes(to)), out, |()| {})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canon(p: &str) -> Option<String> {
        resolve(p.as_bytes()).map(|a| String::from_utf8(a.get().to_vec()).unwrap())
    }

    fn names(t: &Table, at: &str) -> Vec<String> {
        t.children(at.as_bytes())
            .map(|n| String::from_utf8(n.key.get().to_vec()).unwrap())
            .collect()
    }

    fn fault(r: Done<'_, ()>) -> (i32, String) {
        let Fault(k, f) = r.unwrap_err();
        (k, String::from_utf8(f.to_vec()).unwrap())
    }

    #[test]
    fn resolve_drops_dots_and_refuses_climbing_above_the_root() {
        assert_eq!(canon("").as_deref(), Some(""));
        assert_eq!(canon("/").as_deref(), Some(""));
        assert_eq!(canon("./docs/../docs/b.txt").as_deref(), Some("docs/b.txt"));
        assert_eq!(canon("a//b/./c/..").as_deref(), Some("a/b"));
        assert_eq!(canon("a/.."), Some(String::new()));
        assert_eq!(canon(".."), None);
        assert_eq!(canon("a/../.."), None);
        assert_eq!(parent(b"a/b"), b"a");
        assert_eq!(parent(b"a"), b"");
        assert_eq!(base_name(b"a/b"), b"b");
        assert_eq!(base_name(b""), b"");
    }

    #[test]
    fn children_skip_descendants_but_not_siblings_that_sort_between() {
        let mut t = Table::new(0);
        t.make_dir(b"docs", 1).unwrap();
        t.make_dir(b"docs/sub", 1).unwrap();
        t.write(b"docs/sub/deep.txt", b"deep", 1).unwrap();
        t.write(b"docs/b.txt", b"bee", 1).unwrap();
        t.write(b"docs-1.txt", b"x", 1).unwrap();
        t.write(b"docs.txt", b"x", 1).unwrap();
        assert_eq!(names(&t, ""), ["docs", "docs-1.txt", "docs.txt"]);
        assert_eq!(names(&t, "docs"), ["docs/b.txt", "docs/sub"]);
    }

    #[test]
    fn rename_moves_a_subtree_and_refuses_the_root_and_itself() {
        let mut t = Table::new(0);
        t.make_dir(b"a", 1).unwrap();
        t.make_dir(b"a/b", 1).unwrap();
        t.write(b"a/b/f", b"f", 1).unwrap();
        t.write(b"a-1", b"g", 1).unwrap();
        assert_eq!(fault(t.rename(b"a", b"a/b/c")), (DENIED, "a/b/c".into()));
        assert_eq!(fault(t.rename(b"", b"x")), (DENIED, "x".into()));
        assert_eq!(fault(t.rename(b"..", b"x")), (DENIED, "..".into()));
        assert_eq!(fault(t.rename(b"a", b"a-1")), (EXISTS, "a-1".into()));
        t.rename(b"a", b"z").unwrap();
        assert_eq!(names(&t, ""), ["a-1", "z"]);
        assert_eq!(names(&t, "z/b"), ["z/b/f"]);
        assert_eq!(t.read(b"z/b/f", true).unwrap().get(), b"f");
        assert!(t.get(b"a/b").is_none());
    }

    fn keys(t: &Table) -> Vec<String> {
        t.nodes()
            .iter()
            .map(|n| String::from_utf8(n.key.get().to_vec()).unwrap())
            .collect()
    }

    fn modified(t: &Table, key: &str) -> i64 {
        t.get(key.as_bytes()).unwrap().modified
    }

    #[test]
    fn rename_moves_the_run_under_a_directory_either_way_in_one_piece() {
        let mut t = Table::new(0);
        t.make_dir(b"m", 5).unwrap();
        t.make_dir(b"m/x", 6).unwrap();
        t.write(b"m/x/f", b"f", 7).unwrap();
        t.write(b"m/y", b"y", 8).unwrap();
        for k in ["c", "m-1", "z"] {
            t.write(k.as_bytes(), b"s", 1).unwrap();
        }
        // Two resolved paths and the four new keys: no block for the move.
        let made = crate::sys::counts().0;
        t.rename(b"m", b"b").unwrap();
        assert_eq!(crate::sys::counts().0 - made, 6);
        assert_eq!(keys(&t), ["", "b", "b/x", "b/x/f", "b/y", "c", "m-1", "z"]);
        t.rename(b"b", b"n").unwrap();
        assert_eq!(keys(&t), ["", "c", "m-1", "n", "n/x", "n/x/f", "n/y", "z"]);
        let times: Vec<i64> = ["n", "n/x", "n/x/f", "n/y"]
            .iter()
            .map(|k| modified(&t, k))
            .collect();
        assert_eq!(times, [5, 6, 7, 8]);
        assert_eq!(t.read(b"n/y", true).unwrap().get(), b"y");
    }

    #[test]
    fn every_block_the_table_drops_is_freed_once() {
        let live = || crate::sys::counts().1;
        let before = live();
        let mut t = Table::new(0);
        t.make_dir(b"a", 1).unwrap();
        t.make_dir(b"a/b", 1).unwrap();
        t.write(b"a/b/f", b"x", 1).unwrap();
        t.write(b"a/b/f", b"yy", 2).unwrap();
        t.write(b"h", b"z", 2).unwrap();
        t.rename(b"h", b"a/b/f").unwrap();
        t.write(b"g", b"1", 3).unwrap();
        t.write(b"e", b"", 3).unwrap();
        t.remove(b"e").unwrap();
        t.rename(b"a", b"c").unwrap();
        assert_eq!(fault(t.rename(b"c", b"g")), (EXISTS, "g".into()));
        t.remove(b"c/b/f").unwrap();
        assert_eq!(keys(&t), ["", "c", "c/b", "g"]);
        // The table's block, the keys `c`, `c/b` and `g`, and `g`'s data.
        assert_eq!(live() - before, 5);
    }

    #[test]
    fn each_operation_fails_as_agl_run_does() {
        let mut t = Table::new(0);
        t.make_dir(b"d", 1).unwrap();
        t.write(b"d/f", b"x", 1).unwrap();
        t.write(b"bad", &[0xff], 1).unwrap();
        assert_eq!(
            fault(t.write(b"d/f/g", b"x", 1)),
            (NOT_FOUND, "d/f/g".into())
        );
        assert_eq!(
            fault(t.write(b"d", b"x", 1)),
            (FAILED, "is a directory".into())
        );
        assert_eq!(
            fault(t.write(b"", b"x", 1)),
            (FAILED, "is a directory".into())
        );
        assert_eq!(fault(t.make_dir(b"./d", 1)), (EXISTS, "./d".into()));
        assert_eq!(
            fault(t.remove(b"d")),
            (FAILED, "directory not empty".into())
        );
        assert_eq!(fault(t.remove(b"/")), (DENIED, "/".into()));
        assert_eq!(fault(t.remove(b"gone")), (NOT_FOUND, "gone".into()));
        let Fault(k, why) = t.read(b"bad", true).err().unwrap();
        assert_eq!((k, why), (FAILED, &b"not UTF-8 text"[..]));
        let Fault(k, why) = t.list(b"d/f").err().unwrap();
        assert_eq!((k, why), (FAILED, &b"not a directory"[..]));
        t.remove(b"d/f").unwrap();
        t.remove(b"d").unwrap();
        assert_eq!(names(&t, ""), ["bad"]);
    }
}
