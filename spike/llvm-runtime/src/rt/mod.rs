//! The spike's task runtime, and the C ABI that compiled AGL code calls.

pub mod arch;
pub mod chan;
pub mod heap;
mod lock;
pub mod sched;
pub mod stack;
pub mod sys;
pub mod timer;
pub mod trap;

use chan::Chan;
use std::time::Duration;

// ---- The ABI the emitted LLVM IR calls (workloads/*.ll) ----

#[unsafe(no_mangle)]
pub extern "C" fn rt_spawn(entry: sched::Entry, arg: *mut u8) {
    sched::check_stack();
    // SAFETY: compiled code passes an entry that takes `arg`.
    unsafe { sched::spawn(entry, arg) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_yield() {
    sched::check_stack();
    sched::yield_now()
}

/// The running task's preemption flag. Constant for the task's life, so
/// compiled code loads the address once per function and only the byte on
/// each back-edge.
#[unsafe(no_mangle)]
pub extern "C" fn rt_preempt_flag() -> *const u8 {
    let t = sched::cur_task();
    if t.is_null() {
        static NEVER: u8 = 0;
        return &NEVER;
    }
    // SAFETY: t is the running task; task structs outlive the runtime run.
    unsafe { (&raw const (*t).preempt).cast() }
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_chan_new(cap: i64) -> *mut Chan {
    sched::check_stack();
    Chan::new(cap.max(0) as usize, 1)
}

/// # Safety
/// `c` is a live channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_chan_retain(c: *const Chan) {
    // SAFETY: by contract.
    unsafe { chan::retain(c) }
}

/// # Safety
/// `c` is a live channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_chan_release(c: *const Chan) {
    // SAFETY: by contract.
    unsafe { chan::release(c) }
}

/// # Safety
/// `c` is a live channel; called on a task.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_chan_send(c: *const Chan, v: i64) -> i32 {
    sched::check_stack();
    // SAFETY: by contract.
    unsafe { chan::send(c, v) }
}

/// # Safety
/// `c` is a live channel, `out` writable; called on a task.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_chan_recv(c: *const Chan, out: *mut i64) -> i32 {
    sched::check_stack();
    // SAFETY: by contract.
    unsafe { chan::recv(c, out) }
}

/// # Safety
/// `c` is a live channel.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_chan_close(c: *const Chan) {
    sched::check_stack();
    // SAFETY: by contract.
    unsafe { chan::close(c) }
}

/// Receive-only `select` over `n` channels. Returns the arm; writes the value
/// and 1 to `out_ok`, or 0 for an arm whose channel is closed and drained.
///
/// # Safety
/// `chans` holds `n` live channels; `out` and `out_ok` are writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_select_recv(
    chans: *const *const Chan,
    n: i64,
    out: *mut i64,
    out_ok: *mut i32,
) -> i64 {
    sched::check_stack();
    // SAFETY: by contract.
    unsafe {
        let arms = std::slice::from_raw_parts(chans, n as usize);
        let (arm, v, ok) = chan::select_recv(arms);
        *out = v;
        *out_ok = ok as i32;
        arm as i64
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_timer_chan(ns: i64) -> *mut Chan {
    sched::check_stack();
    timer::after(Duration::from_nanos(ns.max(0) as u64))
}

#[unsafe(no_mangle)]
pub extern "C-unwind" fn rt_trap(code: i32) -> ! {
    trap::raise(code)
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_counted_new(tag: i64) -> *mut trap::Counted {
    sched::check_stack();
    trap::counted_new(tag)
}

/// # Safety
/// `c` is a live counted value.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_counted_release(c: *mut trap::Counted) {
    // SAFETY: by contract.
    unsafe { trap::counted_release(c) }
}

#[unsafe(no_mangle)]
pub extern "C" fn rt_resource_open() -> *mut trap::Resource {
    sched::check_stack();
    trap::resource_open()
}

/// # Safety
/// `r` is an open resource.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_resource_close(r: *mut trap::Resource) {
    // SAFETY: by contract.
    unsafe { trap::resource_close(r) }
}

/// # Safety
/// `r` is an open resource.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rt_resource_abandon(r: *mut trap::Resource) {
    // SAFETY: by contract.
    unsafe { trap::resource_abandon(r) }
}

/// A finishing method. It takes the resource and closes it; then `mode` 1
/// makes it return error 77 and `mode` 2 makes it trap (code 13).
///
/// # Safety
/// `r` is an open resource; the call takes it.
#[unsafe(no_mangle)]
pub unsafe extern "C-unwind" fn rt_resource_finish(r: *mut trap::Resource, mode: i64) -> i64 {
    // SAFETY: by contract.
    unsafe { trap::resource_close(r) };
    trap::FINISHED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    match mode {
        1 => 77,
        2 => trap::raise(13),
        _ => 0,
    }
}
