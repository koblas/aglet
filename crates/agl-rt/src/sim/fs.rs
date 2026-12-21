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
//! Under the real `Io` each entry hands its call to `host_fs` instead
//! (design 846), which adds `5`, a call cut short while it waited; a real
//! view is interned here too, its root holding its encoded place.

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

/// What an `Fs` capability sees (`agl-interp` `Cap`, DOC-SPEC 8
/// "Narrowing"): the canonical root of its view, `None` for a view above
/// the world's root, which sees nothing, and whether it may write.
#[derive(Clone, Copy)]
struct Lens<'v> {
    root: Option<&'v [u8]>,
    read_only: bool,
}

impl Lens<'_> {
    /// The whole file system, writable.
    const WORLD: Lens<'static> = Lens {
        root: Some(b""),
        read_only: false,
    };

    /// The canonical path `p` names in the view: `Denied` above its root
    /// (`natives/fs.rs` `path`).
    fn path<'a>(self, p: &'a [u8]) -> Done<'a, Path> {
        self.root
            .and_then(|r| resolve(r, p))
            .ok_or_else(|| denied(p))
    }

    /// As [`Lens::path`], `Denied` first in a read-only view.
    fn writable<'a>(self, p: &'a [u8]) -> Done<'a, Path> {
        if self.read_only {
            return Err(denied(p));
        }
        self.path(p)
    }

    /// Whether canonical path `at` is the view's root, which is a
    /// directory whatever node is there (design 812).
    fn is_root(self, at: &[u8]) -> bool {
        self.root == Some(at)
    }

    /// As [`Lens::writable`], `Failed("is a directory")` at the view's
    /// root (`natives/fs.rs` `writable_file_path`).
    fn writable_file_path<'a>(self, p: &'a [u8]) -> Done<'a, Path> {
        let at = self.writable(p)?;
        if self.is_root(at.get()) {
            return Err(failed(b"is a directory"));
        }
        Ok(at)
    }
}

/// The canonical form of `path` under view root `root`, itself canonical
/// (`world::resolve`): `.` and empty segments dropped and `..` resolved
/// against `path`'s own segments, `None` when one climbs above `root`.
fn resolve(root: &[u8], path: &[u8]) -> Option<Path> {
    let cap = root.len() + 1 + path.len();
    let ptr = alloc(cap);
    let mut at = Path(Buf { ptr, len: 0 });
    // SAFETY: a fresh block of `cap` bytes, `at`'s alone.
    let buf: &mut [u8] = unsafe { core::slice::from_raw_parts_mut(ptr, cap) };
    buf.get_mut(..root.len())?.copy_from_slice(root);
    let base = root.len();
    let mut n = base;
    for seg in path.split(|&b| b == b'/') {
        match seg {
            b"" | b"." => {}
            b".." => {
                if n == base {
                    return None;
                }
                let cut = buf.get(..n)?.iter().rposition(|&b| b == b'/');
                n = cut.unwrap_or(0).max(base);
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
    fn read<'a>(&self, v: Lens<'_>, p: &'a [u8], text: bool) -> Done<'a, Buf> {
        let at = v.path(p)?;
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

    /// Writes `data` to the file at `p`.
    fn write<'a>(&mut self, v: Lens<'_>, p: &'a [u8], data: &[u8], now: i64) -> Done<'a, ()> {
        let at = v.writable_file_path(p)?;
        self.writable_file(at.get(), p)?;
        self.publish(at.get(), Buf::of(&[data]), now);
        Ok(())
    }

    /// Whether a file may be written at canonical path `at`, written as
    /// `shown`: not over a directory, and under one (`writable_file`).
    fn writable_file<'a>(&self, at: &[u8], shown: &'a [u8]) -> Done<'a, ()> {
        if self.is_dir(at) {
            return Err(failed(b"is a directory"));
        }
        if !self.is_dir(parent(at)) {
            return Err(not_found(shown));
        }
        Ok(())
    }

    /// Puts a file holding `data`, which it takes, at canonical path
    /// `at`, which [`Table::writable_file`] allowed (`publish`).
    fn publish(&mut self, at: &[u8], data: Buf, now: i64) {
        self.put(Node {
            key: Buf::of(&[at]),
            data,
            dir: false,
            modified: now,
        });
    }

    /// `testing.file`: puts a file holding `data` at canonical path `at`,
    /// making the directories above it, all modified `now` (`agl-interp`
    /// `put_file`); else why not: the root or a directory is there, or a
    /// file is in the way.
    fn put_file(&mut self, at: &[u8], data: &[u8], now: i64) -> Result<(), &'static [u8]> {
        if at.is_empty() || self.is_dir(at) {
            return Err(b"is a directory");
        }
        let mut dir = parent(at);
        while !dir.is_empty() {
            if self.get(dir).is_some_and(|n| !n.dir) {
                return Err(b"is under a file");
            }
            dir = parent(dir);
        }
        for (i, _) in at.iter().enumerate().filter(|(_, b)| **b == b'/') {
            let d = at.get(..i).unwrap_or_default();
            if self.get(d).is_none() {
                self.put(Node {
                    key: Buf::of(&[d]),
                    data: Buf::EMPTY,
                    dir: true,
                    modified: now,
                });
            }
        }
        self.publish(at, Buf::of(&[data]), now);
        Ok(())
    }

    /// The canonical path a writer for `p` would publish to, checked at
    /// `create` as a write is (decision ST-2; `creatable`).
    fn creatable<'a>(&self, v: Lens<'_>, p: &'a [u8]) -> Done<'a, Path> {
        let at = v.writable_file_path(p)?;
        self.writable_file(at.get(), p)?;
        Ok(at)
    }

    /// The canonical path of directory `p`, for its children.
    fn list<'a>(&self, v: Lens<'_>, p: &'a [u8]) -> Done<'a, Path> {
        let at = v.path(p)?;
        match self.get(at.get()) {
            Some(n) if n.dir => Ok(at),
            Some(_) => Err(failed(b"not a directory")),
            None => Err(not_found(p)),
        }
    }

    fn stat<'a>(&self, v: Lens<'_>, p: &'a [u8]) -> Done<'a, (Path, Node)> {
        let at = v.path(p)?;
        match self.get(at.get()) {
            Some(n) => Ok((at, n)),
            None => Err(not_found(p)),
        }
    }

    /// Removes the file or empty directory at `p`; the view's root, the
    /// world's included, is not the view's to remove.
    fn remove<'a>(&mut self, v: Lens<'_>, p: &'a [u8]) -> Done<'a, ()> {
        let at = v.writable(p)?;
        if v.is_root(at.get()) {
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

    fn make_dir<'a>(&mut self, v: Lens<'_>, p: &'a [u8], now: i64) -> Done<'a, ()> {
        let at = v.writable(p)?;
        if v.is_root(at.get()) || self.get(at.get()).is_some() {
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
    /// not the view's root, nor onto it or into its own subtree
    /// (design 812).
    fn rename<'a>(&mut self, v: Lens<'_>, from: &'a [u8], to: &'a [u8]) -> Done<'a, ()> {
        let src = v.writable(from)?;
        let dst = v.writable(to)?;
        let (s, d) = (src.get(), dst.get());
        if v.is_root(s) || v.is_root(d) || rest(d, s).is_some() {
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

impl Shape {
    /// The bytes of one entry.
    pub(crate) fn entry_size(&self) -> usize {
        usize::try_from(self.entry_size).unwrap_or(0)
    }
}

/// FNV-1a over the parts, one after another.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    for &b in parts.iter().flat_map(|p| p.iter()) {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A slot of an [`Index`]: a block and the hash it was added under; a
/// null block is a free slot.
#[derive(Clone, Copy)]
struct Slot {
    hash: u64,
    ptr: *mut u8,
}

/// Blocks found by hash: open addressing over `cap` slots, a power of two
/// or none, at most half of them used. Nothing is removed.
struct Index {
    ptr: *mut Slot,
    len: usize,
    cap: usize,
}

impl Index {
    const EMPTY: Index = Index {
        ptr: null_mut(),
        len: 0,
        cap: 0,
    };

    fn slots(&self) -> &[Slot] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: all `cap` slots of the block are written.
        unsafe { core::slice::from_raw_parts(self.ptr, self.cap) }
    }

    /// The block added under `hash` that `is` accepts.
    fn get(&self, hash: u64, is: impl Fn(*mut u8) -> bool) -> Option<*mut u8> {
        let slots = self.slots();
        let mask = slots.len().wrapping_sub(1);
        let mut i = hash as usize & mask;
        // Some slot is free, so the probe ends.
        loop {
            let s = slots.get(i)?;
            if s.ptr.is_null() {
                return None;
            }
            if s.hash == hash && is(s.ptr) {
                return Some(s.ptr);
            }
            i = (i + 1) & mask;
        }
    }

    /// Adds block `ptr` under `hash`.
    fn add(&mut self, hash: u64, ptr: *mut u8) {
        if (self.len + 1).saturating_mul(2) > self.cap {
            self.grow();
        }
        Self::place(self.ptr, self.cap, Slot { hash, ptr });
        self.len += 1;
    }

    /// Writes `s` to the first free slot from its hash in the `cap` slots
    /// at `slots`, of which one is free.
    fn place(slots: *mut Slot, cap: usize, s: Slot) {
        let mask = cap.wrapping_sub(1);
        let mut i = s.hash as usize & mask;
        // SAFETY: `i <= mask < cap`, and every slot is written.
        unsafe {
            while !(*slots.add(i)).ptr.is_null() {
                i = (i + 1) & mask;
            }
            slots.add(i).write(s);
        }
    }

    fn grow(&mut self) {
        let cap = self.cap.saturating_mul(2).max(16);
        let slots: *mut Slot = alloc(cap.saturating_mul(core::mem::size_of::<Slot>())).cast();
        for i in 0..cap {
            // SAFETY: a fresh block of `cap` slots.
            unsafe {
                slots.add(i).write(Slot {
                    hash: 0,
                    ptr: null_mut(),
                })
            };
        }
        for &s in self.slots() {
            if !s.ptr.is_null() {
                Self::place(slots, cap, s);
            }
        }
        if !self.ptr.is_null() {
            free_raw(self.ptr.cast());
        }
        self.ptr = slots;
        self.cap = cap;
    }
}

/// Blocks made once per key and never freed, found by address or by key
/// in constant time either way: `Fs.dir` in a loop of distinct paths
/// makes a view each time.
struct Interned {
    by_addr: Index,
    by_key: Index,
}

impl Interned {
    const EMPTY: Interned = Interned {
        by_addr: Index::EMPTY,
        by_key: Index::EMPTY,
    };

    /// `p` if it was made here.
    fn find(&self, p: *mut u8) -> Option<*mut u8> {
        let a = (p as usize).to_le_bytes();
        self.by_addr.get(fnv(&[&a]), |q| q == p)
    }

    /// The block added under key hash `hash` that `same` accepts.
    fn get(&self, hash: u64, same: impl Fn(*mut u8) -> bool) -> Option<*mut u8> {
        self.by_key.get(hash, same)
    }

    /// Adds block `p` under key hash `hash`; `get` finds no equal one.
    fn add(&mut self, hash: u64, p: *mut u8) {
        let a = (p as usize).to_le_bytes();
        self.by_addr.add(fnv(&[&a]), p);
        self.by_key.add(hash, p);
    }
}

#[cfg(not(test))]
pub(crate) mod entry {
    use super::{
        Buf, Done, Fault, Interned, Lens, NOT_FOUND, Node, Path, Shape, Table, base_name, fnv,
        resolve,
    };
    use crate::Str;
    use crate::cap::EPOCH;
    use crate::count::{self, Drop, text_buf};
    use crate::host_fs::entry as real;
    use crate::list;
    use crate::sched::run::{Scope, agl_rt_io_point, running_scope};
    use crate::stream::{
        FILL_ERR, FILL_NONE, Reader, Writer, agl_rt_reader_boxed, agl_rt_reader_package,
        agl_rt_writer_package,
    };
    use crate::sys::{alloc, bytes, grow_raw, put_str};
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, Ordering};

    static FILES: AtomicPtr<Table> = AtomicPtr::new(null_mut());
    static VIEWS: AtomicPtr<Interned> = AtomicPtr::new(null_mut());

    /// A view made by `Fs.dir` or `Fs.read_only` (design 782): its own
    /// scope token, a plain child of the receiver's with no deadline, so
    /// cancellation walks through it to the receiver and never writes
    /// into it. The token points at `scope`. Never freed.
    #[repr(C)]
    struct View {
        scope: Scope,
        /// The receiver's token: with `root` and `read_only`, its key.
        from: *mut Scope,
        root: Option<Path>,
        read_only: bool,
    }

    /// The hash of a view's key: `from`, `read_only`, and whether it has
    /// a root, then the root's bytes, so no root and the empty one differ.
    fn view_hash(from: *mut Scope, root: Option<&[u8]>, read_only: bool) -> u64 {
        let f = (from as usize).to_le_bytes();
        let tags = [u8::from(read_only), u8::from(root.is_some())];
        fnv(&[&f, &tags, root.unwrap_or_default()])
    }

    /// The view whose token is exactly `tok`, never an ancestor's.
    fn find<'a>(tok: *mut Scope) -> Option<&'a View> {
        let v = views().find(tok.cast())?;
        // SAFETY: views live as long as the program.
        Some(unsafe { &*v.cast::<View>() })
    }

    /// The view of `from` with `root` and `read_only`, made once.
    fn intern(from: *mut Scope, root: Option<Path>, read_only: bool) -> *mut Scope {
        let key = root.as_ref().map(Path::get);
        let hash = view_hash(from, key, read_only);
        let same = |v: *mut u8| {
            // SAFETY: views live as long as the program.
            let w = unsafe { &*v.cast::<View>() };
            w.from == from && w.read_only == read_only && w.root.as_ref().map(Path::get) == key
        };
        if let Some(v) = views().get(hash, same) {
            return v.cast();
        }
        let v: *mut View = alloc(core::mem::size_of::<View>()).cast();
        // SAFETY: a fresh block the size of a `View`.
        unsafe {
            v.write(View {
                scope: Scope::child(from),
                from,
                root,
                read_only,
            });
        }
        views().add(hash, v.cast());
        v.cast()
    }

    fn views<'a>() -> &'a mut Interned {
        let mut t = VIEWS.load(Ordering::Relaxed);
        if t.is_null() {
            t = alloc(core::mem::size_of::<Interned>()).cast();
            // SAFETY: a fresh block the size of an `Interned`.
            unsafe { t.write(Interned::EMPTY) };
            VIEWS.store(t, Ordering::Relaxed);
        }
        // SAFETY: made above or before, and never freed.
        unsafe { &mut *t }
    }

    /// What token `tok` sees: its view's, or the whole file system.
    ///
    /// A token that is no view is taken for an `Io`'s, which sees the
    /// whole writable world. That is sound because only `Io` tokens and
    /// views reach an `Fs` operation, and lookup is by exact pointer,
    /// never through ancestors: a group's or a task's `Io` made inside a
    /// view's scope gets no view, as `agl run`'s `Cap::of_in` gives it
    /// none.
    fn lens<'a>(tok: *mut Scope) -> Lens<'a> {
        match find(tok) {
            Some(v) => Lens {
                root: v.root.as_ref().map(Path::get),
                read_only: v.read_only,
            },
            None => Lens::WORLD,
        }
    }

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
    pub(crate) fn give(out: *mut Str, b: &[u8]) {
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
        write_entry(rec, shape, base_name(key), size, node.dir, node.modified);
    }

    /// Writes an `fs.Entry` of these fields to `rec`, laid out as `shape`.
    pub(crate) fn write_entry(
        rec: *mut u8,
        shape: &Shape,
        name: &[u8],
        size: i64,
        dir: bool,
        modified: i64,
    ) {
        let at = |off: i64| rec.wrapping_add(off.max(0) as usize);
        // SAFETY: `rec` is an `fs.Entry` the emitted `shape` describes.
        unsafe {
            let slot = at(shape.name).cast::<Str>();
            let mut s = Str {
                ptr: null_mut(),
                off: 0,
                len: 0,
            };
            give(&mut s, name);
            slot.write_unaligned(s);
            at(shape.size_at).cast::<i64>().write_unaligned(size);
            at(shape.dir).write(u8::from(dir));
            at(shape.modified).cast::<i64>().write_unaligned(modified);
        }
    }

    fn now() -> i64 {
        crate::cap::agl_rt_clock_now()
    }

    /// `testing.file`: puts `data` at `path` resolved against the world's
    /// root (SM-9), making its parents, timestamped now; else why not.
    pub(crate) fn put_file(path: &[u8], data: &[u8]) -> Result<(), &'static [u8]> {
        let Some(at) = resolve(b"", path) else {
            return Err(b"climbs above the root");
        };
        files().put_file(at.get(), data, now())
    }

    /// `Fs.read_string` (`text` set) or `Fs.read_bytes`: the bytes to `out`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_read(
        tok: *mut Scope,
        path: *const Str,
        text: i32,
        out: *mut Str,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            return real::read(host(tok), tok, bytes(path), text != 0, out, site);
        }
        let r = files().read(lens(tok), bytes(path), text != 0);
        outcome(r, out, |data| give(out, data.get()))
    }

    /// `Fs.write_string` or `Fs.write_bytes` of `data`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_write(
        tok: *mut Scope,
        path: *const Str,
        data: *const Str,
        out: *mut Str,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            return real::write(host(tok), tok, bytes(path), bytes(data), out, site);
        }
        let r = files().write(lens(tok), bytes(path), bytes(data), now());
        outcome(r, out, |()| {})
    }

    /// `Fs.list`: a new list of the entries, laid out as `shape`, to `list`.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_list(
        tok: *mut Scope,
        path: *const Str,
        list: *mut *mut u8,
        shape: *const Shape,
        out: *mut Str,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            // SAFETY: the emitted code passes its shape.
            let shape = unsafe { &*shape };
            return real::list(host(tok), tok, bytes(path), list, shape, out, site);
        }
        let t = files();
        let r = t.list(lens(tok), bytes(path));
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
        tok: *mut Scope,
        path: *const Str,
        rec: *mut u8,
        shape: *const Shape,
        out: *mut Str,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            // SAFETY: the emitted code passes its shape.
            let shape = unsafe { &*shape };
            return real::stat(host(tok), tok, bytes(path), rec, shape, out, site);
        }
        let r = files().stat(lens(tok), bytes(path));
        outcome(r, out, |(at, n): (Path, Node)| {
            // SAFETY: the emitted code passes its shape.
            put_entry(rec, unsafe { &*shape }, at.get(), n);
        })
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_remove(
        tok: *mut Scope,
        path: *const Str,
        out: *mut Str,
        _site: i32,
    ) -> i32 {
        if !crate::simulated() {
            return real::remove(host(tok), bytes(path), out);
        }
        outcome(files().remove(lens(tok), bytes(path)), out, |()| {})
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_make_dir(
        tok: *mut Scope,
        path: *const Str,
        out: *mut Str,
        _site: i32,
    ) -> i32 {
        if !crate::simulated() {
            return real::make_dir(host(tok), bytes(path), out);
        }
        let r = files().make_dir(lens(tok), bytes(path), now());
        outcome(r, out, |()| {})
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_rename(
        tok: *mut Scope,
        from: *const Str,
        to: *const Str,
        out: *mut Str,
        _site: i32,
    ) -> i32 {
        if !crate::simulated() {
            return real::rename(host(tok), bytes(from), bytes(to), out);
        }
        let r = files().rename(lens(tok), bytes(from), bytes(to));
        outcome(r, out, |()| {})
    }

    /// What `tok` sees under the real `Io`: a view's root holds its place
    /// (`host_fs::place_under`), never empty; the world's is empty.
    fn host<'a>(tok: *mut Scope) -> real::Lens<'a> {
        let v = lens(tok);
        real::Lens {
            place: v.root.filter(|r| !r.is_empty()),
            read_only: v.read_only,
        }
    }

    /// `Fs.dir(path)`: the view of `path` under `tok`'s root, `None` when
    /// above it, keeping `tok`'s read-only flag. Never an error. Under the
    /// real `Io` a view is a path, so one above the root is still made,
    /// and each use of it is `Denied` (design 846).
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_dir(tok: *mut Scope, path: *const Str) -> *mut Scope {
        let v = lens(tok);
        if !crate::simulated() {
            let place = crate::host_fs::place_under(host(tok).place, bytes(path));
            let root = Path(Buf::of(&[place.as_slice()]));
            return intern(tok, Some(root), v.read_only);
        }
        let root = v.root.and_then(|r| resolve(r, bytes(path)));
        intern(tok, root, v.read_only)
    }

    /// `Fs.read_only()`: `tok`'s view, read-only.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_read_only(tok: *mut Scope) -> *mut Scope {
        let root = lens(tok).root.map(|r| Path(Buf::of(&[r])));
        intern(tok, root, true)
    }

    // ---- file streams (design 782, decision ST-2) ----

    /// A new counted object of `n` bytes, one owner, marked as the net
    /// pipes' boxes are.
    fn marked_obj(n: usize) -> *mut u8 {
        let p = count::new_obj(n);
        // SAFETY: a fresh block of at least 8 bytes.
        unsafe { p.cast::<i64>().write(1 | count::SHARED) };
        p
    }

    /// The box `{ count, head }` of a file source or sink, followed by
    /// the `eb`-byte errors at `errs`, which it takes.
    pub(crate) fn boxed<T>(head: T, errs: *const u8, n: usize, eb: i64) -> *mut u8 {
        let eb = usize::try_from(eb).unwrap_or(0);
        let size = core::mem::size_of::<T>();
        let b = marked_obj(8 + size + n * eb);
        // SAFETY: a fresh block of the count, `head` and the errors.
        unsafe {
            b.add(8).cast::<T>().write(head);
            core::ptr::copy_nonoverlapping(errs, b.add(8 + size), n * eb);
        }
        b
    }

    /// Where error `which` of the source or sink `head` at `v` is.
    pub(crate) fn err_at<T>(v: *mut T, eb: i64, which: usize) -> *mut u8 {
        let eb = usize::try_from(eb).unwrap_or(0);
        // SAFETY: the errors follow `head` in its box.
        unsafe { v.cast::<u8>().add(core::mem::size_of::<T>() + which * eb) }
    }

    /// A reader's source: a copy of the file as it was at `open`.
    #[repr(C)]
    struct FileIn {
        data: Buf,
        at: usize,
        eb: i64,
    }

    /// A writer's sink: what it was given so far, published at `finish`
    /// to canonical path `at`, written `shown`. Its errors are, in order,
    /// `Cancelled`, `stream.File(fs.NotFound(shown))` and
    /// `stream.File(fs.Failed("is a directory"))`; `er` and `ed` retain
    /// and release one.
    #[repr(C)]
    struct FileOut {
        staged: Buf,
        cap: usize,
        at: Buf,
        shown: Buf,
        eb: i64,
        er: Drop,
        ed: Drop,
    }

    const STOPPED: usize = 0;
    const GONE: usize = 1;
    const IS_DIR: usize = 2;

    /// A reader's box went: its copy of the file goes.
    extern "C" fn file_in_drop(b: *mut u8) {
        // SAFETY: the box `agl_rt_fs_open` made.
        unsafe { (*b.add(8).cast::<FileIn>()).data.free() };
    }

    /// `Src::File`'s fill: an io point in the running task's scope every
    /// time, the end included (ST-6), then up to `max` bytes.
    extern "C" fn file_fill(v: *mut u8, out: *mut Str, max: i64, err: *mut u8, _site: i32) -> i64 {
        let f: *mut FileIn = v.cast();
        // SAFETY: the reader's live source.
        let (data, at, eb) = unsafe { ((*f).data, (*f).at, (*f).eb) };
        if agl_rt_io_point(running_scope()) {
            let n = usize::try_from(eb).unwrap_or(0);
            // SAFETY: `err` holds one error; `Cancelled` holds no count.
            unsafe { core::ptr::copy_nonoverlapping(err_at(f, eb, STOPPED), err, n) };
            return FILL_ERR;
        }
        let rest = data.get().get(at..).unwrap_or_default();
        if rest.is_empty() {
            return FILL_NONE;
        }
        let n = rest.len().min(usize::try_from(max).unwrap_or(0));
        give(out, rest.get(..n).unwrap_or_default());
        // SAFETY: as above.
        unsafe { (*f).at = at + n };
        n as i64
    }

    /// Copies error `which` of sink `o` to `err`, which takes an owner.
    fn give_err(o: *mut FileOut, which: usize, err: *mut u8) -> i64 {
        // SAFETY: the writer's live sink; `err` holds one error.
        unsafe {
            let eb = (*o).eb;
            let n = usize::try_from(eb).unwrap_or(0);
            core::ptr::copy_nonoverlapping(err_at(o, eb, which), err, n);
            if let Some(r) = (*o).er {
                r(err);
            }
        }
        FILL_ERR
    }

    /// Frees what sink `o` holds: its bytes, paths and errors.
    fn free_out(o: *mut FileOut) {
        // SAFETY: the writer's sink, which nothing uses after this.
        unsafe {
            (*o).staged.free();
            (*o).at.free();
            (*o).shown.free();
            if let Some(d) = (*o).ed {
                for k in [STOPPED, GONE, IS_DIR] {
                    d(err_at(o, (*o).eb, k));
                }
            }
        }
    }

    /// A writer's box went unfinished: nothing is published (ST-1).
    extern "C" fn file_out_drop(b: *mut u8) {
        free_out(b.wrapping_add(8).cast());
    }

    /// `Snk::File`'s drain: an io point, then the bytes staged; the file
    /// system is untouched until `finish` (ST-2).
    extern "C" fn file_drain(v: *mut u8, data: *const Str, err: *mut u8, _site: i32) -> i64 {
        let o: *mut FileOut = v.cast();
        if agl_rt_io_point(running_scope()) {
            return give_err(o, STOPPED, err);
        }
        let d = bytes(data);
        if d.is_empty() {
            return 0;
        }
        // SAFETY: the writer's live sink.
        unsafe {
            let (len, cap) = ((*o).staged.len, (*o).cap);
            let want = len.saturating_add(d.len());
            if want > cap {
                let cap2 = want.max(cap.saturating_mul(2));
                (*o).staged.ptr = grow_raw((*o).staged.ptr, cap, cap2);
                (*o).cap = cap2;
            }
            let p = (*o).staged.ptr.add(len);
            core::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len());
            (*o).staged.len = want;
        }
        0
    }

    /// `Snk::File`'s finish, which takes the sink: an io point, then the
    /// staged bytes published, stamped with the virtual clock; a fault is
    /// `stream.File(cause)`.
    extern "C" fn file_finish(v: *mut u8, err: *mut u8, _site: i32) -> i64 {
        let o: *mut FileOut = v.cast();
        let code = if agl_rt_io_point(running_scope()) {
            give_err(o, STOPPED, err)
        } else {
            // SAFETY: the writer's live sink.
            let (at, shown, data) = unsafe { ((*o).at, (*o).shown, (*o).staged) };
            match files().writable_file(at.get(), shown.get()) {
                Ok(()) => {
                    // The staged block moves into the file, slack and all:
                    // the sink no longer holds it.
                    files().publish(at.get(), data, now());
                    // SAFETY: the writer's live sink.
                    unsafe {
                        (*o).staged = Buf::EMPTY;
                        (*o).cap = 0;
                    }
                    0
                }
                Err(Fault(NOT_FOUND, _)) => give_err(o, GONE, err),
                // `writable_file` gives `NotFound` or `Failed("is a
                // directory")`, nothing else.
                Err(_) => give_err(o, IS_DIR, err),
            }
        };
        free_out(o);
        code
    }

    /// `Fs.open(path)` after its io point: a reader of `size` bytes over
    /// the file as it is now, to `rd`. `stopped` is `Cancelled` as
    /// `stream.Error | Cancelled`, `eb` bytes holding no count.
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_open(
        tok: *mut Scope,
        path: *const Str,
        stopped: *const u8,
        eb: i64,
        size: i64,
        rd: *mut *mut Reader,
        out: *mut Str,
        mkerr: real::MkErr,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            let file = real::Stream {
                stopped,
                eb,
                size,
                mkerr,
            };
            return real::open(host(tok), tok, bytes(path), file, rd, out, site);
        }
        let r = files().read(lens(tok), bytes(path), false);
        outcome(r, out, |data| {
            let head = FileIn {
                data: Buf::of(&[data.get()]),
                at: 0,
                eb,
            };
            let b = boxed(head, stopped, 1, eb);
            // The runtime's own source: its reader calls `file_fill`.
            let r = agl_rt_reader_package(b, Some(file_in_drop), size);
            agl_rt_reader_boxed(r, file_fill);
            // SAFETY: the emitted code passes a slot for the reader.
            unsafe { rd.write(r) };
        })
    }

    /// `Fs.create(path)` after its io point: once `path` may be written,
    /// a writer of `size` bytes staging until `finish`, to `wr`. `errs`
    /// holds the sink's three errors, `eb` bytes each, as `stream.Error
    /// | Cancelled`, which `er` and `ed` retain and release; the call
    /// takes them, releasing them when it fails.
    // reason: an entry the emitted code calls with each operand a value.
    #[allow(clippy::too_many_arguments)]
    #[unsafe(no_mangle)]
    pub extern "C" fn agl_rt_fs_create(
        tok: *mut Scope,
        path: *const Str,
        errs: *mut u8,
        eb: i64,
        er: Drop,
        ed: Drop,
        size: i64,
        wr: *mut *mut Writer,
        out: *mut Str,
        mkerr: real::MkErr,
        site: i32,
    ) -> i32 {
        if !crate::simulated() {
            let file = real::Stream {
                stopped: errs,
                eb,
                size,
                mkerr,
            };
            let sink = real::SinkErrs { er, ed };
            return real::create(host(tok), tok, bytes(path), file, sink, wr, out, site);
        }
        let shown = bytes(path);
        let r = files().creatable(lens(tok), shown);
        let failed = r.is_err();
        let code = outcome(r, out, |at: Path| {
            let head = FileOut {
                staged: Buf::EMPTY,
                cap: 0,
                at: Buf::of(&[at.get()]),
                shown: Buf::of(&[shown]),
                eb,
                er,
                ed,
            };
            let b = boxed(head, errs, 3, eb);
            let w = agl_rt_writer_package(
                b,
                Some(file_out_drop),
                file_drain,
                file_finish,
                size,
                eb,
                er,
                ed,
            );
            // SAFETY: the emitted code passes a slot for the writer.
            unsafe { wr.write(w) };
        });
        if failed && let Some(d) = ed {
            let n = usize::try_from(eb).unwrap_or(0);
            for k in 0..3 {
                d(errs.wrapping_add(k * n));
            }
        }
        code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: Lens<'static> = Lens::WORLD;

    fn canon(p: &str) -> Option<String> {
        canon_in("", p)
    }

    fn canon_in(root: &str, p: &str) -> Option<String> {
        resolve(root.as_bytes(), p.as_bytes()).map(|a| String::from_utf8(a.get().to_vec()).unwrap())
    }

    fn view(root: Option<&'static str>, read_only: bool) -> Lens<'static> {
        Lens {
            root: root.map(str::as_bytes),
            read_only,
        }
    }

    #[test]
    fn a_view_resolves_against_its_root_popping_only_its_own_segments() {
        assert_eq!(canon_in("a/b", "c/../d").as_deref(), Some("a/b/d"));
        assert_eq!(canon_in("a/b", ".").as_deref(), Some("a/b"));
        assert_eq!(canon_in("a/b", "c/..").as_deref(), Some("a/b"));
        assert_eq!(canon_in("a/b", "../b/c"), None);
        assert_eq!(canon_in("a", "x/../.."), None);
    }

    #[test]
    fn a_scripted_file_makes_its_parents_or_says_why_not() {
        let mut t = Table::new(0);
        t.put_file(b"a/b/c", b"x", 5).unwrap();
        assert!(t.is_dir(b"a") && t.is_dir(b"a/b"));
        assert_eq!(t.read(W, b"a/b/c", true).unwrap().get(), b"x");
        t.put_file(b"a/b/c", b"y", 6).unwrap();
        assert_eq!(t.read(W, b"a/b/c", true).unwrap().get(), b"y");
        assert_eq!(
            t.put_file(b"a/b/c/d", b"z", 7),
            Err(&b"is under a file"[..])
        );
        assert_eq!(t.put_file(b"a/b", b"z", 7), Err(&b"is a directory"[..]));
        assert_eq!(t.put_file(b"", b"z", 7), Err(&b"is a directory"[..]));
    }

    /// A view's root is a directory whatever node is there (design 812):
    /// the writes refuse it after `read_only` and above-root `Denied`.
    #[test]
    fn views_check_as_agl_run_does() {
        let mut t = Table::new(0);
        t.make_dir(W, b"a", 1).unwrap();
        t.write(W, b"f", b"x", 1).unwrap();
        let a = view(Some("a"), false);
        t.write(a, b"g", b"deep", 2).unwrap();
        assert_eq!(t.read(W, b"a/g", true).unwrap().get(), b"deep");
        assert_eq!(fault(t.remove(a, b".")), (DENIED, ".".into()));
        assert_eq!(fault(t.rename(a, b".", b".")), (DENIED, ".".into()));
        assert_eq!(fault(t.rename(a, b"g", b".")), (DENIED, ".".into()));
        assert_eq!(fault(t.rename(W, b".", b".")), (DENIED, ".".into()));
        assert_eq!(fault(t.write(a, b"../f", b"y", 2)), (DENIED, "../f".into()));
        assert_eq!(
            fault(t.write(a, b".", b"y", 2)),
            (FAILED, "is a directory".into())
        );
        // A missing view's root and a file view's root are directories too.
        let missing = view(Some("missing"), false);
        assert_eq!(fault(t.make_dir(missing, b".", 3)), (EXISTS, ".".into()));
        assert_eq!(
            fault(t.make_dir(missing, b"x/..", 3)),
            (EXISTS, "x/..".into())
        );
        assert!(t.get(b"missing").is_none());
        let file = view(Some("f"), false);
        assert_eq!(
            fault(t.write(file, b".", b"new", 3)),
            (FAILED, "is a directory".into())
        );
        assert!(matches!(
            t.creatable(missing, b"."),
            Err(Fault(FAILED, b"is a directory"))
        ));
        // Under a non-directory root the parent check still sees the node.
        assert_eq!(
            fault(t.write(missing, b"x", b"y", 3)),
            (NOT_FOUND, "x".into())
        );
        // The world's root falls under the same rule.
        assert_eq!(fault(t.make_dir(W, b".", 3)), (EXISTS, ".".into()));
        assert_eq!(
            fault(t.write(W, b".", b"y", 3)),
            (FAILED, "is a directory".into())
        );
        assert!(matches!(
            t.creatable(W, b"."),
            Err(Fault(FAILED, b"is a directory"))
        ));
        assert_eq!(fault(t.rename(file, b"x", b".")), (DENIED, ".".into()));
        assert_eq!(t.read(W, b"f", true).unwrap().get(), b"x");
        assert_eq!(t.read(file, b".", true).unwrap().get(), b"x");
        let ro_file = view(Some("f"), true);
        assert_eq!(fault(t.write(ro_file, b".", b"y", 3)), (DENIED, ".".into()));
        let above = view(None, false);
        assert_eq!(fault(t.write(above, b"x", b"y", 2)), (DENIED, "x".into()));
        let ro = view(Some("a"), true);
        assert_eq!(t.read(ro, b"g", true).unwrap().get(), b"deep");
        assert_eq!(fault(t.remove(ro, b"g")), (DENIED, "g".into()));
        assert_eq!(fault(t.rename(ro, b"g", b"h")), (DENIED, "g".into()));
        assert!(matches!(t.creatable(ro, b"c"), Err(Fault(DENIED, b"c"))));
        assert!(matches!(
            t.creatable(a, b"no/c"),
            Err(Fault(NOT_FOUND, b"no/c"))
        ));
        assert!(matches!(t.creatable(W, b"a"), Err(Fault(FAILED, _))));
        assert_eq!(t.creatable(a, b"c").ok().unwrap().get(), b"a/c");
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
        t.make_dir(W, b"docs", 1).unwrap();
        t.make_dir(W, b"docs/sub", 1).unwrap();
        t.write(W, b"docs/sub/deep.txt", b"deep", 1).unwrap();
        t.write(W, b"docs/b.txt", b"bee", 1).unwrap();
        t.write(W, b"docs-1.txt", b"x", 1).unwrap();
        t.write(W, b"docs.txt", b"x", 1).unwrap();
        assert_eq!(names(&t, ""), ["docs", "docs-1.txt", "docs.txt"]);
        assert_eq!(names(&t, "docs"), ["docs/b.txt", "docs/sub"]);
    }

    #[test]
    fn rename_moves_a_subtree_and_refuses_the_root_and_itself() {
        let mut t = Table::new(0);
        t.make_dir(W, b"a", 1).unwrap();
        t.make_dir(W, b"a/b", 1).unwrap();
        t.write(W, b"a/b/f", b"f", 1).unwrap();
        t.write(W, b"a-1", b"g", 1).unwrap();
        assert_eq!(fault(t.rename(W, b"a", b"a/b/c")), (DENIED, "a/b/c".into()));
        assert_eq!(fault(t.rename(W, b"", b"x")), (DENIED, "x".into()));
        assert_eq!(fault(t.rename(W, b"..", b"x")), (DENIED, "..".into()));
        assert_eq!(fault(t.rename(W, b"a", b"a-1")), (EXISTS, "a-1".into()));
        t.rename(W, b"a", b"z").unwrap();
        assert_eq!(names(&t, ""), ["a-1", "z"]);
        assert_eq!(names(&t, "z/b"), ["z/b/f"]);
        assert_eq!(t.read(W, b"z/b/f", true).unwrap().get(), b"f");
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
        t.make_dir(W, b"m", 5).unwrap();
        t.make_dir(W, b"m/x", 6).unwrap();
        t.write(W, b"m/x/f", b"f", 7).unwrap();
        t.write(W, b"m/y", b"y", 8).unwrap();
        for k in ["c", "m-1", "z"] {
            t.write(W, k.as_bytes(), b"s", 1).unwrap();
        }
        // Two resolved paths and the four new keys: no block for the move.
        let made = crate::sys::counts().0;
        t.rename(W, b"m", b"b").unwrap();
        assert_eq!(crate::sys::counts().0 - made, 6);
        assert_eq!(keys(&t), ["", "b", "b/x", "b/x/f", "b/y", "c", "m-1", "z"]);
        t.rename(W, b"b", b"n").unwrap();
        assert_eq!(keys(&t), ["", "c", "m-1", "n", "n/x", "n/x/f", "n/y", "z"]);
        let times: Vec<i64> = ["n", "n/x", "n/x/f", "n/y"]
            .iter()
            .map(|k| modified(&t, k))
            .collect();
        assert_eq!(times, [5, 6, 7, 8]);
        assert_eq!(t.read(W, b"n/y", true).unwrap().get(), b"y");
    }

    #[test]
    fn every_block_the_table_drops_is_freed_once() {
        let live = || crate::sys::counts().1;
        let before = live();
        let mut t = Table::new(0);
        t.make_dir(W, b"a", 1).unwrap();
        t.make_dir(W, b"a/b", 1).unwrap();
        t.write(W, b"a/b/f", b"x", 1).unwrap();
        t.write(W, b"a/b/f", b"yy", 2).unwrap();
        t.write(W, b"h", b"z", 2).unwrap();
        t.rename(W, b"h", b"a/b/f").unwrap();
        t.write(W, b"g", b"1", 3).unwrap();
        t.write(W, b"e", b"", 3).unwrap();
        t.remove(W, b"e").unwrap();
        t.rename(W, b"a", b"c").unwrap();
        assert_eq!(fault(t.rename(W, b"c", b"g")), (EXISTS, "g".into()));
        t.remove(W, b"c/b/f").unwrap();
        assert_eq!(keys(&t), ["", "c", "c/b", "g"]);
        // The table's block, the keys `c`, `c/b` and `g`, and `g`'s data.
        assert_eq!(live() - before, 5);
    }

    #[test]
    fn each_operation_fails_as_agl_run_does() {
        let mut t = Table::new(0);
        t.make_dir(W, b"d", 1).unwrap();
        t.write(W, b"d/f", b"x", 1).unwrap();
        t.write(W, b"bad", &[0xff], 1).unwrap();
        assert_eq!(
            fault(t.write(W, b"d/f/g", b"x", 1)),
            (NOT_FOUND, "d/f/g".into())
        );
        assert_eq!(
            fault(t.write(W, b"d", b"x", 1)),
            (FAILED, "is a directory".into())
        );
        assert_eq!(
            fault(t.write(W, b"", b"x", 1)),
            (FAILED, "is a directory".into())
        );
        assert_eq!(fault(t.make_dir(W, b"./d", 1)), (EXISTS, "./d".into()));
        assert_eq!(
            fault(t.remove(W, b"d")),
            (FAILED, "directory not empty".into())
        );
        assert_eq!(fault(t.remove(W, b"/")), (DENIED, "/".into()));
        assert_eq!(fault(t.remove(W, b"gone")), (NOT_FOUND, "gone".into()));
        let Fault(k, why) = t.read(W, b"bad", true).err().unwrap();
        assert_eq!((k, why), (FAILED, &b"not UTF-8 text"[..]));
        let Fault(k, why) = t.list(W, b"d/f").err().unwrap();
        assert_eq!((k, why), (FAILED, &b"not a directory"[..]));
        t.remove(W, b"d/f").unwrap();
        t.remove(W, b"d").unwrap();
        assert_eq!(names(&t, ""), ["bad"]);
    }

    /// A finished writer's staged block becomes the file: no copy.
    #[test]
    fn publish_takes_the_block_it_is_given() {
        let mut t = Table::new(0);
        let data = Buf::of(&[b"staged"]);
        t.publish(b"f", data, 1);
        assert_eq!(t.get(b"f").unwrap().data.ptr, data.ptr);
        assert_eq!(t.read(W, b"f", true).unwrap().get(), b"staged");
    }

    /// Block `i` of a test: never read, only compared.
    fn block(i: usize) -> *mut u8 {
        null_mut::<u8>().wrapping_add(16 * (i + 1))
    }

    /// Interns keys `u0` to `u{n - 1}`, then each again, as `Fs.dir` in
    /// a loop does; gives what each made.
    fn intern_all(n: usize) -> (Interned, Vec<*mut u8>) {
        let mut v = Interned::EMPTY;
        let mut made = Vec::with_capacity(n);
        for round in 0..2 {
            for i in 0..n {
                let key = format!("u{i}");
                let hash = fnv(&[key.as_bytes()]);
                let p = match v.get(hash, |q| q == block(i)) {
                    Some(p) => p,
                    None => {
                        v.add(hash, block(i));
                        block(i)
                    }
                };
                if round == 0 {
                    made.push(p);
                } else {
                    assert_eq!(made.get(i), Some(&p));
                }
            }
        }
        (v, made)
    }

    #[test]
    fn interned_blocks_are_found_by_address_and_by_key_once_each() {
        let (v, made) = intern_all(1_000);
        assert!(made.iter().enumerate().all(|(i, &p)| p == block(i)));
        assert_eq!(v.by_key.len, 1_000);
        assert!((0..1_000).all(|i| v.find(block(i)) == Some(block(i))));
        assert_eq!(v.find(block(1_000)), None);
        assert_eq!(Interned::EMPTY.find(block(0)), None);
    }

    /// The fastest of five internings of `n` distinct keys.
    fn fastest(n: usize) -> std::time::Duration {
        (0..5)
            .map(|_| {
                let start = std::time::Instant::now();
                let _ = intern_all(n);
                start.elapsed()
            })
            .min()
            .unwrap_or_default()
    }

    /// `Fs.dir` over distinct paths in a loop is linear, not a scan of
    /// every view made so far.
    #[test]
    fn interning_distinct_views_takes_linear_time() {
        let small = fastest(5_000);
        let large = fastest(40_000);
        // Linear is a ratio near 8, quadratic near 64.
        let ratio = large.as_secs_f64() / small.as_secs_f64().max(1e-6);
        assert!(
            ratio < 24.0,
            "8x the views took {ratio:.1}x as long ({small:?} -> {large:?})"
        );
    }
}
