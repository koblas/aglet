//! Counted buffers for the lowering proofs of #699 (workloads/counts.ll).
//! The allocator is the system malloc; the counters let the demos check
//! that every buffer is freed once and count the copies and marks made.

use std::ffi::c_void;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

unsafe extern "C" {
    fn malloc(n: usize) -> *mut c_void;
    fn realloc(p: *mut c_void, n: usize) -> *mut c_void;
    fn free(p: *mut c_void);
}

/// Buffers allocated and not yet freed.
pub static LIVE_BUFS: AtomicI64 = AtomicI64::new(0);
/// Buffers freed.
pub static FREED: AtomicU64 = AtomicU64::new(0);
/// Copies made because a mutated buffer was shared, and their bytes.
pub static COPIES: AtomicU64 = AtomicU64::new(0);
pub static COPIED_BYTES: AtomicU64 = AtomicU64::new(0);
/// Buffers marked SHARED because they crossed tasks.
pub static MARKS: AtomicU64 = AtomicU64::new(0);

#[unsafe(no_mangle)]
pub extern "C" fn rt_buf_alloc(bytes: i64) -> *mut u8 {
    super::sched::check_stack();
    // SAFETY: plain allocation.
    let p = unsafe { malloc(bytes as usize) };
    if p.is_null() {
        super::sched::fatal(b"agl: out of memory\n");
    }
    LIVE_BUFS.fetch_add(1, Ordering::Relaxed);
    p.cast()
}

/// # Safety
/// `p` came from `rt_buf_alloc` and has one owner.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_buf_realloc(p: *mut u8, bytes: i64) -> *mut u8 {
    super::sched::check_stack();
    // SAFETY: by contract.
    let q = unsafe { realloc(p.cast(), bytes as usize) };
    if q.is_null() {
        super::sched::fatal(b"agl: out of memory\n");
    }
    q.cast()
}

/// # Safety
/// `p` came from `rt_buf_alloc` and its count reached zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_buf_free(p: *mut u8) {
    // SAFETY: by contract.
    unsafe { free(p.cast()) };
    LIVE_BUFS.fetch_sub(1, Ordering::Relaxed);
    FREED.fetch_add(1, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_note_copy(bytes: i64) {
    COPIES.fetch_add(1, Ordering::Relaxed);
    COPIED_BYTES.fetch_add(bytes as u64, Ordering::Relaxed);
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_note_mark() {
    MARKS.fetch_add(1, Ordering::Relaxed);
}
