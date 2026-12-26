//! The runtime a program `agl build` compiles links (DOC-SPEC 15,
//! "Runtime"; design 707): the process entry, output, strings, boxes, the
//! shadow stack of call sites and the trap and `Err` reports, each written
//! as `agl run` writes it (AR-2, AR-17).
//!
//! `no_std`, C ABI, every symbol `agl_rt_*`. It reaches the OS through libc
//! `write`, `malloc`, `exit`, `signal`, pthreads and, for the real `Io`'s
//! capabilities (`cap`), `getenv`, `clock_gettime` and `nanosleep`
//! (BK-2), and for its `Rand`, `arc4random_buf` (macOS) or `getrandom`
//! (AR-25). The emitted module
//! supplies `agl_program_main`, the location table `agl_locs`, the call
//! limit `agl_calls_limit`, `main`'s stack size `agl_stack_bytes`, the
//! heap limit tasks are charged against `agl_heap_bytes` (TK-13a), and
//! which `Io` `main` gets: `agl_simulated`, `agl_seed` and
//! `agl_trace_path` (design 715).
//! A counted object is freed when its last owner goes (`count`, design
//! 714); `agl_release_globals`, emitted too, releases what the module's
//! constants hold once `main` returns.

#![cfg_attr(not(test), no_std)]
// reason: the entry points are called only by emitted code, which passes
// live pointers; `unsafe extern "C" fn` would say nothing more to it.
#![allow(clippy::not_unsafe_ptr_arg_deref)]
// reason: unit tests build without the entry points, which use the state.
#![cfg_attr(test, allow(dead_code, unused_imports))]
#![cfg_attr(agl_sanitize_thread, feature(sanitize))]

use core::sync::atomic::{AtomicI64, AtomicPtr, AtomicUsize, Ordering};

// Those marked `sanitize(thread = "off")` keep the worker's own records,
// which every task touches by design (design 940).
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod arch;
mod cap;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod chan;
mod count;
mod deque;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod fiber;
mod float;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod grow;
mod hash;
mod host_fs;
// reason: some of it only `agl-interp` calls.
#[allow(dead_code)]
mod http1;
mod json;
mod list;
mod lru;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod net;
mod pattern;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod poll;
// reason: a build with a sanitizer leaves the pool out.
#[cfg_attr(any(agl_sanitize, agl_sanitize_thread), allow(dead_code))]
mod pool;
mod positions;
mod proc;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod races;
mod rand;
mod real_http;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod sched;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod sim;
mod slots;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod stdin;
mod stream;
mod table;
mod testing;
mod text;
mod time;
mod trace;
mod tree;
mod unwind;
#[cfg(not(test))]
mod view;
#[cfg_attr(agl_sanitize_thread, sanitize(thread = "off"))]
mod wake;

/// Whether `main` runs under the simulated `Io` (design 715): the virtual
/// clock, no environment, Linux on X64, the stream seeded with
/// [`seed`], and the trace written at exit.
#[cfg(not(test))]
pub(crate) fn simulated() -> bool {
    // SAFETY: an emitted constant.
    unsafe { agl_simulated != 0 }
}

#[cfg(test)]
pub(crate) fn simulated() -> bool {
    false
}

/// Whether `main` is a compiled test's (design 866 part 2): a simulated
/// world that keeps its prints and log lines for `std.testing` (BK-104).
#[cfg(not(test))]
pub(crate) fn testing() -> bool {
    // SAFETY: an emitted constant.
    unsafe { agl_simulated == 2 }
}

#[cfg(test)]
pub(crate) fn testing() -> bool {
    false
}

/// The seed of the scheduler's stream: the simulated `Io`'s; 0 for the real
/// one, under which only a `select` draws (BK-111).
#[cfg(not(test))]
pub(crate) fn seed() -> u64 {
    // SAFETY: an emitted constant.
    unsafe { agl_seed }.cast_unsigned()
}

/// A string value: `len` bytes of UTF-8 at `ptr + off` (DOC-SPEC 15).
#[repr(C)]
pub struct Str {
    pub ptr: *const u8,
    pub off: i64,
    pub len: i64,
}

#[cfg(not(test))]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, n: usize) -> isize;
    fn malloc(n: usize) -> *mut u8;
    fn realloc(p: *mut u8, n: usize) -> *mut u8;
    fn exit(code: i32) -> !;
    fn _exit(code: i32) -> !;
    fn signal(sig: i32, handler: usize) -> usize;
    fn sigaction(sig: i32, act: *const SigAction, old: *mut SigAction) -> i32;
    fn sigaltstack(ss: *const StackT, old: *mut StackT) -> i32;
    #[cfg(target_os = "macos")]
    fn __error() -> *mut i32;
    #[cfg(not(target_os = "macos"))]
    fn __errno_location() -> *mut i32;
    fn pthread_attr_init(attr: *mut u8) -> i32;
    fn pthread_attr_setstacksize(attr: *mut u8, size: usize) -> i32;
    fn pthread_create(
        thread: *mut usize,
        attr: *const u8,
        start: extern "C" fn(*mut u8) -> *mut u8,
        arg: *mut u8,
    ) -> i32;
    fn pthread_join(thread: usize, out: *mut *mut u8) -> i32;
    fn free(p: *mut u8);
    #[cfg(target_os = "macos")]
    fn malloc_size(p: *const u8) -> usize;
    #[cfg(not(target_os = "macos"))]
    fn malloc_usable_size(p: *mut u8) -> usize;
    fn getenv(name: *const u8) -> *const u8;
    fn creat(path: *const u8, mode: u32) -> i32;
    fn close(fd: i32) -> i32;
    fn agl_program_main() -> i32;
    fn agl_release_globals();
    static agl_locs: [*const u8; 0];
    static agl_calls_limit: i64;
    static agl_stack_bytes: i64;
    static agl_heap_bytes: i64;
    static agl_simulated: u8;
    static agl_seed: i64;
    static agl_trace_path: *const u8;
}

/// `struct sigaction` with a plain handler (macOS).
#[cfg(target_os = "macos")]
#[repr(C)]
struct SigAction {
    handler: usize,
    mask: u32,
    flags: i32,
}

/// `struct sigaction` with a plain handler (glibc, 64-bit).
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct SigAction {
    handler: usize,
    mask: [u64; 16],
    flags: i32,
    restorer: usize,
}

/// `stack_t` (macOS).
#[cfg(target_os = "macos")]
#[repr(C)]
struct StackT {
    sp: *mut u8,
    size: usize,
    flags: i32,
}

/// `stack_t` (Linux).
#[cfg(not(target_os = "macos"))]
#[repr(C)]
struct StackT {
    sp: *mut u8,
    flags: i32,
    size: usize,
}

#[cfg(target_os = "macos")]
mod os {
    pub const SA_ONSTACK: i32 = 0x0001;
    pub const SIGBUS: i32 = 10;
    pub const EAGAIN: i32 = 35;
}

#[cfg(not(target_os = "macos"))]
mod os {
    pub const SA_ONSTACK: i32 = 0x0800_0000;
    pub const SIGBUS: i32 = 7;
    pub const EAGAIN: i32 = 11;
}

const SIGSEGV: i32 = 11;
const EINTR: i32 = 4;

/// The running task's shadow stack: one location index per open frame,
/// `main`'s first. It grows on demand, up to the `calls` limit.
///
/// Emitted code reads and writes this layout itself, as an AGL call opens
/// and closes its frame (`agl-llvm`'s `FRAMES`): keep the two in step.
#[repr(C)]
pub struct Frames {
    stack: AtomicPtr<i32>,
    /// How many entries `stack` holds.
    cap: AtomicUsize,
    /// How many frames are open.
    depth: AtomicUsize,
}

#[cfg_attr(not(test), unsafe(export_name = "agl_rt_frames"))]
static FRAMES: Frames = Frames {
    stack: AtomicPtr::new(core::ptr::null_mut()),
    cap: AtomicUsize::new(0),
    depth: AtomicUsize::new(0),
};
/// How many of the running task's frames lie under the constant's
/// initializer it runs, 0 outside one: the `calls` limit counts from here.
static BASE: AtomicUsize = AtomicUsize::new(0);
/// The running task's trap report (BK-33): `REPORT_LEN` bytes of a
/// `REPORT_CAP`-byte block, written to stderr only when `main` ends.
static REPORT: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static REPORT_LEN: AtomicUsize = AtomicUsize::new(0);
static REPORT_CAP: AtomicUsize = AtomicUsize::new(0);
/// The running task's trap as data, beside its report: a [`TrapData`]
/// block, or null. `isolate` builds its `Trap` from it (design 734).
static TRAP: AtomicPtr<TrapData> = AtomicPtr::new(core::ptr::null_mut());
static ARGC: AtomicI64 = AtomicI64::new(0);
/// The process's `argv`, for [`list::agl_rt_args`].
static ARGV: AtomicPtr<*const u8> = AtomicPtr::new(core::ptr::null_mut());
static STATUS: AtomicI64 = AtomicI64::new(0);

/// Decimal text of `v` into `buf`, from its end; the start index.
fn decimal(mut v: u64, neg: bool, buf: &mut [u8; 24]) -> usize {
    let mut at = buf.len();
    loop {
        at -= 1;
        if let Some(b) = buf.get_mut(at) {
            *b = b'0' + (v % 10) as u8;
        }
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if neg {
        at -= 1;
        if let Some(b) = buf.get_mut(at) {
            *b = b'-';
        }
    }
    at
}

/// Whether `bytes` is UTF-8 (AR-9 refuses an argument that is not).
fn utf8(bytes: &[u8]) -> bool {
    core::str::from_utf8(bytes).is_ok()
}

#[cfg(not(test))]
mod sys {
    use super::*;

    /// The calling thread's `errno`.
    pub(super) fn errno() -> i32 {
        // SAFETY: libc's thread-local `errno` location.
        unsafe {
            #[cfg(target_os = "macos")]
            let p = __error();
            #[cfg(not(target_os = "macos"))]
            let p = __errno_location();
            *p
        }
    }

    /// Writes all of `b` to `fd`, again after an interrupted or blocked
    /// write; false when the descriptor fails.
    pub(super) fn put(fd: i32, b: &[u8]) -> bool {
        let mut rest = b;
        while !rest.is_empty() {
            // SAFETY: `rest` is a live slice of `rest.len()` bytes.
            let n = unsafe { write(fd, rest.as_ptr(), rest.len()) };
            let Ok(n) = usize::try_from(n) else {
                let e = errno();
                if e == EINTR || e == os::EAGAIN {
                    continue;
                }
                return false;
            };
            if n == 0 {
                return false;
            }
            rest = rest.get(n..).unwrap_or_default();
        }
        true
    }

    pub(super) fn err(b: &[u8]) {
        put(2, b);
    }

    /// Exits with `code`, writing the trace first under the simulated
    /// `Io` (design 715).
    pub(super) fn die(code: i32) -> ! {
        if simulated() {
            // SAFETY: an emitted constant.
            crate::trace::write(unsafe { agl_trace_path });
        }
        races::exits();
        // SAFETY: libc `exit`; no unwinding (IMP-29).
        unsafe { exit(code) }
    }

    /// The bytes of `s`: the one way to read a `Str`, so that a build with
    /// either sanitizer checks a read of them all.
    pub(super) fn bytes<'a>(s: *const Str) -> &'a [u8] {
        // SAFETY: the emitted code passes a live `Str`, whose buffer its
        // caller holds an owner of while the bytes are read.
        unsafe {
            let s = &*s;
            if s.ptr.is_null() || s.len <= 0 {
                return &[];
            }
            let (p, len) = (s.ptr.offset(s.off as isize), s.len as usize);
            fiber::check(p, len);
            races::reads(p, len);
            core::slice::from_raw_parts(p, len)
        }
    }

    /// The NUL-terminated bytes at `p`.
    pub(super) fn cstr<'a>(p: *const u8) -> &'a [u8] {
        if p.is_null() {
            return &[];
        }
        // SAFETY: the emitted code passes NUL-terminated constants.
        unsafe { core::ffi::CStr::from_ptr(p.cast()).to_bytes() }
    }

    /// The text of location `site`, `file:line:col`; empty for no site.
    pub(super) fn loc<'a>(site: i32) -> &'a [u8] {
        let Some(i) = super::loc_index(site) else {
            return &[];
        };
        // SAFETY: the emitted table holds a pointer for every index the
        // emitted code passes.
        unsafe {
            let table = agl_locs.as_ptr();
            cstr(*table.add(i))
        }
    }

    // The three below are the worker's for the thread sanitizer: a block
    // starts with no history, and what is a use after a free is told by
    // `races::freed`.
    pub(super) fn alloc(n: usize) -> *mut u8 {
        let _mine = races::mine();
        // SAFETY: libc `malloc`.
        let p = unsafe { malloc(n.max(1)) };
        if p.is_null() {
            out_of_memory();
        }
        p
    }

    /// Stops the program as a failed allocation does.
    pub(super) fn out_of_memory() -> ! {
        err(b"agl: out of memory\n");
        die(101);
    }

    /// Returns block `p`, from [`alloc`] or [`grow_raw`], to libc.
    pub(super) fn free_raw(p: *mut u8) {
        let _mine = races::mine();
        // SAFETY: libc `free` of a block `malloc` or `realloc` returned.
        unsafe { free(p) }
    }

    /// The bytes libc holds for block `p`, from [`alloc`] or [`grow_raw`].
    pub(super) fn block_size(p: *mut u8) -> usize {
        // SAFETY: libc's size query of a block `malloc` or `realloc` returned.
        #[cfg(target_os = "macos")]
        let n = unsafe { malloc_size(p) };
        // SAFETY: as above.
        #[cfg(not(target_os = "macos"))]
        let n = unsafe { malloc_usable_size(p) };
        n
    }

    /// Block `p` of `_old` bytes (null for none) grown to `n` bytes.
    pub(super) fn grow_raw(p: *mut u8, _old: usize, n: usize) -> *mut u8 {
        let _mine = races::mine();
        // SAFETY: libc `realloc` of null or a block it returned.
        let q = unsafe { realloc(p, n.max(1)) };
        if q.is_null() {
            out_of_memory();
        }
        q
    }

    /// A retain or release found a count at or below zero: an object
    /// released once too often (design 714, checked mode).
    pub(super) fn count_error() -> ! {
        err(b"agl: count error\n");
        die(3);
    }

    /// Writes the string of `len` bytes at `ptr`, the bytes of a string
    /// buffer, to `out`, a slot the emitted code passes.
    pub(super) fn put_str(out: *mut Str, ptr: *const u8, len: usize) {
        // SAFETY: the emitted code passes a slot sized for a `Str`.
        unsafe {
            out.write(Str {
                ptr,
                off: 0,
                len: len as i64,
            });
        }
    }
}

#[cfg(not(test))]
use count::text_buf;

/// The unit tests' allocator: libc's, freed only under the sanitizer,
/// counting per thread the blocks made and the blocks still held, so a
/// test can catch a leak or a double free.
#[cfg(test)]
mod sys {
    use core::cell::Cell;

    std::thread_local! {
        static MADE: Cell<usize> = const { Cell::new(0) };
        static LIVE: Cell<isize> = const { Cell::new(0) };
    }

    /// The blocks this thread has made, and those it still holds.
    pub(crate) fn counts() -> (usize, isize) {
        (MADE.with(Cell::get), LIVE.with(Cell::get))
    }

    // reason: as in `poll.rs`.
    #[allow(suspicious_runtime_symbol_definitions)]
    unsafe extern "C" {
        fn malloc(n: usize) -> *mut u8;
        #[cfg(agl_sanitize)]
        fn free(p: *mut u8);
    }

    pub(super) fn alloc(n: usize) -> *mut u8 {
        // SAFETY: libc `malloc`.
        let p = unsafe { malloc(n.max(1)) };
        if p.is_null() {
            out_of_memory();
        }
        MADE.with(|c| c.set(c.get() + 1));
        LIVE.with(|c| c.set(c.get() + 1));
        p
    }

    pub(super) fn out_of_memory() -> ! {
        panic!("agl: out of memory")
    }

    /// The block [`free_raw`] last had, for the tests that free.
    pub(super) static LAST_FREED: core::sync::atomic::AtomicPtr<u8> =
        core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());

    /// Notes the block. Only the sanitizer's build frees it: elsewhere the
    /// tests must not reuse memory, which its quarantine sees to.
    pub(super) fn free_raw(p: *mut u8) {
        LAST_FREED.store(p, core::sync::atomic::Ordering::Relaxed);
        gone(p);
    }

    /// Block `p` is held no more.
    fn gone(p: *mut u8) {
        LIVE.with(|c| c.set(c.get() - 1));
        #[cfg(not(agl_sanitize))]
        let _ = p;
        // SAFETY: a block `malloc` returned, freed once.
        #[cfg(agl_sanitize)]
        unsafe {
            free(p);
        }
    }

    pub(super) fn block_size(_: *mut u8) -> usize {
        16
    }

    pub(super) fn grow_raw(p: *mut u8, old: usize, n: usize) -> *mut u8 {
        let q = alloc(n);
        if !p.is_null() {
            // SAFETY: `p` holds `old` bytes and `q` at least as many.
            unsafe { core::ptr::copy_nonoverlapping(p, q, old.min(n)) };
            gone(p);
        }
        q
    }

    pub(super) fn count_error() -> ! {
        panic!("agl: count error")
    }

    /// The bytes of `s`.
    pub(super) fn bytes<'a>(s: *const super::Str) -> &'a [u8] {
        // SAFETY: the tests pass a live `Str`.
        unsafe {
            let s = &*s;
            if s.ptr.is_null() || s.len <= 0 {
                return &[];
            }
            let (p, len) = (s.ptr.offset(s.off as isize), s.len as usize);
            crate::fiber::check(p, len);
            core::slice::from_raw_parts(p, len)
        }
    }

    pub(super) fn put_str(out: *mut super::Str, ptr: *const u8, len: usize) {
        // SAFETY: the tests pass a slot sized for a `Str`.
        unsafe {
            out.write(super::Str {
                ptr,
                off: 0,
                len: len as i64,
            });
        }
    }
}

#[cfg(not(test))]
use sys::*;

/// `io.console.print`: the line and a newline on fd 1, unbuffered. A
/// closed standard output stops the program as `agl run` does (AR-10).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_print(s: *const Str) {
    // A test's world keeps its prints (BK-104).
    if testing() {
        sim::script::entry::keep_printed(bytes(s));
        return;
    }
    if !put(1, bytes(s)) || !put(1, b"\n") {
        err(b"agl: standard output closed\n");
        die(2);
    }
}

/// The string `a` then `b`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_concat(out: *mut Str, a: *const Str, b: *const Str) {
    let (a, b) = (bytes(a), bytes(b));
    let n = a.len() + b.len();
    let p = text_buf(n);
    // SAFETY: `p` holds `n` bytes; `a` and `b` do not overlap it.
    unsafe {
        core::ptr::copy_nonoverlapping(a.as_ptr(), p, a.len());
        core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(a.len()), b.len());
    }
    put_str(out, p, n);
}

/// `Show` of an integer: decimal, `-` first when negative; `unsigned`
/// reads `v` as a `UInt64`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_show_int(out: *mut Str, v: i64, unsigned: i32) {
    let mut buf = [0u8; 24];
    let at = if unsigned != 0 {
        decimal(v as u64, false, &mut buf)
    } else {
        decimal(v.unsigned_abs(), v < 0, &mut buf)
    };
    str_of(out, buf.get(at..).unwrap_or_default());
}

/// `Show` of a `Duration` of `ns` nanoseconds or, when `debug` is set,
/// its `string.debug` text (decision SM-5).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_show_duration(out: *mut Str, ns: i64, debug: i32) {
    let mut buf = [0u8; 48];
    let n = duration_text(ns, debug != 0, &mut buf);
    str_of(out, buf.get(..n).unwrap_or_default());
}

/// `agl-interp`'s `show_duration` (`5ms`: the largest unit that divides
/// `ns`, `0s` for zero) or, `debug`, its `debug_duration` (`time.ms(5)`,
/// `time.ns(0)` for zero), written to `buf`; the length.
fn duration_text(ns: i64, debug: bool, buf: &mut [u8; 48]) -> usize {
    const UNITS: [(i64, &[u8], &[u8]); 6] = [
        (3_600_000_000_000, b"h", b"hours"),
        (60_000_000_000, b"m", b"minutes"),
        (1_000_000_000, b"s", b"seconds"),
        (1_000_000, b"ms", b"ms"),
        (1_000, b"us", b"us"),
        (1, b"ns", b"ns"),
    ];
    let (size, unit, call) = UNITS
        .iter()
        .find(|(size, ..)| ns != 0 && ns % size == 0)
        .copied()
        .unwrap_or((1, b"s", b"ns"));
    let n = ns / size;
    let mut digits = [0u8; 24];
    let at = decimal(n.unsigned_abs(), n < 0, &mut digits);
    let digits = digits.get(at..).unwrap_or_default();
    let parts: [&[u8]; 5] = if debug {
        [b"time.", call, b"(", digits, b")"]
    } else {
        [digits, unit, b"", b"", b""]
    };
    let mut len = 0;
    for part in parts {
        for &b in part {
            if let Some(slot) = buf.get_mut(len) {
                *slot = b;
                len += 1;
            }
        }
    }
    len
}

/// Writes a new string holding a copy of `text` to `out`.
#[cfg(not(test))]
fn str_of(out: *mut Str, text: &[u8]) {
    let p = text_buf(text.len());
    // SAFETY: `p` holds `text.len()` bytes.
    unsafe { core::ptr::copy_nonoverlapping(text.as_ptr(), p, text.len()) };
    put_str(out, p, text.len());
}

/// `Show` of a `Float`, or of a `Float32` when `is32` is set.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_show_float(out: *mut Str, v: f64, is32: i32) {
    let mut b = float::Buf::new();
    float::float_text(v, is32 != 0, &mut b);
    str_of(out, b.as_bytes());
}

/// `string.debug` of a `Float`, or of a `Float32` when `is32` is set.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_debug_float(out: *mut Str, v: f64, is32: i32) {
    let mut b = float::Buf::new();
    float::float_debug(v, is32 != 0, &mut b);
    str_of(out, b.as_bytes());
}

/// `Float.parse(s)`: true with the value at `out`, or false.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_parse_float(s: *const Str, out: *mut f64) -> bool {
    let Some(v) = float::float_parse(bytes(s)) else {
        return false;
    };
    // SAFETY: the emitted code passes a slot for a `double`.
    unsafe { out.write(v) };
    true
}

/// `Int.parse(s)`: true with the value at `out`, or false.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_parse_int(s: *const Str, out: *mut i64) -> bool {
    let Some(v) = float::int_parse(bytes(s)) else {
        return false;
    };
    // SAFETY: the emitted code passes a slot for an `i64`.
    unsafe { out.write(v) };
    true
}

/// `s` with each scalar recased by `case`.
#[cfg(not(test))]
fn recased<I: Iterator<Item = char>>(out: *mut Str, s: *const Str, case: fn(char) -> I) {
    let text = core::str::from_utf8(bytes(s)).unwrap_or_default();
    let mut n = 0;
    float::recase(text, case, &mut |b| n += b.len());
    let p = text_buf(n);
    let mut at = 0;
    float::recase(text, case, &mut |b| {
        // SAFETY: the first pass counted `n` bytes; `p` holds them.
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(at), b.len()) };
        at += b.len();
    });
    put_str(out, p, n);
}

/// `String.upper`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_upper(out: *mut Str, s: *const Str) {
    recased(out, s, char::to_uppercase);
}

/// `String.lower`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_str_lower(out: *mut Str, s: *const Str) {
    recased(out, s, char::to_lowercase);
}

/// `args.len()`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_args_len() -> i64 {
    ARGC.load(Ordering::Relaxed)
}

/// A counted object of `n` bytes, a box or an environment; the caller
/// writes its count.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_alloc(n: i64) -> *mut u8 {
    count::new_obj(n.max(0) as usize)
}

/// Opens a frame called from location `site`; past the `calls` limit it
/// reports a `StackOverflow` trap at `site`, as `agl run` does, opens no
/// frame and returns true: the caller raises.
///
/// An AGL call opens its frame inline (`agl-llvm`'s `FRAMES`) and comes
/// here only when there is no room. The calls the emitter does not inline
/// come here for each frame. One test finds both rare cases: `cap` is never
/// past the `calls` limit over [`BASE`] ([`stack_cap`], [`calls_back`]).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_push(site: i32) -> bool {
    let depth = FRAMES.depth.load(Ordering::Relaxed);
    if depth >= FRAMES.cap.load(Ordering::Relaxed) {
        return push_full(depth, site);
    }
    // SAFETY: the stack holds `cap > depth` entries.
    unsafe { *FRAMES.stack.load(Ordering::Relaxed).add(depth) = site };
    FRAMES.depth.store(depth + 1, Ordering::Relaxed);
    false
}

/// [`agl_rt_push`] with no room at `depth`: the trap at the `calls`
/// limit, else a larger stack and the frame.
#[cfg(not(test))]
#[cold]
#[inline(never)]
fn push_full(depth: usize, site: i32) -> bool {
    // SAFETY: a constant the emitted module defines.
    let limit = unsafe { agl_calls_limit }.max(1) as usize;
    let most = limit.saturating_add(BASE.load(Ordering::Relaxed));
    if depth >= most {
        let mut buf = [0u8; 24];
        let at = decimal(limit as u64, false, &mut buf);
        let mut msg = [0u8; 64];
        let parts: [&[u8]; 3] = [
            b"more than ",
            buf.get(at..).unwrap_or_default(),
            b" calls deep",
        ];
        let mut n = 0;
        for p in parts {
            for &b in p {
                if let Some(slot) = msg.get_mut(n) {
                    *slot = b;
                    n += 1;
                }
            }
        }
        trap_with(b"StackOverflow", msg.get(..n).unwrap_or_default(), site);
        return true;
    }
    grow(depth, most);
    // SAFETY: `grow` left room for more than `depth` entries.
    unsafe { *FRAMES.stack.load(Ordering::Relaxed).add(depth) = site };
    FRAMES.depth.store(depth + 1, Ordering::Relaxed);
    false
}

/// Doubles the shadow stack, to at most `limit` entries; `depth < limit`.
/// No memory for it ends the process with `agl: out of memory`.
#[cfg(not(test))]
fn grow(depth: usize, limit: usize) {
    let cap = stack_cap(FRAMES.cap.load(Ordering::Relaxed), depth, limit);
    let p = cap
        .checked_mul(core::mem::size_of::<i32>())
        // SAFETY: `stack` is null or a block `malloc`/`realloc` returned.
        .map(|bytes| unsafe { realloc(FRAMES.stack.load(Ordering::Relaxed).cast(), bytes) })
        .unwrap_or(core::ptr::null_mut());
    if p.is_null() {
        err(b"agl: out of memory\n");
        die(101);
    }
    FRAMES.stack.store(p.cast(), Ordering::Relaxed);
    FRAMES.cap.store(cap, Ordering::Relaxed);
}

/// The next shadow-stack size from `cap`: double, at least 1024, at most
/// `limit`, and past `depth`.
fn stack_cap(cap: usize, depth: usize, limit: usize) -> usize {
    cap.saturating_mul(2)
        .max(1024)
        .min(limit)
        .max(depth.saturating_add(1))
}

/// What the first reader of a constant had, kept while the initializer runs.
#[cfg(not(test))]
pub struct Reader {
    seed: u64,
    base: usize,
}

/// A constant's initializer begins, with the seed of constants and a fresh
/// count of calls (BK-132). Gives what the reader had, for
/// [`agl_rt_const_close`]: one value, since each that the emitted reader
/// keeps over the initializer can cost it a register save on every read.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_const_open() -> *mut Reader {
    let p = alloc(core::mem::size_of::<Reader>()).cast::<Reader>();
    // SAFETY: a fresh block of a `Reader`'s size.
    unsafe {
        p.write(Reader {
            seed: table::seed_const(),
            base: calls_fresh(),
        });
    }
    p
}

/// The initializer returned or trapped: the reader has back what `was` holds.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_const_close(was: *mut Reader) {
    // SAFETY: the block `agl_rt_const_open` gave, freed once; and a constant
    // the emitted module defines.
    let (was, limit) = unsafe {
        let r = was.read();
        free(was.cast());
        (r, agl_calls_limit.max(1) as usize)
    };
    calls_back(was.base, limit);
    table::seed_back(was.seed);
}

/// Calls count from zero, as in an initializer under `agl run`, on top of the
/// frames open, which a trap's trace still shows. Gives the base that was.
fn calls_fresh() -> usize {
    BASE.swap(FRAMES.depth.load(Ordering::Relaxed), Ordering::Relaxed)
}

/// Closes the frames opened since [`calls_fresh`]; calls count from `base`
/// again, under `limit`. The stack may have grown past what `base` allows:
/// `cap` comes down to it, so that a call past the limit still finds no
/// room. The block keeps its size until it next grows.
fn calls_back(base: usize, limit: usize) {
    let depth = BASE.swap(base, Ordering::Relaxed);
    FRAMES.depth.store(depth, Ordering::Relaxed);
    let cap = FRAMES.cap.load(Ordering::Relaxed);
    FRAMES
        .cap
        .store(cap.min(base.saturating_add(limit)), Ordering::Relaxed);
}

/// Closes the innermost frame.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_pop() {
    let depth = FRAMES.depth.load(Ordering::Relaxed);
    FRAMES
        .depth
        .store(depth.saturating_sub(1), Ordering::Relaxed);
}

/// The running task's shadow-stack depth, which a catch point other than
/// a task's entry restores after a trap unwound frames that never popped.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_depth() -> i64 {
    FRAMES.depth.load(Ordering::Relaxed) as i64
}

/// Restores a depth [`agl_rt_depth`] gave.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_set_depth(depth: i64) {
    FRAMES
        .depth
        .store(usize::try_from(depth).unwrap_or(0), Ordering::Relaxed);
}

/// The per-task runtime state the scheduler swaps at a switch: the
/// shadow stack (BK-6), the call depth (D-80) and where it counts from
/// (BK-132), the pending-trap flag (BK-27) and the trap report (BK-33).
#[derive(Clone, Copy)]
pub(crate) struct Regs {
    stack: *mut i32,
    cap: usize,
    depth: usize,
    base: usize,
    pending: bool,
    report: *mut u8,
    report_len: usize,
    report_cap: usize,
    trap: *mut TrapData,
}

impl Regs {
    /// A task that has not run: no frames, no report.
    pub(crate) const EMPTY: Regs = Regs {
        stack: core::ptr::null_mut(),
        cap: 0,
        depth: 0,
        base: 0,
        pending: false,
        report: core::ptr::null_mut(),
        report_len: 0,
        report_cap: 0,
        trap: core::ptr::null_mut(),
    };

    /// The running task's state.
    pub(crate) fn save() -> Regs {
        Regs {
            stack: FRAMES.stack.load(Ordering::Relaxed),
            cap: FRAMES.cap.load(Ordering::Relaxed),
            depth: FRAMES.depth.load(Ordering::Relaxed),
            base: BASE.load(Ordering::Relaxed),
            pending: unwind::pending(),
            report: REPORT.load(Ordering::Relaxed),
            report_len: REPORT_LEN.load(Ordering::Relaxed),
            report_cap: REPORT_CAP.load(Ordering::Relaxed),
            trap: TRAP.load(Ordering::Relaxed),
        }
    }

    /// Makes this the running task's state.
    pub(crate) fn load(&self) {
        FRAMES.stack.store(self.stack, Ordering::Relaxed);
        FRAMES.cap.store(self.cap, Ordering::Relaxed);
        FRAMES.depth.store(self.depth, Ordering::Relaxed);
        BASE.store(self.base, Ordering::Relaxed);
        unwind::put_pending(self.pending);
        REPORT.store(self.report, Ordering::Relaxed);
        REPORT_LEN.store(self.report_len, Ordering::Relaxed);
        REPORT_CAP.store(self.report_cap, Ordering::Relaxed);
        TRAP.store(self.trap, Ordering::Relaxed);
    }

    /// Frees the shadow stack of a task that has ended, keeping its
    /// report.
    #[cfg(not(test))]
    pub(crate) fn drop_stack(&mut self) {
        // SAFETY: null or a block `realloc` returned, freed once.
        unsafe { free(self.stack.cast()) };
        self.stack = core::ptr::null_mut();
        self.cap = 0;
        self.depth = 0;
        self.base = 0;
    }

    /// Frees the report, which nothing will raise.
    #[cfg(not(test))]
    pub(crate) fn drop_report(&mut self) {
        // SAFETY: null or a block `realloc` returned, freed once.
        unsafe { free(self.report) };
        self.report = core::ptr::null_mut();
        self.report_len = 0;
        self.report_cap = 0;
        // SAFETY: null or a block `alloc` returned, freed once.
        unsafe { free(self.trap.cast()) };
        self.trap = core::ptr::null_mut();
    }

    /// Moves this report to the running task, whose own report (there is
    /// none while it runs code that can raise) is dropped: a re-raise of a
    /// task's trap (TK-6, TK-7) writes nothing of its own.
    #[cfg(not(test))]
    pub(crate) fn move_report(&mut self) {
        let mut mine = Regs::save();
        mine.drop_report();
        mine.report = self.report;
        mine.report_len = self.report_len;
        mine.report_cap = self.report_cap;
        mine.trap = self.trap;
        mine.load();
        self.report = core::ptr::null_mut();
        self.report_len = 0;
        self.report_cap = 0;
        self.trap = core::ptr::null_mut();
    }
}

/// A trap held as data (design 734), never parsed back from the printed
/// report, in one block: this header, `depth` entries, then text. A trap
/// raised here has the shadow stack's `depth` sites, then its kind's and
/// its message's bytes. One `Trap.raise` raised again (`again`) has the
/// lengths, each a `usize`, of its `depth` trace lines, then the bytes of
/// its kind, message, location and trace lines.
#[repr(C)]
pub(crate) struct TrapData {
    site: i32,
    again: bool,
    depth: usize,
    kind_len: usize,
    msg_len: usize,
    location_len: usize,
}

/// The running task's trap, read from its [`TrapData`] in either form. Its
/// text lasts until the report is dropped.
#[cfg(not(test))]
struct Held<'a> {
    kind: &'a [u8],
    msg: &'a [u8],
    place: HeldPlace<'a>,
}

#[cfg(not(test))]
enum HeldPlace<'a> {
    /// Its site, and the sites of the frames open, outermost first.
    Sites(i32, &'a [i32]),
    /// Its location, the lengths of its trace lines and their bytes.
    Text(&'a [u8], &'a [usize], *const u8),
}

#[cfg(not(test))]
impl<'a> Held<'a> {
    fn read() -> Held<'a> {
        let t = TRAP.load(Ordering::Relaxed);
        if t.is_null() {
            sched::run::internal(b"a caught trap with no report");
        }
        // SAFETY: a block `hold_trap` or `agl_rt_trap_again` wrote, whose
        // entries and text follow the header in the form `again` names.
        unsafe {
            let d = &*t;
            let entries = t.cast::<u8>().add(core::mem::size_of::<TrapData>());
            let each = if d.again {
                core::mem::size_of::<usize>()
            } else {
                core::mem::size_of::<i32>()
            };
            let kind = entries.add(d.depth * each);
            let msg = kind.add(d.kind_len);
            let place = if d.again {
                let location = msg.add(d.msg_len);
                HeldPlace::Text(
                    core::slice::from_raw_parts(location, d.location_len),
                    core::slice::from_raw_parts(entries.cast::<usize>(), d.depth),
                    location.add(d.location_len),
                )
            } else {
                HeldPlace::Sites(
                    d.site,
                    core::slice::from_raw_parts(entries.cast::<i32>(), d.depth),
                )
            };
            Held {
                kind: core::slice::from_raw_parts(kind, d.kind_len),
                msg: core::slice::from_raw_parts(msg, d.msg_len),
                place,
            }
        }
    }

    /// Its location's text.
    fn location(&self) -> &'a [u8] {
        match &self.place {
            HeldPlace::Sites(site, _) => loc(*site),
            HeldPlace::Text(location, ..) => location,
        }
    }

    /// How many lines its trace has.
    fn trace_len(&self) -> usize {
        match &self.place {
            HeldPlace::Sites(_, stack) => stack.len() + 1,
            HeldPlace::Text(_, lens, _) => lens.len(),
        }
    }

    /// Calls `f` with each line of its trace, innermost first.
    fn trace(&self, mut f: impl FnMut(&[u8])) {
        match &self.place {
            HeldPlace::Sites(site, stack) => {
                f(loc(*site));
                stack.iter().rev().for_each(|s| f(loc(*s)));
            }
            HeldPlace::Text(_, lens, text) => {
                let mut at = 0;
                for &n in *lens {
                    // SAFETY: the lines' bytes follow one another.
                    f(unsafe { core::slice::from_raw_parts(text.add(at), n) });
                    at += n;
                }
            }
        }
    }
}

/// Keeps the running task's trap as data, replacing any held.
#[cfg(not(test))]
fn hold_trap(kind: &[u8], msg: &[u8], site: i32) {
    let depth = FRAMES.depth.load(Ordering::Relaxed);
    let stack = FRAMES.stack.load(Ordering::Relaxed);
    let head = core::mem::size_of::<TrapData>();
    let sites = depth.saturating_mul(4);
    let p = alloc(
        head.saturating_add(sites)
            .saturating_add(kind.len())
            .saturating_add(msg.len()),
    );
    // SAFETY: a fresh block holding the header, the sites and the bytes;
    // entries below `depth` of the shadow stack were written.
    unsafe {
        p.cast::<TrapData>().write(TrapData {
            site,
            again: false,
            depth,
            kind_len: kind.len(),
            msg_len: msg.len(),
            location_len: 0,
        });
        if depth > 0 {
            core::ptr::copy_nonoverlapping(stack.cast::<u8>(), p.add(head), sites);
        }
        let k = p.add(head + sites);
        core::ptr::copy_nonoverlapping(kind.as_ptr(), k, kind.len());
        core::ptr::copy_nonoverlapping(msg.as_ptr(), k.add(kind.len()), msg.len());
        free(TRAP.swap(p.cast(), Ordering::Relaxed).cast());
    }
}

/// `trap.raise()` (DOC-SPEC 9, "Raising a trap again"): reports the trap of
/// `kind` (NUL-terminated) with message `msg` at `location`, with the lines
/// of the `List<String>` `trace`, and keeps it as data. Everything is
/// borrowed and copied; the compiled caller then raises.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_trap_again(
    kind: *const u8,
    msg: *const Str,
    location: *const Str,
    trace: *mut u8,
) {
    let head = core::mem::size_of::<TrapData>();
    let word = core::mem::size_of::<usize>();
    let texts = [cstr(kind), bytes(msg), bytes(location)];
    let depth = list::len(trace);
    let line = |i| bytes(list::at(trace, core::mem::size_of::<Str>(), i).cast::<Str>());
    let size = texts
        .into_iter()
        .chain((0..depth).map(line))
        .fold(head.saturating_add(depth.saturating_mul(word)), |n, t| {
            n.saturating_add(t.len())
        });
    let p = alloc(size);
    // SAFETY: a fresh block of the header, `depth` lengths and the texts,
    // which hold none of the block it replaces.
    unsafe {
        p.cast::<TrapData>().write(TrapData {
            site: -1,
            again: true,
            depth,
            kind_len: texts[0].len(),
            msg_len: texts[1].len(),
            location_len: texts[2].len(),
        });
        let lens = p.add(head).cast::<usize>();
        for i in 0..depth {
            lens.add(i).write(line(i).len());
        }
        let mut at = p.add(head + depth * word);
        for t in texts.into_iter().chain((0..depth).map(line)) {
            core::ptr::copy_nonoverlapping(t.as_ptr(), at, t.len());
            at = at.add(t.len());
        }
        free(TRAP.swap(p.cast(), Ordering::Relaxed).cast());
    }
    write_trap();
}

/// `isolate` caught a trap (DOC-SPEC 9; design 734): writes the `Trap`'s
/// fields from the running task's trap data, `kind` as the index of its
/// name among the `n` NUL-terminated `names` (`TrapKind`'s variants in
/// order), the trace as the trap's site then the shadow stack from the
/// top, or as a raised trap held it; then drops the report, so a later
/// trap prints only its own.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_caught(
    names: *const *const u8,
    n: i64,
    kind: *mut i64,
    msg: *mut Str,
    location: *mut Str,
    trace: *mut *mut u8,
) {
    let t = Held::read();
    // SAFETY: `names` holds `n` pointers; the out pointers are the emitted
    // frame's.
    unsafe {
        let n = usize::try_from(n).unwrap_or(0);
        let Some(ix) = (0..n).find(|i| cstr(*names.add(*i)) == t.kind) else {
            sched::run::internal(b"a trap of an unknown kind");
        };
        kind.write(ix as i64);
        str_of(msg, t.msg);
        str_of(location, t.location());
        let (es, len) = (core::mem::size_of::<Str>(), t.trace_len());
        let l = list::new(len, es);
        let mut i = 0;
        t.trace(|s| {
            str_of(list::at(l, es, i).cast::<Str>(), s);
            i += 1;
        });
        list::set_len(l, len);
        trace.write(l);
    }
    let mut r = Regs::save();
    r.drop_report();
    r.load();
}

/// A `net.serve` handler trapped (DOC-SPEC 9, NS-5; `agl-interp`
/// `served`): writes the `Log` line `agl run` writes, `trap` as
/// `<Kind>: <message>` and `at` the trap's location, then drops the
/// report, as [`agl_rt_caught`] does. The task goes on to return, so the
/// views the handler left go here: it ran nothing else.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_handler_trapped() {
    view::agl_rt_views_free(0);
    let t = Held::read();
    let n = t.kind.len() + 2 + t.msg.len();
    let buf = sys::alloc(n);
    // SAFETY: `buf` holds `n` bytes.
    unsafe {
        let mut at = buf;
        for part in [t.kind, b": ", t.msg] {
            core::ptr::copy_nonoverlapping(part.as_ptr(), at, part.len());
            at = at.add(part.len());
        }
        let trap = core::slice::from_raw_parts(buf, n);
        cap::log_pairs(
            b"error",
            b"the handler trapped",
            &[(b"trap", trap), (b"at", t.location())],
        );
        sys::free_raw(buf);
    }
    let mut r = Regs::save();
    r.drop_report();
    r.load();
}

/// Appends `b` to the running task's trap report; no memory for it ends
/// the process with `agl: out of memory`.
#[cfg(not(test))]
fn report(b: &[u8]) {
    let (p, len, cap) = (
        REPORT.load(Ordering::Relaxed),
        REPORT_LEN.load(Ordering::Relaxed),
        REPORT_CAP.load(Ordering::Relaxed),
    );
    let need = len.saturating_add(b.len());
    let p = if need > cap {
        let cap = need.max(cap.saturating_mul(2)).max(256);
        // SAFETY: `p` is null or a block `realloc` returned.
        let q = unsafe { realloc(p, cap) };
        if q.is_null() {
            out_of_memory();
        }
        REPORT.store(q, Ordering::Relaxed);
        REPORT_CAP.store(cap, Ordering::Relaxed);
        q
    } else {
        p
    };
    // SAFETY: the block holds `cap >= len + b.len()` bytes.
    unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(len), b.len()) };
    REPORT_LEN.store(need, Ordering::Relaxed);
}

/// Writes the running task's trap report to stderr: `main`'s driver has
/// ended with it (BK-33).
#[cfg(not(test))]
fn write_report() {
    let p = REPORT.load(Ordering::Relaxed);
    let len = REPORT_LEN.load(Ordering::Relaxed);
    if !p.is_null() && len > 0 {
        // SAFETY: the report's first `len` bytes were written.
        err(unsafe { core::slice::from_raw_parts(p, len) });
    }
}

/// A trap raised here: keeps it as data and formats its report; the
/// compiled caller then raises (design 712).
#[cfg(not(test))]
fn trap_with(kind: &[u8], msg: &[u8], site: i32) {
    hold_trap(kind, msg, site);
    write_trap();
}

/// Formats the report (AR-17) of the trap held as data into the running
/// task's report.
#[cfg(not(test))]
fn write_trap() {
    let t = Held::read();
    for part in [t.location(), b": trap ", t.kind, b": ", t.msg, b"\n"] {
        report(part);
    }
    t.trace(|line| {
        for part in [b"  " as &[u8], line, b"\n"] {
            report(part);
        }
    });
}

/// Reports a trap of `kind` (NUL-terminated) with message `msg` at `site`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_trap(kind: *const u8, msg: *const Str, site: i32) {
    trap_with(cstr(kind), bytes(msg), site)
}

/// Reports a trap of `kind` with message `msg`, both NUL-terminated.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_trap_c(kind: *const u8, msg: *const u8, site: i32) {
    trap_with(cstr(kind), cstr(msg), site)
}

/// What `agl run` stops on as not built (status 2): `msg` at `site`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_stop(msg: *const u8, site: i32) -> ! {
    for part in [loc(site), b": ", cstr(msg), b"\n"] {
        err(part);
    }
    die(2)
}

/// `Int.pow`: `x` to the `e`; `*ok` is 0 when it does not fit `Int`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_pow(x: i64, e: i64, ok: *mut i32) -> i64 {
    let (v, fits) = pow(x, e);
    // SAFETY: the emitted code passes a live `i32`.
    unsafe { *ok = i32::from(fits) };
    v
}

/// A string as a contract report shows it: [`quote_pieces`].
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_quote(out: *mut Str, s: *const Str) {
    let text = core::str::from_utf8(bytes(s)).unwrap_or_default();
    let mut n = 0;
    quote_pieces(text, &mut |piece| n += piece.len());
    let p = text_buf(n);
    let mut at = 0;
    let mut put = |piece: &[u8]| {
        // SAFETY: the pieces total the `n` bytes counted above.
        unsafe { core::ptr::copy_nonoverlapping(piece.as_ptr(), p.add(at), piece.len()) };
        at += piece.len();
    };
    if n == text.len() + 2 {
        // Every escape is longer than its character, so there is none.
        for piece in [b"\"", text.as_bytes(), b"\""] {
            put(piece);
        }
    } else {
        quote_pieces(text, &mut put);
    }
    put_str(out, p, n);
}

/// One value's text as a contract report shows it: past [`DEBUG_CAP`]
/// bytes, cut at a character boundary and ended with `…`. Always a new
/// buffer, so the caller owns it apart from `s`.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_cap(out: *mut Str, s: *const Str) {
    let b = bytes(s);
    let Some(end) = cap_at(b) else {
        str_of(out, b);
        return;
    };
    let head = b.get(..end).unwrap_or_default();
    let dots = "…".as_bytes();
    let p = text_buf(end + dots.len());
    // SAFETY: `p` holds `end + dots.len()` bytes.
    unsafe {
        core::ptr::copy_nonoverlapping(head.as_ptr(), p, end);
        core::ptr::copy_nonoverlapping(dots.as_ptr(), p.add(end), dots.len());
    }
    put_str(out, p, end + dots.len());
}

/// How much of a value a contract report shows (`agl run`'s cap).
const DEBUG_CAP: usize = 1000;

/// Where text `b` is cut: the last character boundary at or before
/// [`DEBUG_CAP`], or `None` when it fits.
fn cap_at(b: &[u8]) -> Option<usize> {
    if b.len() <= DEBUG_CAP {
        return None;
    }
    let mut end = DEBUG_CAP;
    while end > 0 && b.get(end).is_some_and(|&c| c & 0xC0 == 0x80) {
        end -= 1;
    }
    Some(end)
}

/// Calls `put` with each piece of `s` quoted as `agl run` quotes a string
/// in a report: `"`, `\`, `{`, `}`, `\n`, `\t`, `\r` escaped by a
/// backslash, any other control character as `\u{X}` (DOC-SPEC 1).
fn quote_pieces(s: &str, put: &mut impl FnMut(&[u8])) {
    let bytes = s.as_bytes();
    put(b"\"");
    // Where the characters that stand as they are begin: they go in one piece,
    // since a text may be long and a sanitizer checks each copy.
    let mut plain = 0;
    let mut buf = [0u8; 12];
    for (at, c) in s.char_indices() {
        let escape: &[u8] = match c {
            '"' => b"\\\"",
            '\\' => b"\\\\",
            '\n' => b"\\n",
            '\t' => b"\\t",
            '\r' => b"\\r",
            '{' => b"\\{",
            '}' => b"\\}",
            c if c.is_control() => {
                let n = unicode_escape(u32::from(c), &mut buf);
                buf.get(..n).unwrap_or_default()
            }
            _ => continue,
        };
        put(bytes.get(plain..at).unwrap_or_default());
        put(escape);
        plain = at + c.len_utf8();
    }
    put(bytes.get(plain..).unwrap_or_default());
    put(b"\"");
}

/// `\u{X}` into `buf`, `X` the upper-case hex of `cp`; its length.
fn unicode_escape(cp: u32, buf: &mut [u8; 12]) -> usize {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let digits = (32 - cp.leading_zeros()).div_ceil(4).max(1);
    let mut n = 0;
    let mut push = |b: u8| {
        if let Some(slot) = buf.get_mut(n) {
            *slot = b;
            n += 1;
        }
    };
    for &b in b"\\u{" {
        push(b);
    }
    for i in (0..digits).rev() {
        push(
            HEX.get(((cp >> (4 * i)) & 15) as usize)
                .copied()
                .unwrap_or(b'0'),
        );
    }
    push(b'}');
    n
}

/// `x` to the `e` and whether it fits an `i64`; a negative `e` does not.
fn pow(x: i64, e: i64) -> (i64, bool) {
    if e < 0 {
        return (0, false);
    }
    match x {
        0 | 1 => return (if e == 0 { 1 } else { x }, true),
        -1 => return (if e % 2 == 0 { 1 } else { -1 }, true),
        _ => {}
    }
    let mut acc: i64 = 1;
    for _ in 0..e {
        match acc.checked_mul(x) {
            Some(v) => acc = v,
            None => return (0, false),
        }
    }
    (acc, true)
}

/// The index in `agl_locs` of location `site`; none for a negative site,
/// which a task with no spawn site (`main`) or no wait yet carries.
fn loc_index(site: i32) -> Option<usize> {
    usize::try_from(site).ok()
}

/// How many kinds of return-trace site an entry tells apart: an entry is
/// a location index times this, plus the kind's index in [`SITE_LABELS`].
const SITE_KINDS: i32 = 41;

/// What a return trace prints after each site's location, by kind: an
/// `Err(…)`, a `?`, then the runtime operations that start a trace
/// (AR-2, `agl-interp` `trace::SiteKind`).
const SITE_LABELS: [&str; 41] = [
    "Err(…)",
    "?",
    "select",
    "send",
    "recv",
    "read",
    "with",
    "read_line",
    "lines",
    "chunks",
    "peek",
    "read_exact",
    "read_until",
    "read_all",
    "read_into",
    "fill",
    "write",
    "write_string",
    "drain",
    "flush",
    "finish",
    "copy_to",
    "read_string",
    "read_bytes",
    "write_bytes",
    "list",
    "stat",
    "remove",
    "make_dir",
    "rename",
    "run",
    "connect",
    "listen",
    "accept",
    "get",
    "send",
    "serve",
    "open",
    "create",
    "decode",
    "parse",
];

/// The label of trace entry `e`.
fn site_label(e: i32) -> &'static [u8] {
    SITE_LABELS
        .get(e.rem_euclid(SITE_KINDS) as usize)
        .map_or(b"?", |s| s.as_bytes())
}

/// `main`'s `Err` report (AR-2): `error:` and the error's `Show` text,
/// then the return trace, at most 16 sites (GT-9, TR-5). Each entry is a
/// location index times [`SITE_KINDS`] plus its kind.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_report_err(text: *const Str, trace: *const i32, count: i32) {
    err(b"error: ");
    err(bytes(text));
    err(b"\n");
    let count = count.max(0) as usize;
    let kept = count.min(16);
    if kept == 0 {
        return;
    }
    // SAFETY: the trace holds 16 entries.
    let entries = unsafe { core::slice::from_raw_parts(trace, kept) };
    let width = entries
        .iter()
        .map(|&e| loc(e / SITE_KINDS).len())
        .max()
        .unwrap_or(0);
    err(b"  return trace:\n");
    for &e in entries {
        let at = loc(e / SITE_KINDS);
        err(b"    ");
        err(at);
        for _ in at.len()..width {
            err(b" ");
        }
        err(b"  ");
        err(site_label(e));
        err(b"\n");
    }
    if count > kept {
        let mut buf = [0u8; 24];
        let at = decimal((count - kept) as u64, false, &mut buf);
        err("    … and ".as_bytes());
        err(buf.get(at..).unwrap_or_default());
        err(b" more\n");
    }
}

/// Bytes of the stack the fault handler runs on.
const ALT_STACK: usize = 128 << 10;

/// The thread `main` runs on: an alternate signal stack, so the fault
/// handler runs when the native stack is exhausted, then `main`.
#[cfg(not(test))]
extern "C" fn run(_: *mut u8) -> *mut u8 {
    let ss = StackT {
        sp: alloc(ALT_STACK),
        flags: 0,
        size: ALT_STACK,
    };
    fiber::never_freed(ss.sp);
    // SAFETY: an emitted constant.
    fiber::main_stack(stack_size(unsafe { agl_stack_bytes }));
    races::starts();
    #[cfg(agl_sanitize_bug)]
    fiber::bug::at_start();
    // SAFETY: `ss` names a live block of `ALT_STACK` bytes, never freed;
    // then the emitted entry point.
    let status = unsafe {
        sigaltstack(&ss, core::ptr::null_mut());
        let status = agl_program_main();
        agl_release_globals();
        sched::run::drop_timers();
        // Those a trap left. A `main` that returned has freed its own, or
        // the check below finds them.
        if status == 101 {
            view::agl_rt_views_free(0);
        }
        status
    };
    write_report();
    #[cfg(agl_audit)]
    sched::run::check_ledgers();
    STATUS.store(i64::from(status), Ordering::Relaxed);
    races::ends();
    core::ptr::null_mut()
}

/// A fault on `main`'s thread: the native stack is exhausted (compiled
/// code makes no other invalid access). Says so, writes the trace under
/// the simulated `Io` (design 715, SIM-1), and ends the process with
/// status 101; only async-signal-safe calls: the trace's write is
/// `creat`, `write` and `close` of a buffer already made.
#[cfg(not(test))]
extern "C" fn on_fault(_: i32) {
    let msg = b"agl: stack overflow: the program ran out of native stack\n";
    // SAFETY: `write` and `_exit` are async-signal-safe.
    unsafe { write(2, msg.as_ptr(), msg.len()) };
    if simulated() {
        // SAFETY: an emitted constant.
        trace::write(unsafe { agl_trace_path });
    }
    // SAFETY: as above.
    unsafe { _exit(101) }
}

/// The bytes of stack `main`'s thread gets from `agl_stack_bytes`: at
/// least 1 MiB, at most 4 GiB, a multiple of 64 KiB (BK-6).
fn stack_size(bytes: i64) -> usize {
    let b = usize::try_from(bytes).unwrap_or(0).clamp(1 << 20, 1 << 32);
    b.div_ceil(1 << 16) << 16
}

/// The process entry: checks the arguments are UTF-8 (AR-9), ignores
/// `SIGPIPE`, catches a stack overflow (GT-5), then runs `main` on a
/// thread with `agl_stack_bytes` of stack (BK-6) and exits with its status.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn main(argc: i32, argv: *const *const u8) -> i32 {
    stdin::entry::at_start();
    for i in 1..argc.max(1) {
        // SAFETY: `argv` holds `argc` NUL-terminated strings.
        let a = cstr(unsafe { *argv.add(i as usize) });
        if !utf8(a) {
            err(b"agl: an argument is not valid UTF-8\n");
            die(2);
        }
    }
    stats_from_env();
    cap::start_clock();
    table::start();
    ARGC.store(i64::from(argc.max(1) - 1), Ordering::Relaxed);
    ARGV.store(argv.cast_mut(), Ordering::Relaxed);
    // SAFETY: libc calls with valid arguments; `SIGPIPE` is 13 and
    // `SIG_IGN` 1 on Linux and macOS.
    unsafe {
        signal(13, 1);
        let act = SigAction {
            handler: on_fault as extern "C" fn(i32) as usize,
            flags: os::SA_ONSTACK,
            ..core::mem::zeroed()
        };
        let act = fiber::watch_faults(act);
        sigaction(SIGSEGV, &act, core::ptr::null_mut());
        sigaction(os::SIGBUS, &act, core::ptr::null_mut());
        let mut attr = [0u64; 16];
        let attr = attr.as_mut_ptr().cast::<u8>();
        pthread_attr_init(attr);
        let mut thread = 0usize;
        if pthread_attr_setstacksize(attr, stack_size(agl_stack_bytes)) != 0
            || pthread_create(&mut thread, attr, run, core::ptr::null_mut()) != 0
        {
            err(b"agl: cannot start the main thread\n");
            die(2);
        }
        pthread_join(thread, core::ptr::null_mut());
    }
    write_stats();
    fiber::check_raw_blocks();
    die(STATUS.load(Ordering::Relaxed) as i32)
}

/// Where `AGL_RT_STATS` says to write the counters, or null.
static STATS: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());

/// Reads `AGL_RT_STATS`; when set, turns on the checked mode (BK-20).
#[cfg(not(test))]
fn stats_from_env() {
    // SAFETY: libc `getenv` with a NUL-terminated name.
    let p = unsafe { getenv(c"AGL_RT_STATS".as_ptr().cast()) };
    if !p.is_null() && !cstr(p).is_empty() {
        STATS.store(p.cast_mut(), Ordering::Relaxed);
        count::check();
    }
}

/// The names of the counters [`count::stats`] gives, in its order.
#[cfg(not(test))]
const STAT_NAMES: [&[u8]; 8] = [
    b"live",
    b"copies",
    b"allocs",
    b"tasks",
    b"tasks-peak",
    b"views-peak",
    b"fs-live",
    b"tables",
];

/// Writes the counters to the `AGL_RT_STATS` file, a `name N` line each,
/// never to stdout or stderr (BK-20).
#[cfg(not(test))]
fn write_stats() {
    let path = STATS.load(Ordering::Relaxed);
    if path.is_null() {
        return;
    }
    // SAFETY: `path` is `getenv`'s NUL-terminated value.
    let fd = unsafe { creat(path, 0o644) };
    if fd < 0 {
        return;
    }
    sim::fs::entry::free_files();
    for (name, v) in STAT_NAMES.into_iter().zip(count::stats()) {
        let mut buf = [0u8; 24];
        let at = decimal(v.unsigned_abs(), v < 0, &mut buf);
        put(fd, name);
        put(fd, b" ");
        put(fd, buf.get(at..).unwrap_or_default());
        put(fd, b"\n");
    }
    // SAFETY: `fd` is the descriptor `creat` returned.
    unsafe { close(fd) };
}

/// The precompiled `core` keeps unwind tables that name this; with
/// `panic=abort` nothing unwinds, so it is never called (IMP-29).
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() {}

#[cfg(not(test))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    sys::err(b"agl: internal error in the runtime\n");
    sys::die(2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_negative_site_names_no_location() {
        assert_eq!(loc_index(-1), None, "`main`'s spawn site");
        assert_eq!(loc_index(i32::MIN), None);
        assert_eq!(loc_index(0), Some(0));
        assert_eq!(loc_index(7), Some(7));
    }

    /// `agl-llvm` `emit.rs` `SITE_KINDS` and `Site` emit these numbers.
    #[test]
    fn site_kinds_and_labels_keep_the_numbers_the_emitter_uses() {
        assert_eq!(SITE_KINDS, 41);
        let label = |kind: i32| std::str::from_utf8(site_label(3 * SITE_KINDS + kind)).unwrap();
        let want = [
            (0, "Err(…)"),
            (1, "?"),
            (2, "select"),
            (3, "send"),
            (4, "recv"),
            (5, "read"),
            (6, "with"),
            (7, "read_line"),
            (8, "lines"),
            (9, "chunks"),
            (10, "peek"),
            (11, "read_exact"),
            (12, "read_until"),
            (13, "read_all"),
            (14, "read_into"),
            (15, "fill"),
            (16, "write"),
            (17, "write_string"),
            (18, "drain"),
            (19, "flush"),
            (20, "finish"),
            (21, "copy_to"),
            (22, "read_string"),
            (23, "read_bytes"),
            (24, "write_bytes"),
            (25, "list"),
            (26, "stat"),
            (27, "remove"),
            (28, "make_dir"),
            (29, "rename"),
            (30, "run"),
            (31, "connect"),
            (32, "listen"),
            (33, "accept"),
            (34, "get"),
            (35, "send"),
            (36, "serve"),
            (37, "open"),
            (38, "create"),
            (39, "decode"),
            (40, "parse"),
        ];
        for (kind, text) in want {
            assert_eq!(label(kind), text, "kind {kind}");
        }
    }

    fn text(v: u64, neg: bool) -> String {
        let mut buf = [0u8; 24];
        let at = decimal(v, neg, &mut buf);
        String::from_utf8(buf[at..].to_vec()).unwrap()
    }

    fn duration(ns: i64, debug: bool) -> String {
        let mut buf = [0u8; 48];
        let n = duration_text(ns, debug, &mut buf);
        String::from_utf8(buf[..n].to_vec()).unwrap()
    }

    #[test]
    fn duration_text_matches_the_interpreter() {
        assert_eq!(duration(0, false), "0s");
        assert_eq!(duration(0, true), "time.ns(0)");
        assert_eq!(duration(5_000_000, false), "5ms");
        assert_eq!(duration(-7_200_000_000_000, true), "time.hours(-2)");
        assert_eq!(duration(90_000_000_000, false), "90s");
        assert_eq!(duration(1_500, true), "time.ns(1500)");
        assert_eq!(duration(i64::MIN, false), "-9223372036854775808ns");
        assert_eq!(duration(i64::MIN, true), "time.ns(-9223372036854775808)");
    }

    #[test]
    fn decimal_writes_extremes() {
        assert_eq!(text(0, false), "0");
        assert_eq!(text(i64::MIN.unsigned_abs(), true), "-9223372036854775808");
        assert_eq!(text(u64::MAX, false), "18446744073709551615");
    }

    #[test]
    fn pow_reports_what_does_not_fit() {
        assert_eq!(pow(2, 62), (1 << 62, true));
        assert!(!pow(2, 63).1);
        assert_eq!(pow(-1, i64::MAX), (-1, true));
        assert!(!pow(3, -1).1);
    }

    fn quoted(s: &str) -> String {
        let mut out = Vec::new();
        quote_pieces(s, &mut |p| out.extend_from_slice(p));
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn quoting_matches_agl_run() {
        assert_eq!(
            quoted("\t\u{1}\u{7F}é\r\u{1B}'{\"k\": 1}"),
            r#""\t\u{1}\u{7F}é\r\u{1B}'\{\"k\": 1\}""#
        );
        assert_eq!(quoted("\u{0}x\u{9F}\\"), r#""\u{0}x\u{9F}\\""#);
    }

    #[test]
    fn quoting_copies_a_plain_run_at_once() {
        let mut pieces = Vec::new();
        quote_pieces("aéb\nc", &mut |p| pieces.push(p.to_vec()));
        let want: [&[u8]; 5] = [b"\"", "aéb".as_bytes(), b"\\n", b"c", b"\""];
        assert_eq!(pieces, want);
    }

    #[test]
    fn cap_cuts_at_a_character_boundary() {
        assert_eq!(cap_at(&[b'a'; 1000]), None);
        let mut long = vec![b'a'; 999];
        long.extend_from_slice("é".as_bytes());
        assert_eq!(cap_at(&long), Some(999));
    }

    #[test]
    fn shadow_stack_grows_by_doubling_up_to_the_limit() {
        assert_eq!(stack_cap(0, 0, 10), 10);
        assert_eq!(stack_cap(0, 0, usize::MAX), 1024);
        assert_eq!(stack_cap(1024, 1024, usize::MAX), 2048);
        assert_eq!(stack_cap(usize::MAX / 2 + 1, 5, usize::MAX), usize::MAX);
    }

    #[test]
    fn signal_structs_match_libc() {
        use core::mem::{offset_of, size_of};
        let action = if cfg!(target_os = "macos") { 16 } else { 152 };
        assert_eq!(size_of::<SigAction>(), action);
        assert_eq!(size_of::<StackT>(), 24);
        let (flags, size) = if cfg!(target_os = "macos") {
            (16, 8)
        } else {
            (8, 16)
        };
        assert_eq!(offset_of!(StackT, flags), flags);
        assert_eq!(offset_of!(StackT, size), size);
    }

    #[test]
    fn main_stack_is_clamped_and_page_aligned() {
        assert_eq!(stack_size(0), 1 << 20);
        assert_eq!(stack_size(i64::MAX), 1 << 32);
        assert_eq!(stack_size((1 << 20) + 1), (1 << 20) + (1 << 16));
    }

    #[test]
    fn an_initializer_counts_calls_from_zero_and_gives_the_count_back() {
        let _g = count::serial();
        let was = Regs::save();
        let at = |cap, depth| {
            FRAMES.cap.store(cap, Ordering::Relaxed);
            FRAMES.depth.store(depth, Ordering::Relaxed);
        };
        let now = || {
            let r = Regs::save();
            (r.cap, r.depth, r.base)
        };
        at(100, 60);
        let main = calls_fresh();
        assert_eq!((main, now()), (0, (100, 60, 60)));
        at(160, 150);
        let outer = calls_fresh();
        assert_eq!((outer, now()), (60, (160, 150, 150)));
        // Another task runs, and this one goes on.
        let task = Regs::save();
        Regs::EMPTY.load();
        assert_eq!(now(), (0, 0, 0));
        task.load();
        assert_eq!(now(), (160, 150, 150), "each task has its own base");
        // Trapped with its frames open.
        at(250, 249);
        calls_back(60, 100);
        assert_eq!(now(), (160, 150, 60));
        calls_back(0, 100);
        assert_eq!(now(), (100, 60, 0), "no room past the limit");
        at(80, 70);
        calls_back(calls_fresh(), 100);
        assert_eq!(now(), (80, 70, 0), "a stack that did not grow");
        was.load();
    }

    #[test]
    fn utf8_rejects_a_lone_continuation_byte() {
        assert!(utf8("é".as_bytes()));
        assert!(!utf8(&[0x80]));
    }
}
