//! The real `Fs` of a compiled program (DOC-SPEC 13 `std.fs` and
//! "Narrowing"; design 846, decisions AR-27 to AR-32): `agl-interp`
//! `host/fs.rs` ported onto libc calls declared here (BK-2), the same walk
//! and checks in the same order. Change one, change the other.
//!
//! The world (no place) follows the host: the path as written, handed
//! whole to the kernel at `AT_FDCWD`, links followed, `..` physical. A
//! view is a path, never a held descriptor: each call opens the world path
//! and walks every layer's segments and the operation's, one `openat` with
//! `O_NOFOLLOW` a component, keeping a floor per layer, so neither `..`
//! nor a link leaves the view. Errors match the simulated `Fs`'s fault
//! sites, the path as the caller wrote it.
//!
//! Everything here but [`entry`] may run on a helper thread (design 844):
//! it allocates with libc (`poll::raw_*`), never the runtime's allocator,
//! and sees no AGL value. Every descriptor and staged file is owned by a
//! value whose `Drop` closes or unlinks it.

use crate::poll::{raw_alloc, raw_free, raw_grow};
use core::sync::atomic::{AtomicU64, Ordering};

// reason: `*mut u8` for `void *` and `struct stat *` is the same ABI, and
// matches `poll.rs`'s declarations; the lint fires in the unit tests,
// where `std` declares these symbols too.
#[allow(suspicious_runtime_symbol_definitions, clashing_extern_declarations)]
unsafe extern "C" {
    fn openat(dir: i32, path: *const u8, flags: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
    fn read(fd: i32, buf: *mut u8, n: usize) -> isize;
    fn write(fd: i32, buf: *const u8, n: usize) -> isize;
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86_64"),
        link_name = "fstat$INODE64"
    )]
    fn fstat(fd: i32, st: *mut u8) -> i32;
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86_64"),
        link_name = "fstatat$INODE64"
    )]
    fn fstatat(dir: i32, path: *const u8, st: *mut u8, flags: i32) -> i32;
    fn mkdirat(dir: i32, path: *const u8, mode: u32) -> i32;
    fn unlinkat(dir: i32, path: *const u8, flags: i32) -> i32;
    fn renameat(from_dir: i32, from: *const u8, to_dir: i32, to: *const u8) -> i32;
    fn linkat(from_dir: i32, from: *const u8, to_dir: i32, to: *const u8, flags: i32) -> i32;
    fn readlinkat(dir: i32, path: *const u8, buf: *mut u8, n: usize) -> isize;
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86_64"),
        link_name = "fdopendir$INODE64"
    )]
    fn fdopendir(fd: i32) -> *mut u8;
    #[cfg_attr(
        all(target_os = "macos", target_arch = "x86_64"),
        link_name = "readdir$INODE64"
    )]
    fn readdir(d: *mut u8) -> *mut u8;
    fn closedir(d: *mut u8) -> i32;
    fn getpid() -> i32;
    #[cfg(target_os = "macos")]
    fn __error() -> *mut i32;
    #[cfg(not(target_os = "macos"))]
    fn __errno_location() -> *mut i32;
}

/// The calling thread's `errno` slot.
fn errno_at() -> *mut i32 {
    // SAFETY: libc's thread-local `errno` location.
    unsafe {
        #[cfg(target_os = "macos")]
        let p = __error();
        #[cfg(not(target_os = "macos"))]
        let p = __errno_location();
        p
    }
}

fn errno() -> i32 {
    // SAFETY: libc's live thread-local slot.
    unsafe { *errno_at() }
}

// The same on macOS and Linux.
const EPERM: i32 = 1;
const ENOENT: i32 = 2;
const EINTR: i32 = 4;
const EIO: i32 = 5;
const EBADF: i32 = 9;
const EACCES: i32 = 13;
const EBUSY: i32 = 16;
const EEXIST: i32 = 17;
const ENOTDIR: i32 = 20;
const EISDIR: i32 = 21;
const EINVAL: i32 = 22;
const EROFS: i32 = 30;
const O_RDONLY: i32 = 0;
const O_WRONLY: i32 = 1;
const S_IFMT: u32 = 0o170_000;
const S_IFDIR: u32 = 0o040_000;

/// `<sys/fcntl.h>`, `<sys/errno.h>`, `struct stat` (64-bit inodes) and
/// `struct dirent` of macOS.
#[cfg(target_os = "macos")]
mod os {
    pub(super) const O_CREAT: i32 = 0x200;
    pub(super) const O_EXCL: i32 = 0x800;
    pub(super) const O_NOFOLLOW: i32 = 0x100;
    pub(super) const O_DIRECTORY: i32 = 0x10_0000;
    pub(super) const O_CLOEXEC: i32 = 0x100_0000;
    pub(super) const AT_FDCWD: i32 = -2;
    pub(super) const AT_SYMLINK_NOFOLLOW: i32 = 0x20;
    pub(super) const AT_REMOVEDIR: i32 = 0x80;
    pub(super) const ELOOP: i32 = 62;
    pub(super) const ENOTEMPTY: i32 = 66;
    pub(super) const ENOTSUP: i32 = 45;
    pub(super) const EOPNOTSUPP: i32 = 102;
    /// `st_mode`, a `u16`; `st_mtimespec`; `st_size`.
    pub(super) const MODE_AT: usize = 4;
    pub(super) const MODE_WIDE: bool = false;
    pub(super) const MTIME_AT: usize = 48;
    pub(super) const SIZE_AT: usize = 96;
    pub(super) const STAT_SIZE: usize = 144;
    /// `d_name` after `d_ino`, `d_seekoff`, `d_reclen`, `d_namlen` and
    /// `d_type`.
    pub(super) const NAME_AT: usize = 21;
}

/// `<fcntl.h>`, `<errno.h>`, `struct stat` and `struct dirent` of Linux
/// (glibc and musl alike).
#[cfg(target_os = "linux")]
mod os {
    pub(super) const O_CREAT: i32 = 0o100;
    pub(super) const O_EXCL: i32 = 0o200;
    #[cfg(target_arch = "x86_64")]
    pub(super) const O_NOFOLLOW: i32 = 0o400_000;
    #[cfg(target_arch = "x86_64")]
    pub(super) const O_DIRECTORY: i32 = 0o200_000;
    #[cfg(not(target_arch = "x86_64"))]
    pub(super) const O_NOFOLLOW: i32 = 0o100_000;
    #[cfg(not(target_arch = "x86_64"))]
    pub(super) const O_DIRECTORY: i32 = 0o40_000;
    pub(super) const O_CLOEXEC: i32 = 0o2_000_000;
    pub(super) const AT_FDCWD: i32 = -100;
    pub(super) const AT_SYMLINK_NOFOLLOW: i32 = 0x100;
    pub(super) const AT_REMOVEDIR: i32 = 0x200;
    pub(super) const ELOOP: i32 = 40;
    pub(super) const ENOTEMPTY: i32 = 39;
    pub(super) const ENOTSUP: i32 = 95;
    pub(super) const EOPNOTSUPP: i32 = ENOTSUP;
    /// `st_mode`, a `u32`; `st_mtim`; `st_size`.
    #[cfg(target_arch = "x86_64")]
    pub(super) const MODE_AT: usize = 24;
    #[cfg(not(target_arch = "x86_64"))]
    pub(super) const MODE_AT: usize = 16;
    pub(super) const MODE_WIDE: bool = true;
    pub(super) const MTIME_AT: usize = 88;
    pub(super) const SIZE_AT: usize = 48;
    #[cfg(target_arch = "x86_64")]
    pub(super) const STAT_SIZE: usize = 144;
    #[cfg(not(target_arch = "x86_64"))]
    pub(super) const STAT_SIZE: usize = 128;
    /// `d_name` after `d_ino`, `d_off`, `d_reclen` and `d_type`.
    pub(super) const NAME_AT: usize = 19;
}

use os::{AT_FDCWD, AT_REMOVEDIR, AT_SYMLINK_NOFOLLOW, ELOOP, ENOTEMPTY};

/// How many links one walk follows; one more is `Failed("too many
/// links")`.
const MAX_LINKS: usize = 40;

/// The outcomes an `agl_rt_fs_*` call gives (`agl-llvm` `emit/fs.rs`):
/// `fs.Error`'s variants, then a call cut short while it waited.
pub(crate) const NOT_FOUND: i32 = 1;
pub(crate) const DENIED: i32 = 2;
pub(crate) const EXISTS: i32 = 3;
pub(crate) const FAILED: i32 = 4;
pub(crate) const CUT: i32 = 5;

// ---- owned memory and descriptors, on libc's allocator ----

/// A growable array of plain items in a libc block, freed when dropped.
pub(crate) struct Raw<T: Copy> {
    ptr: *mut T,
    len: usize,
    cap: usize,
}

/// Bytes in a libc block.
pub(crate) type Bytes = Raw<u8>;

impl<T: Copy> Raw<T> {
    pub(crate) const fn new() -> Self {
        Raw {
            ptr: core::ptr::null_mut(),
            len: 0,
            cap: 0,
        }
    }

    pub(crate) fn of(items: &[T]) -> Self {
        let mut r = Raw::new();
        r.extend(items);
        r
    }

    fn reserve(&mut self, more: usize) {
        let need = self.len.saturating_add(more);
        if need <= self.cap {
            return;
        }
        let cap = need.max(self.cap.saturating_mul(2)).max(16);
        let bytes = cap.saturating_mul(size_of::<T>().max(1));
        let p = if self.ptr.is_null() {
            raw_alloc(bytes)
        } else {
            raw_grow(self.ptr.cast(), bytes)
        };
        if p.is_null() {
            crate::sys::out_of_memory();
        }
        self.ptr = p.cast();
        self.cap = cap;
    }

    pub(crate) fn push(&mut self, v: T) {
        self.reserve(1);
        // SAFETY: room for one more item.
        unsafe { self.ptr.add(self.len).write(v) };
        self.len += 1;
    }

    pub(crate) fn extend(&mut self, vs: &[T]) {
        self.reserve(vs.len());
        // SAFETY: room for `vs`, which is not this block.
        unsafe { core::ptr::copy_nonoverlapping(vs.as_ptr(), self.ptr.add(self.len), vs.len()) };
        self.len += vs.len();
    }

    pub(crate) fn as_slice(&self) -> &[T] {
        if self.ptr.is_null() {
            return &[];
        }
        // SAFETY: `len` live items.
        unsafe { core::slice::from_raw_parts(self.ptr, self.len) }
    }

    fn as_mut_slice(&mut self) -> &mut [T] {
        if self.ptr.is_null() {
            return &mut [];
        }
        // SAFETY: `len` live items, this block's alone.
        unsafe { core::slice::from_raw_parts_mut(self.ptr, self.len) }
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len == 0
    }

    fn pop(&mut self) -> Option<T> {
        let v = self.as_slice().last().copied()?;
        self.len -= 1;
        Some(v)
    }

    fn truncate(&mut self, n: usize) {
        self.len = self.len.min(n);
    }
}

impl<T: Copy> Drop for Raw<T> {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            raw_free(self.ptr.cast());
        }
    }
}

/// An open descriptor, closed when dropped.
pub(crate) struct Fd(i32);

impl Fd {
    pub(crate) fn raw(&self) -> i32 {
        self.0
    }

    /// The descriptor, no longer closed by this value.
    fn into_raw(self) -> i32 {
        let fd = self.0;
        core::mem::forget(self);
        fd
    }
}

impl Drop for Fd {
    fn drop(&mut self) {
        // SAFETY: libc `close` of a descriptor this value owns.
        unsafe { close(self.0) };
    }
}

/// `p` as a C string: `EINVAL` when it holds a NUL, as the host has it.
fn c_path(p: &[u8]) -> Result<Bytes, i32> {
    if p.contains(&0) {
        return Err(EINVAL);
    }
    let mut b = Bytes::of(p);
    b.push(0);
    Ok(b)
}

/// Runs `f` until it is not interrupted: its result, or `errno`.
fn retry(mut f: impl FnMut() -> isize) -> Result<isize, i32> {
    loop {
        let r = f();
        if r >= 0 {
            return Ok(r);
        }
        let e = errno();
        if e != EINTR {
            return Err(e);
        }
    }
}

fn sys_open(dir: i32, name: &[u8], flags: i32, mode: u32) -> Result<Fd, i32> {
    let c = c_path(name)?;
    // SAFETY: libc `openat` of a NUL-terminated path.
    let fd = retry(|| unsafe { openat(dir, c.as_slice().as_ptr(), flags, mode) } as isize)?;
    Ok(Fd(i32::try_from(fd).map_err(|_| EBADF)?))
}

/// A `struct stat`, room for every platform's.
struct Stat([u64; 24]);

const _: () = assert!(os::STAT_SIZE <= size_of::<Stat>());
const _: () = assert!(os::MTIME_AT + 16 <= os::STAT_SIZE && os::SIZE_AT + 8 <= os::STAT_SIZE);

impl Stat {
    fn mode(&self) -> u32 {
        let p = self.0.as_ptr().cast::<u8>().wrapping_add(os::MODE_AT);
        // SAFETY: `MODE_AT` plus the field's width is inside the buffer.
        unsafe {
            if os::MODE_WIDE {
                p.cast::<u32>().read_unaligned()
            } else {
                u32::from(p.cast::<u16>().read_unaligned())
            }
        }
    }

    fn word(&self, at: usize) -> i64 {
        let p = self.0.as_ptr().cast::<u8>().wrapping_add(at);
        // SAFETY: `at` plus 8 is inside the buffer.
        unsafe { p.cast::<i64>().read_unaligned() }
    }

    fn is_dir(&self) -> bool {
        self.mode() & S_IFMT == S_IFDIR
    }
}

fn sys_fstat(fd: i32) -> Result<Stat, i32> {
    let mut st = Stat([0; 24]);
    // SAFETY: room for a `struct stat`.
    retry(|| unsafe { fstat(fd, st.0.as_mut_ptr().cast()) } as isize)?;
    Ok(st)
}

fn sys_statat(dir: i32, name: &[u8], follow: bool) -> Result<Stat, i32> {
    let c = c_path(name)?;
    let flags = if follow { 0 } else { AT_SYMLINK_NOFOLLOW };
    let mut st = Stat([0; 24]);
    // SAFETY: room for a `struct stat`; a NUL-terminated path.
    retry(
        || unsafe { fstatat(dir, c.as_slice().as_ptr(), st.0.as_mut_ptr().cast(), flags) } as isize,
    )?;
    Ok(st)
}

fn sys_unlink(dir: i32, name: &[u8], flags: i32) -> Result<(), i32> {
    let c = c_path(name)?;
    // SAFETY: a NUL-terminated path.
    retry(|| unsafe { unlinkat(dir, c.as_slice().as_ptr(), flags) } as isize).map(|_| ())
}

fn sys_rename(fd: i32, from: &[u8], td: i32, to: &[u8]) -> Result<(), i32> {
    let (a, b) = (c_path(from)?, c_path(to)?);
    // SAFETY: NUL-terminated paths.
    retry(|| unsafe { renameat(fd, a.as_slice().as_ptr(), td, b.as_slice().as_ptr()) } as isize)
        .map(|_| ())
}

fn sys_link(fd: i32, from: &[u8], td: i32, to: &[u8]) -> Result<(), i32> {
    let (a, b) = (c_path(from)?, c_path(to)?);
    // SAFETY: NUL-terminated paths.
    retry(|| unsafe { linkat(fd, a.as_slice().as_ptr(), td, b.as_slice().as_ptr(), 0) } as isize)
        .map(|_| ())
}

// ---- faults ----

/// An operation's failure: its outcome and the variant's field.
pub(crate) struct Fault {
    pub(crate) kind: i32,
    pub(crate) field: Bytes,
}

fn not_found(shown: &[u8]) -> Fault {
    Fault {
        kind: NOT_FOUND,
        field: Bytes::of(shown),
    }
}

fn denied(shown: &[u8]) -> Fault {
    Fault {
        kind: DENIED,
        field: Bytes::of(shown),
    }
}

fn exists(shown: &[u8]) -> Fault {
    Fault {
        kind: EXISTS,
        field: Bytes::of(shown),
    }
}

fn failed(why: &[u8]) -> Fault {
    Fault {
        kind: FAILED,
        field: Bytes::of(why),
    }
}

/// Appends `n` in decimal.
fn push_num(b: &mut Bytes, n: u64) {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    let mut n = n;
    loop {
        at -= 1;
        if let Some(d) = digits.get_mut(at) {
            *d = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 || at == 0 {
            break;
        }
    }
    b.extend(digits.get(at..).unwrap_or_default());
}

/// The `fs.Error` of host error `e` on the path written `shown` (decision
/// AR-29): fixed texts, never `strerror`, so both modes print the same.
pub(crate) fn fault(e: i32, shown: &[u8]) -> Fault {
    match e {
        ENOENT | ENOTDIR => not_found(shown),
        EACCES | EPERM | EROFS | EINVAL | EBUSY => denied(shown),
        EEXIST => exists(shown),
        EISDIR => failed(b"is a directory"),
        e if e == ELOOP => failed(b"too many links"),
        e => {
            let mut b = Bytes::of(b"host error ");
            if e < 0 {
                b.push(b'-');
            }
            push_num(&mut b, u64::from(e.unsigned_abs()));
            Fault {
                kind: FAILED,
                field: b,
            }
        }
    }
}

/// The `fs.Error` of a failed link, which publishes an add: one the file
/// system cannot make is `Failed`, where `EPERM` is `Denied` elsewhere
/// (NC-3).
fn link_fault(e: i32, shown: &[u8]) -> Fault {
    if [EPERM, os::ENOTSUP, os::EOPNOTSUPP].contains(&e) {
        return failed(b"hard links are not supported");
    }
    fault(e, shown)
}

// ---- places and paths ----

/// The segments of `p`: `/`, empty and `.` dropped, `..` kept.
fn segments(p: &[u8]) -> impl Iterator<Item = &[u8]> {
    p.split(|c| *c == b'/')
        .filter(|s| !s.is_empty() && *s != b".")
}

fn base_name(p: &[u8]) -> &[u8] {
    let mut end = p.len();
    while end > 0 && p.get(end - 1) == Some(&b'/') {
        end -= 1;
    }
    let t = p.get(..end).unwrap_or_default();
    match t.iter().rposition(|c| *c == b'/') {
        Some(i) => t.get(i + 1..).unwrap_or_default(),
        None => t,
    }
}

/// A view made under the real `Io`, encoded as its parts: the world path
/// as written, then each nested `dir`'s path, a layer each, every part a
/// little-endian `u32` length and its bytes. Never empty.
pub(crate) fn place_under(place: Option<&[u8]>, p: &[u8]) -> Bytes {
    let mut b = Bytes::of(place.unwrap_or_default());
    b.extend(&u32::try_from(p.len()).unwrap_or(u32::MAX).to_le_bytes());
    b.extend(p);
    b
}

/// The parts of an encoded place.
fn parts(place: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = place;
    core::iter::from_fn(move || {
        let (n, tail) = rest.split_first_chunk::<4>()?;
        let n = u32::from_le_bytes(*n) as usize;
        let part = tail.get(..n).unwrap_or(tail);
        rest = tail.get(n..).unwrap_or_default();
        Some(part)
    })
}

/// The name `stat` gives a view's root: its last segment as written.
fn root_name(place: &[u8]) -> &[u8] {
    let mut world = &b""[..];
    let mut last: Option<&[u8]> = None;
    for (k, part) in parts(place).enumerate() {
        if k == 0 {
            world = part;
        } else if let Some(s) = segments(part).last() {
            last = Some(s);
        }
    }
    let last = last.unwrap_or_else(|| base_name(world));
    if last == b".." { b"" } else { last }
}

/// What a real `Fs` sees: the world (`place` `None`) or a view, and
/// whether a write may only add (NC-1).
#[derive(Clone, Copy)]
pub(crate) struct Lens<'a> {
    pub(crate) place: Option<&'a [u8]>,
    pub(crate) add_only: bool,
}

/// A directory an operation acts in: the current one, or one opened.
enum Dir {
    Cwd,
    Fd(Fd),
}

impl Dir {
    fn raw(&self) -> i32 {
        match self {
            Dir::Cwd => AT_FDCWD,
            Dir::Fd(f) => f.raw(),
        }
    }
}

/// Where a path leads.
enum Spot {
    /// The view's root, a directory.
    Root(Fd),
    /// Name `name` in `dir`. `root`: it is the view's root, which is not
    /// a directory or is missing. `follows`: the host follows a final link
    /// (the world); a view's walk has already followed it.
    Leaf {
        dir: Dir,
        name: Bytes,
        root: bool,
        follows: bool,
    },
}

impl Spot {
    fn is_root(&self) -> bool {
        matches!(self, Spot::Root(_) | Spot::Leaf { root: true, .. })
    }
}

fn dir_flags() -> i32 {
    O_RDONLY | os::O_DIRECTORY | os::O_NOFOLLOW | os::O_CLOEXEC
}

/// The segments a walk has yet to take, as one path from `at`.
struct Rest {
    buf: Bytes,
    at: usize,
}

impl Rest {
    fn of(p: &[u8]) -> Rest {
        Rest {
            buf: Bytes::of(p),
            at: 0,
        }
    }

    /// The next segment's bounds and where the rest starts after it.
    fn peek(&self) -> Option<(usize, usize)> {
        let b = self.buf.as_slice();
        let mut i = self.at;
        loop {
            while b.get(i) == Some(&b'/') {
                i += 1;
            }
            if i >= b.len() {
                return None;
            }
            let end = b
                .get(i..)
                .and_then(|t| t.iter().position(|c| *c == b'/'))
                .map_or(b.len(), |n| i + n);
            if b.get(i..end) != Some(b".") {
                return Some((i, end));
            }
            i = end;
        }
    }

    fn next(&mut self) -> Option<Bytes> {
        let (s, e) = self.peek()?;
        self.at = e;
        Some(Bytes::of(self.buf.as_slice().get(s..e).unwrap_or_default()))
    }

    fn is_empty(&self) -> bool {
        self.peek().is_none()
    }

    /// Puts `target`'s segments in front of the rest.
    fn splice(&mut self, target: &[u8]) {
        let mut b = Bytes::of(target);
        b.push(b'/');
        b.extend(self.buf.as_slice().get(self.at..).unwrap_or_default());
        self.buf = b;
        self.at = 0;
    }
}

/// The directories a walk has entered, each with its name, closed when
/// dropped.
struct Stack {
    items: Raw<(i32, usize, usize)>,
    names: Bytes,
}

impl Stack {
    fn new() -> Stack {
        Stack {
            items: Raw::new(),
            names: Bytes::new(),
        }
    }

    fn len(&self) -> usize {
        self.items.len()
    }

    fn push(&mut self, fd: Fd, name: &[u8]) {
        let at = self.names.len();
        self.names.extend(name);
        self.items.push((fd.into_raw(), at, name.len()));
    }

    fn top(&self) -> Result<i32, Fault> {
        self.items
            .as_slice()
            .last()
            .map(|t| t.0)
            .ok_or_else(|| failed(b"walk"))
    }

    /// The top directory and its name, which the caller now owns.
    fn take(&mut self) -> Result<(Fd, Bytes), Fault> {
        let (fd, at, n) = self.items.pop().ok_or_else(|| failed(b"walk"))?;
        let name = Bytes::of(self.names.as_slice().get(at..at + n).unwrap_or_default());
        self.names.truncate(at);
        Ok((Fd(fd), name))
    }
}

impl Drop for Stack {
    fn drop(&mut self) {
        for (fd, _, _) in self.items.as_slice() {
            // SAFETY: libc `close` of a descriptor the stack owns.
            unsafe { close(*fd) };
        }
    }
}

/// Where `p` leads under `lens`, a final link followed when `follow`.
fn resolve(lens: Lens<'_>, p: &[u8], follow: bool) -> Result<Spot, Fault> {
    match lens.place {
        None => Ok(Spot::Leaf {
            dir: Dir::Cwd,
            name: Bytes::of(if p.is_empty() { b"." } else { p }),
            root: false,
            follows: follow,
        }),
        Some(place) => walk(place, p, follow, &mut None),
    }
}

/// The walk of a view (design 846): every layer's segments, then `p`'s.
/// `named` gets the last name of `p` as walked when a final link is
/// followed, the name `stat` gives.
fn walk(place: &[u8], p: &[u8], follow: bool, named: &mut Option<Bytes>) -> Result<Spot, Fault> {
    let mut ps = parts(place);
    let world = match ps.next() {
        Some(w) if !w.is_empty() => w,
        _ => b".",
    };
    let layers = parts(place).count().saturating_sub(1);
    let base = match sys_open(
        AT_FDCWD,
        world,
        O_RDONLY | os::O_DIRECTORY | os::O_CLOEXEC,
        0,
    ) {
        Ok(fd) => fd,
        Err(ENOENT | ENOTDIR) if layers == 0 => {
            return not_a_dir_root(Dir::Cwd, Bytes::of(world), true, p);
        }
        Err(e) => return Err(fault(e, p)),
    };
    let mut stack = Stack::new();
    stack.push(base, b"");
    let mut links = 0usize;
    for (k, layer) in ps.enumerate() {
        let floor = stack.len();
        let mut todo = Rest::of(layer);
        while let Some(seg) = todo.next() {
            if seg.as_slice() == b".." {
                pop(&mut stack, floor, p)?;
                continue;
            }
            let last = todo.is_empty() && k + 1 == layers;
            match step(&mut stack, seg.as_slice(), &mut todo, &mut links, p)? {
                None => {}
                Some(e) if last && matches!(e, ENOENT | ENOTDIR) => {
                    let (fd, _) = stack.take()?;
                    return not_a_dir_root(Dir::Fd(fd), seg, false, p);
                }
                Some(e) => return Err(fault(e, p)),
            }
        }
    }
    let floor = stack.len();
    let mut todo = Rest::of(p);
    while let Some(seg) = todo.next() {
        if seg.as_slice() == b".." {
            pop(&mut stack, floor, p)?;
            continue;
        }
        if todo.is_empty() {
            let top = stack.top()?;
            if follow && let Some(target) = link(top, seg.as_slice())? {
                named.get_or_insert(seg);
                splice(&mut todo, target.as_slice(), &mut links, p)?;
                continue;
            }
            let (fd, _) = stack.take()?;
            return Ok(Spot::Leaf {
                dir: Dir::Fd(fd),
                name: seg,
                root: false,
                follows: false,
            });
        }
        if let Some(e) = step(&mut stack, seg.as_slice(), &mut todo, &mut links, p)? {
            return Err(fault(e, p));
        }
    }
    if stack.len() == floor {
        let (fd, _) = stack.take()?;
        return Ok(Spot::Root(fd));
    }
    let (_, name) = stack.take()?;
    let (fd, _) = stack.take()?;
    Ok(Spot::Leaf {
        dir: Dir::Fd(fd),
        name,
        root: false,
        follows: false,
    })
}

/// The spot of `p` in a view whose root, `name` in `dir`, is not a
/// directory or is missing: the root itself when `p` names it (SM-17's
/// rules), `Denied` when it climbs above it, else `NotFound`.
fn not_a_dir_root(dir: Dir, name: Bytes, follows: bool, p: &[u8]) -> Result<Spot, Fault> {
    let mut depth = 0usize;
    for s in segments(p) {
        if s == b".." {
            depth = depth.checked_sub(1).ok_or_else(|| denied(p))?;
        } else {
            depth += 1;
        }
    }
    if depth > 0 {
        return Err(not_found(p));
    }
    Ok(Spot::Leaf {
        dir,
        name,
        root: true,
        follows,
    })
}

/// Pops the top directory: `Denied` below `floor`.
fn pop(stack: &mut Stack, floor: usize, p: &[u8]) -> Result<(), Fault> {
    if stack.len() <= floor {
        return Err(denied(p));
    }
    stack.take().map(|_| ())
}

/// Enters directory `seg` of the top one, or splices the link `seg` is in
/// front of `todo`: `Some(errno)` when the component is not there, or not
/// a directory.
fn step(
    stack: &mut Stack,
    seg: &[u8],
    todo: &mut Rest,
    links: &mut usize,
    p: &[u8],
) -> Result<Option<i32>, Fault> {
    let top = stack.top()?;
    match sys_open(top, seg, dir_flags(), 0) {
        Ok(fd) => {
            stack.push(fd, seg);
            Ok(None)
        }
        Err(e) if e == ELOOP || e == ENOTDIR => match link(top, seg)? {
            Some(target) => {
                splice(todo, target.as_slice(), links, p)?;
                Ok(None)
            }
            None => Ok(Some(e)),
        },
        Err(ENOENT) => Ok(Some(ENOENT)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The target of link `name` in `dir`, `None` when it is no link.
fn link(dir: i32, name: &[u8]) -> Result<Option<Bytes>, Fault> {
    let Ok(c) = c_path(name) else {
        return Ok(None);
    };
    let mut cap = 1024usize;
    loop {
        let mut buf = Bytes::new();
        buf.reserve(cap);
        // SAFETY: room for `cap` bytes; a NUL-terminated path.
        let n = unsafe { readlinkat(dir, c.as_slice().as_ptr(), buf.ptr, cap) };
        let Ok(n) = usize::try_from(n) else {
            return Ok(None);
        };
        if n < cap {
            buf.len = n;
            if core::str::from_utf8(buf.as_slice()).is_err() {
                return Err(failed(b"not UTF-8 text"));
            }
            return Ok(Some(buf));
        }
        cap = cap.saturating_mul(2);
    }
}

/// Puts a relative link target's segments in front of `todo`: an absolute
/// one is `Denied`, more than [`MAX_LINKS`] is `Failed`.
fn splice(todo: &mut Rest, target: &[u8], links: &mut usize, p: &[u8]) -> Result<(), Fault> {
    *links += 1;
    if *links > MAX_LINKS {
        return Err(failed(b"too many links"));
    }
    if target.first() == Some(&b'/') {
        return Err(denied(p));
    }
    todo.splice(target);
    Ok(())
}

// ---- operations ----

/// A file's or directory's entry (AR-32): `modified` in nanoseconds since
/// 1970, the epoch of the real `Clock.now`.
pub(crate) struct Info {
    pub(crate) name: Bytes,
    pub(crate) size: i64,
    pub(crate) is_dir: bool,
    pub(crate) modified: i64,
}

fn info(name: &[u8], st: &Stat) -> Info {
    let is_dir = st.is_dir();
    let secs = st.word(os::MTIME_AT);
    let nanos = st.word(os::MTIME_AT + 8);
    Info {
        name: Bytes::of(name),
        size: if is_dir {
            0
        } else {
            st.word(os::SIZE_AT).max(0)
        },
        is_dir,
        modified: secs.saturating_mul(1_000_000_000).saturating_add(nanos),
    }
}

fn open_any(dir: &Dir, name: &[u8], follows: bool, p: &[u8]) -> Result<Fd, Fault> {
    let mut flags = O_RDONLY | os::O_CLOEXEC;
    if !follows {
        flags |= os::O_NOFOLLOW;
    }
    sys_open(dir.raw(), name, flags, 0).map_err(|e| fault(e, p))
}

/// `Fs.open`: a descriptor of the file `p` names; `is a directory` for a
/// directory, at the call (ST-13).
pub(crate) fn open(lens: Lens<'_>, p: &[u8]) -> Result<Fd, Fault> {
    match resolve(lens, p, true)? {
        Spot::Root(_) => Err(failed(b"is a directory")),
        Spot::Leaf {
            dir, name, follows, ..
        } => {
            let fd = open_any(&dir, name.as_slice(), follows, p)?;
            if sys_fstat(fd.raw()).map_err(|e| fault(e, p))?.is_dir() {
                return Err(failed(b"is a directory"));
            }
            Ok(fd)
        }
    }
}

/// `Fs.read_string` and `Fs.read_bytes`: the file's bytes.
pub(crate) fn read_all(lens: Lens<'_>, p: &[u8]) -> Result<Bytes, Fault> {
    let fd = open(lens, p)?;
    let mut out = Bytes::new();
    loop {
        out.reserve(1 << 16);
        let room = out.cap - out.len;
        // SAFETY: room for `room` bytes past the length.
        let got = retry(|| unsafe { read(fd.raw(), out.ptr.add(out.len), room) })
            .map_err(|e| fault(e, p))?;
        if got == 0 {
            return Ok(out);
        }
        out.len += got.unsigned_abs();
    }
}

/// One `read` of up to `max` bytes; empty at the end.
pub(crate) fn read_some(fd: i32, max: usize) -> Result<Bytes, i32> {
    let n = max.clamp(1, 1 << 20);
    let mut b = Bytes::new();
    b.reserve(n);
    // SAFETY: room for `n` bytes.
    let got = retry(|| unsafe { read(fd, b.ptr, n) })?;
    b.len = got.unsigned_abs();
    Ok(b)
}

/// `Fs.stat`: a final link followed.
pub(crate) fn stat(lens: Lens<'_>, p: &[u8]) -> Result<Info, Fault> {
    let mut named = None;
    let spot = match lens.place {
        Some(place) => walk(place, p, true, &mut named)?,
        None => resolve(lens, p, true)?,
    };
    let named = named.as_ref().map(Bytes::as_slice);
    match spot {
        Spot::Root(fd) => {
            let st = sys_fstat(fd.raw()).map_err(|e| fault(e, p))?;
            let name = named.or_else(|| lens.place.map(root_name));
            Ok(info(name.unwrap_or_default(), &st))
        }
        Spot::Leaf {
            dir,
            name,
            follows,
            root,
        } => {
            let st = sys_statat(dir.raw(), name.as_slice(), follows).map_err(|e| fault(e, p))?;
            let shown = match (root, lens.place) {
                (true, Some(pl)) => root_name(pl),
                _ => named.unwrap_or_else(|| base_name(name.as_slice())),
            };
            Ok(info(shown, &st))
        }
    }
}

/// The prefix of this process's temporary names, which `list` hides
/// (ST-2).
fn temp_prefix() -> Bytes {
    let mut b = Bytes::of(b".agl-");
    // SAFETY: libc `getpid`.
    push_num(&mut b, u64::from(unsafe { getpid() }.unsigned_abs()));
    b.push(b'-');
    b
}

/// A directory's entries: their names, one after another, and each
/// entry's name bounds, size, kind and modification time, in name order.
pub(crate) struct Listing {
    pub(crate) names: Bytes,
    pub(crate) items: Raw<Item>,
}

#[derive(Clone, Copy)]
pub(crate) struct Item {
    pub(crate) at: usize,
    pub(crate) len: usize,
    pub(crate) size: i64,
    pub(crate) is_dir: bool,
    pub(crate) modified: i64,
}

impl Listing {
    pub(crate) fn name(&self, it: &Item) -> &[u8] {
        self.names
            .as_slice()
            .get(it.at..it.at + it.len)
            .unwrap_or_default()
    }
}

/// A `DIR *`, closed (with its descriptor) when dropped.
struct DirStream(*mut u8);

impl Drop for DirStream {
    fn drop(&mut self) {
        // SAFETY: libc `closedir` of the stream `fdopendir` gave.
        unsafe { closedir(self.0) };
    }
}

/// `Fs.list`: the entries in name order, each a link's own (AR-32).
pub(crate) fn list(lens: Lens<'_>, p: &[u8]) -> Result<Listing, Fault> {
    let fd = match resolve(lens, p, true)? {
        Spot::Root(fd) => fd,
        Spot::Leaf {
            dir, name, follows, ..
        } => {
            let fd = open_any(&dir, name.as_slice(), follows, p)?;
            if !sys_fstat(fd.raw()).map_err(|e| fault(e, p))?.is_dir() {
                return Err(failed(b"not a directory"));
            }
            fd
        }
    };
    let raw = fd.raw();
    // SAFETY: libc `fdopendir`, which owns the descriptor once it succeeds.
    let d = unsafe { fdopendir(raw) };
    if d.is_null() {
        return Err(fault(errno(), p));
    }
    let _ = fd.into_raw();
    let d = DirStream(d);
    let hidden = temp_prefix();
    let mut out = Listing {
        names: Bytes::new(),
        items: Raw::new(),
    };
    loop {
        // SAFETY: libc's thread-local slot; `readdir` sets it on an error
        // only.
        unsafe { *errno_at() = 0 };
        // SAFETY: the open stream.
        let e = unsafe { readdir(d.0) };
        if e.is_null() {
            match errno() {
                0 => break,
                err => return Err(fault(err, p)),
            }
        }
        // SAFETY: a `struct dirent` whose `d_name` is NUL-terminated.
        let name = unsafe {
            let at = e.add(os::NAME_AT);
            let mut n = 0usize;
            while *at.add(n) != 0 {
                n += 1;
            }
            core::slice::from_raw_parts(at, n)
        };
        if core::str::from_utf8(name).is_err() {
            return Err(failed(b"not UTF-8 text"));
        }
        if name == b"." || name == b".." || name.starts_with(hidden.as_slice()) {
            continue;
        }
        let st = match sys_statat(raw, name, false) {
            Ok(st) => st,
            // Gone since it was listed.
            Err(ENOENT) => continue,
            Err(e) => return Err(fault(e, p)),
        };
        let i = info(b"", &st);
        out.items.push(Item {
            at: out.names.len(),
            len: name.len(),
            size: i.size,
            is_dir: i.is_dir,
            modified: i.modified,
        });
        out.names.extend(name);
    }
    drop(d);
    let names = out.names.as_slice();
    let key = |it: &Item| names.get(it.at..it.at + it.len).unwrap_or_default();
    let mut items = core::mem::replace(&mut out.items, Raw::new());
    items
        .as_mut_slice()
        .sort_unstable_by(|a, b| key(a).cmp(key(b)));
    out.items = items;
    Ok(out)
}

/// A file written to a temporary name beside where it goes (AR-30):
/// [`Staged::publish`] puts it in place; dropped first, it is unlinked.
pub(crate) struct Staged {
    dir: Fd,
    /// Empty once it is gone.
    tmp: Bytes,
    leaf: Bytes,
    file: Option<Fd>,
    /// Whether it may only be added, never replace what is there.
    add_only: bool,
}

impl Staged {
    /// Appends `data` to the staged file.
    pub(crate) fn write(&mut self, data: &[u8]) -> Result<(), i32> {
        let Some(f) = &self.file else {
            return Err(EBADF);
        };
        let mut rest = data;
        while !rest.is_empty() {
            // SAFETY: `rest` is a live slice.
            match retry(|| unsafe { write(f.raw(), rest.as_ptr(), rest.len()) })? {
                0 => return Err(EIO),
                n => rest = rest.get(n.unsigned_abs()..).unwrap_or_default(),
            }
        }
        Ok(())
    }

    /// Puts the file in place, written `shown`: the publishing step, which
    /// the worker runs. A rename replaces what is there. An add links the
    /// file to its name, which fails with `Exists` when the name is taken,
    /// and the drop then removes the temporary name; an add whose
    /// temporary name stays has still succeeded (NC-3).
    pub(crate) fn publish(mut self, shown: &[u8]) -> Result<(), Fault> {
        self.file = None;
        let (d, tmp, leaf) = (self.dir.raw(), self.tmp.as_slice(), self.leaf.as_slice());
        if self.add_only {
            return sys_link(d, tmp, d, leaf).map_err(|e| link_fault(e, shown));
        }
        sys_rename(d, tmp, d, leaf).map_err(|e| fault(e, shown))?;
        self.tmp = Bytes::new();
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        self.file = None;
        if !self.tmp.is_empty() {
            let _ = sys_unlink(self.dir.raw(), self.tmp.as_slice(), 0);
        }
    }
}

static TEMPS: AtomicU64 = AtomicU64::new(0);

/// The directory and name a world write to `p` goes to, a final link
/// followed as the host would when `follow`.
fn world_target(p: &[u8], follow: bool) -> Result<(Fd, Bytes), Fault> {
    let mut path = Bytes::of(if p.is_empty() { b"." } else { p });
    for _ in 0..=MAX_LINKS {
        let s = path.as_slice();
        let mut end = s.len();
        while end > 0 && s.get(end - 1) == Some(&b'/') {
            end -= 1;
        }
        let trimmed = if end == 0 {
            &b"/"[..]
        } else {
            s.get(..end).unwrap_or_default()
        };
        let (parent, leaf) = match trimmed.iter().rposition(|c| *c == b'/') {
            Some(0) => (&b"/"[..], trimmed.get(1..).unwrap_or_default()),
            Some(i) => (
                trimmed.get(..i).unwrap_or_default(),
                trimmed.get(i + 1..).unwrap_or_default(),
            ),
            None => (&b"."[..], trimmed),
        };
        let dir = sys_open(
            AT_FDCWD,
            parent,
            O_RDONLY | os::O_DIRECTORY | os::O_CLOEXEC,
            0,
        )
        .map_err(|e| fault(e, p))?;
        let leaf = if leaf.is_empty() { &b"."[..] } else { leaf };
        if !follow {
            return Ok((dir, Bytes::of(leaf)));
        }
        match link(dir.raw(), leaf)? {
            Some(t) if t.as_slice().first() == Some(&b'/') => path = t,
            Some(t) => {
                let mut b = Bytes::of(parent);
                b.push(b'/');
                b.extend(t.as_slice());
                path = b;
            }
            None => return Ok((dir, Bytes::of(leaf))),
        }
    }
    Err(failed(b"too many links"))
}

/// Whether world path `p` names a directory by ending in `/`.
fn names_dir(lens: Lens<'_>, p: &[u8]) -> bool {
    lens.place.is_none() && p.last() == Some(&b'/')
}

/// The directory and name a write to `p` goes to, a link there followed,
/// checked as the simulated `creatable` does.
fn write_target(lens: Lens<'_>, p: &[u8]) -> Result<(Fd, Bytes), Fault> {
    if at_root(lens, p) || names_dir(lens, p) {
        return Err(failed(b"is a directory"));
    }
    let (dir, leaf) = match resolve(lens, p, true)? {
        s if s.is_root() => return Err(failed(b"is a directory")),
        Spot::Leaf {
            dir: Dir::Cwd,
            name,
            ..
        } => world_target(name.as_slice(), true)?,
        Spot::Leaf {
            dir: Dir::Fd(fd),
            name,
            ..
        } => (fd, name),
        Spot::Root(_) => return Err(failed(b"is a directory")),
    };
    match sys_statat(dir.raw(), leaf.as_slice(), false) {
        Ok(st) if st.is_dir() => Err(failed(b"is a directory")),
        Ok(_) | Err(ENOENT) => Ok((dir, leaf)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The directory and name an add of `p` goes to, in NC-1's order: above
/// the view's root is `Denied`; the root, and a path where anything is, a
/// link whatever it points at included, is `Exists`; then the checks of a
/// write.
fn add_target(lens: Lens<'_>, p: &[u8]) -> Result<(Fd, Bytes), Fault> {
    let spot = resolve(lens, p, false);
    let above = matches!(&spot, Err(f) if f.kind == DENIED);
    if at_root(lens, p) && !above {
        return Err(exists(p));
    }
    let (dir, leaf) = match spot? {
        s if s.is_root() => return Err(exists(p)),
        Spot::Leaf {
            dir: Dir::Cwd,
            name,
            ..
        } => world_target(name.as_slice(), false)?,
        Spot::Leaf {
            dir: Dir::Fd(fd),
            name,
            ..
        } => (fd, name),
        Spot::Root(_) => return Err(exists(p)),
    };
    match sys_statat(dir.raw(), leaf.as_slice(), false) {
        Ok(_) => Err(exists(p)),
        Err(ENOENT) if names_dir(lens, p) => Err(failed(b"is a directory")),
        Err(ENOENT) => Ok((dir, leaf)),
        Err(e) => Err(fault(e, p)),
    }
}

/// The first half of a whole-file write or of `create` (AR-30): the
/// checks, then `data` written to a temporary file beside the target,
/// which nothing sees until it is published.
pub(crate) fn stage(lens: Lens<'_>, p: &[u8], data: &[u8]) -> Result<Staged, Fault> {
    let (dir, leaf) = if lens.add_only {
        add_target(lens, p)?
    } else {
        write_target(lens, p)?
    };
    let mut tmp = temp_prefix();
    push_num(&mut tmp, TEMPS.fetch_add(1, Ordering::Relaxed));
    let flags = O_WRONLY | os::O_CREAT | os::O_EXCL | os::O_NOFOLLOW | os::O_CLOEXEC;
    let file = sys_open(dir.raw(), tmp.as_slice(), flags, 0o666).map_err(|e| fault(e, p))?;
    let mut s = Staged {
        dir,
        tmp,
        leaf,
        file: Some(file),
        add_only: lens.add_only,
    };
    s.write(data).map_err(|e| fault(e, p))?;
    Ok(s)
}

/// `Fs.make_dir`: one level.
pub(crate) fn make_dir(lens: Lens<'_>, p: &[u8]) -> Result<(), Fault> {
    if at_root(lens, p) {
        return Err(exists(p));
    }
    match resolve(lens, p, false)? {
        s if s.is_root() => Err(exists(p)),
        Spot::Leaf { dir, name, .. } => {
            let c = c_path(name.as_slice()).map_err(|e| fault(e, p))?;
            // SAFETY: a NUL-terminated path.
            retry(|| unsafe { mkdirat(dir.raw(), c.as_slice().as_ptr(), 0o777) } as isize)
                .map(|_| ())
                .map_err(|e| fault(e, p))
        }
        Spot::Root(_) => Err(exists(p)),
    }
}

/// `Fs.remove`: a file, a link or an empty directory.
pub(crate) fn remove(lens: Lens<'_>, p: &[u8]) -> Result<(), Fault> {
    if at_root(lens, p) {
        return Err(denied(p));
    }
    match resolve(lens, p, false)? {
        s if s.is_root() => Err(denied(p)),
        Spot::Leaf { dir, name, .. } => {
            let st = sys_statat(dir.raw(), name.as_slice(), false).map_err(|e| fault(e, p))?;
            if st.is_dir() {
                sys_unlink(dir.raw(), name.as_slice(), AT_REMOVEDIR).map_err(|e| match e {
                    EEXIST => failed(b"directory not empty"),
                    e if e == ENOTEMPTY => failed(b"directory not empty"),
                    e => fault(e, p),
                })
            } else {
                sys_unlink(dir.raw(), name.as_slice(), 0).map_err(|e| fault(e, p))
            }
        }
        Spot::Root(_) => Err(denied(p)),
    }
}

/// `p` as SM-9 normalises it, for the checks the simulated `Fs` makes on
/// the canonical path before any lookup: `.` and empty segments dropped,
/// `..` resolved against the segments before it, the segments' byte ranges
/// in `p`, and whether it starts at the host's `/` (in a view a leading
/// `/` is the view's root). `None` when a `..` climbs above where `p`
/// starts, which only the walk can judge.
fn lexical(lens: Lens<'_>, p: &[u8]) -> Option<(bool, Raw<(usize, usize)>)> {
    let mut segs = Raw::new();
    let mut at = 0usize;
    for s in p.split(|c| *c == b'/') {
        let start = at;
        at += s.len() + 1;
        match s {
            b"" | b"." => {}
            b".." => {
                segs.pop()?;
            }
            _ => segs.push((start, start + s.len())),
        }
    }
    Some((lens.place.is_none() && p.first() == Some(&b'/'), segs))
}

/// Whether `p` names the root of what `lens` sees, `.` in the world: every
/// write's root rule (SM-17) holds there whatever is on the host.
fn at_root(lens: Lens<'_>, p: &[u8]) -> bool {
    matches!(lexical(lens, p), Some((false, segs)) if segs.is_empty())
}

/// Whether `to` is lexically inside `from`'s subtree, below it.
fn lexically_under(lens: Lens<'_>, from: &[u8], to: &[u8]) -> bool {
    let (Some((fa, f)), Some((ta, t))) = (lexical(lens, from), lexical(lens, to)) else {
        return false;
    };
    let same = |a: &(usize, usize), b: &(usize, usize)| from.get(a.0..a.1) == to.get(b.0..b.1);
    fa == ta
        && t.len() > f.len()
        && f.as_slice()
            .iter()
            .zip(t.as_slice())
            .all(|(a, b)| same(a, b))
}

/// `Fs.rename`, checked in the simulated `Fs`'s order (design 846): the
/// root and own-subtree rules on the paths as written, before `from` is
/// looked up.
pub(crate) fn rename(lens: Lens<'_>, from: &[u8], to: &[u8]) -> Result<(), Fault> {
    if at_root(lens, from) || at_root(lens, to) || lexically_under(lens, from, to) {
        return Err(denied(to));
    }
    let src = resolve(lens, from, false)?;
    let dst = match resolve(lens, to, false) {
        Ok(s) => Ok(s),
        Err(f) if f.kind == NOT_FOUND => Err(f),
        Err(f) => return Err(f),
    };
    if src.is_root() || dst.as_ref().is_ok_and(Spot::is_root) {
        return Err(denied(to));
    }
    let Spot::Leaf {
        dir: sdir,
        name: sname,
        ..
    } = src
    else {
        return Err(denied(to));
    };
    let from_st = sys_statat(sdir.raw(), sname.as_slice(), false).map_err(|e| fault(e, from))?;
    let Spot::Leaf {
        dir: ddir,
        name: dname,
        ..
    } = dst?
    else {
        return Err(denied(to));
    };
    match sys_statat(ddir.raw(), dname.as_slice(), false) {
        Ok(st) if st.is_dir() || from_st.is_dir() => return Err(exists(to)),
        Ok(_) | Err(ENOENT) => {}
        Err(e) => return Err(fault(e, to)),
    }
    sys_rename(sdir.raw(), sname.as_slice(), ddir.raw(), dname.as_slice()).map_err(|e| fault(e, to))
}

// ---- helper jobs (design 844) ----

/// A [`Lens`] and a path in it, copied for a job, which owns what it
/// reads.
pub(crate) struct At {
    place: Option<Bytes>,
    add_only: bool,
    path: Bytes,
}

impl At {
    pub(crate) fn of(lens: Lens<'_>, path: &[u8]) -> At {
        At {
            place: lens.place.map(Bytes::of),
            add_only: lens.add_only,
            path: Bytes::of(path),
        }
    }

    fn lens(&self) -> Lens<'_> {
        Lens {
            place: self.place.as_ref().map(Bytes::as_slice),
            add_only: self.add_only,
        }
    }

    fn path(&self) -> &[u8] {
        self.path.as_slice()
    }
}

/// What a helper job does, on what it owns.
pub(crate) enum Work {
    Read { at: At },
    Stat { at: At },
    List { at: At },
    Open { at: At },
    Stage { at: At, data: Bytes },
    Fill { fd: Fd, max: usize },
    Drain { staged: Staged, data: Bytes },
}

/// What a helper job hands back.
pub(crate) enum Done {
    Bytes(Result<Bytes, Fault>),
    Info(Result<Info, Fault>),
    List(Result<Listing, Fault>),
    Fd(Result<Fd, Fault>),
    Staged(Result<Staged, Fault>),
    Fill(Fd, Result<Bytes, i32>),
    Drain(Staged, Result<(), i32>),
}

/// A helper job's record: the work moved in, the result handed back.
pub(crate) struct Job {
    work: Option<Work>,
    done: Option<Done>,
}

impl Work {
    fn run(self) -> Done {
        match self {
            Work::Read { at } => Done::Bytes(read_all(at.lens(), at.path())),
            Work::Stat { at } => Done::Info(stat(at.lens(), at.path())),
            Work::List { at } => Done::List(list(at.lens(), at.path())),
            Work::Open { at } => Done::Fd(open(at.lens(), at.path())),
            Work::Stage { at, data } => Done::Staged(stage(at.lens(), at.path(), data.as_slice())),
            Work::Fill { fd, max } => {
                let r = read_some(fd.raw(), max);
                Done::Fill(fd, r)
            }
            Work::Drain { mut staged, data } => {
                let r = staged.write(data.as_slice());
                Done::Drain(staged, r)
            }
        }
    }
}

/// A new job record holding `work`, in a libc block.
pub(crate) fn job(work: Work) -> *mut Job {
    let j = raw_alloc(size_of::<Job>()).cast::<Job>();
    if j.is_null() {
        crate::sys::out_of_memory();
    }
    // SAFETY: a fresh block the size of a `Job`.
    unsafe {
        j.write(Job {
            work: Some(work),
            done: None,
        });
    }
    j
}

/// A helper thread's run of job record `p`.
pub(crate) extern "C" fn run_job(p: *mut u8) {
    let j = p.cast::<Job>();
    // SAFETY: the record `job` made, this thread's alone while it runs.
    unsafe {
        if let Some(w) = (*j).work.take() {
            (*j).done = Some(w.run());
        }
    }
}

/// Job record `p`, handed back: what it gave, the record freed.
pub(crate) fn finish_job(p: *mut u8) -> Option<Done> {
    let j = p.cast::<Job>();
    // SAFETY: a record `job` made, handed back by its thread.
    let job = unsafe { j.read() };
    raw_free(p);
    job.done
}

/// Drops job record `p` and all it holds: its descriptors closed, its
/// staged file unlinked (an abandoned job's, design 846).
pub(crate) extern "C" fn drop_job(p: *mut u8) {
    drop(finish_job(p));
}

#[cfg(not(test))]
pub(crate) mod entry;

#[cfg(test)]
mod tests;
