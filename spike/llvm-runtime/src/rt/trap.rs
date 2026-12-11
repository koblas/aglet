//! Question 3: how a trap releases what a task holds.
//!
//! A trap is a Rust panic with a typed payload, raised by `rt_trap`. It
//! unwinds through the compiled frames, whose `cleanup` landing pads (under
//! `__gcc_personality_v0`) release counted values and run abandon actions,
//! and stops at `catch_unwind` in the task's entry frame: the isolation
//! boundary. The process goes on.
//!
//! Stack overflow hits the guard page instead, and nothing unwinds from a
//! fault. The process ends (GT-6). With `install_overflow_handler`, a signal
//! handler on an alternate stack sees that the fault is in the running task's
//! guard page, says so on stderr and aborts, so the user sees "stack
//! overflow" rather than a bare SIGSEGV or SIGBUS.

use super::sched;
use super::sys;
use std::any::Any;
use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// The payload of a trap.
pub struct Trap {
    pub code: i32,
}

pub static TRAPS: AtomicUsize = AtomicUsize::new(0);
pub static LAST_CODE: AtomicI64 = AtomicI64::new(0);
pub static OVERFLOWS: AtomicUsize = AtomicUsize::new(0);
/// Counted values allocated and not yet released.
pub static LIVE_COUNTED: AtomicI64 = AtomicI64::new(0);
/// Abandon actions run (a resource dropped on a failure exit).
pub static ABANDONED: AtomicUsize = AtomicUsize::new(0);
/// Finishing methods run (rt_resource_finish), each also counted in CLOSED.
pub static FINISHED: AtomicUsize = AtomicUsize::new(0);
/// A guard range outside any task (the stack-probe demo's own stack).
pub static EXTRA_GUARD: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
/// Resources closed normally.
pub static CLOSED: AtomicUsize = AtomicUsize::new(0);

pub fn record(payload: Box<dyn Any + Send>) {
    TRAPS.fetch_add(1, Ordering::Relaxed);
    let code = payload.downcast_ref::<Trap>().map_or(-1, |t| t.code);
    LAST_CODE.store(code as i64, Ordering::Relaxed);
}

/// Silences the default panic message for traps; other panics still print.
pub fn install_quiet_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if !info.payload().is::<Trap>() {
            prev(info);
        }
    }));
}

pub fn raise(code: i32) -> ! {
    std::panic::panic_any(Trap { code })
}

/// A counted value: a heap box with a plain count (it never crosses tasks).
#[repr(C)]
pub struct Counted {
    count: i64,
    pub tag: i64,
}

pub fn counted_new(tag: i64) -> *mut Counted {
    LIVE_COUNTED.fetch_add(1, Ordering::Relaxed);
    Box::into_raw(Box::new(Counted { count: 1, tag }))
}

/// # Safety
/// `c` is a live counted value and the caller gives up one reference.
pub unsafe fn counted_release(c: *mut Counted) {
    // SAFETY: by contract.
    unsafe {
        (*c).count -= 1;
        if (*c).count == 0 {
            drop(Box::from_raw(c));
            LIVE_COUNTED.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

/// A resource: something with an abandon action (DOC-SPEC 15 "Resource").
pub struct Resource {
    _id: u64,
}

pub fn resource_open() -> *mut Resource {
    Box::into_raw(Box::new(Resource { _id: 0 }))
}

/// # Safety
/// `r` came from `resource_open` and is not used again.
pub unsafe fn resource_close(r: *mut Resource) {
    // SAFETY: by contract.
    drop(unsafe { Box::from_raw(r) });
    CLOSED.fetch_add(1, Ordering::Relaxed);
}

/// # Safety
/// `r` came from `resource_open` and is not used again.
pub unsafe fn resource_abandon(r: *mut Resource) {
    // SAFETY: by contract.
    drop(unsafe { Box::from_raw(r) });
    ABANDONED.fetch_add(1, Ordering::Relaxed);
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct SigInfo {
    signo: c_int,
    errno: c_int,
    code: c_int,
    pid: c_int,
    uid: u32,
    status: c_int,
    addr: *mut c_void,
}

/// Linux 64-bit: three ints, padding, then the union whose first member for
/// SIGSEGV and SIGBUS is the fault address.
#[cfg(target_os = "linux")]
#[repr(C)]
struct SigInfo {
    signo: c_int,
    errno: c_int,
    code: c_int,
    pad: c_int,
    addr: *mut c_void,
}

/// Routes SIGSEGV and SIGBUS to `on_fault`, on each worker's alternate stack.
pub fn install_overflow_handler() {
    let act = sys::SigAction {
        handler: on_fault as *const () as usize,
        mask: Default::default(),
        flags: (sys::SA_SIGINFO | sys::SA_ONSTACK) as _,
        #[cfg(target_os = "linux")]
        restorer: 0,
    };
    // SAFETY: installs a handler; act is fully initialised.
    unsafe {
        sys::sigaction(sys::SIGSEGV, &act, std::ptr::null_mut());
        sys::sigaction(sys::SIGBUS, &act, std::ptr::null_mut());
    }
}

/// Gives the calling worker thread an alternate signal stack, since the
/// faulting stack has no room left to run the handler.
pub fn install_altstack() {
    const LEN: usize = 64 * 1024;
    let mem = Box::leak(vec![0u8; LEN].into_boxed_slice());
    let ss = sys::StackT {
        ss_sp: mem.as_mut_ptr().cast(),
        ss_size: LEN,
        ss_flags: 0,
    };
    // SAFETY: mem is leaked, so it outlives the thread.
    unsafe { sys::sigaltstack(&ss, std::ptr::null_mut()) };
}

extern "C" fn on_fault(sig: c_int, info: *mut SigInfo, _uc: *mut c_void) {
    // SAFETY: the kernel passes a valid siginfo. Only async-signal-safe calls
    // (write, abort, sigaction) are made.
    unsafe {
        let addr = (*info).addr as usize;
        let t = sched::cur_task();
        let extra = EXTRA_GUARD[0].load(Ordering::Relaxed)..EXTRA_GUARD[1].load(Ordering::Relaxed);
        if !t.is_null() || extra.contains(&addr) {
            let (lo, hi) = if t.is_null() {
                (extra.start, extra.end)
            } else {
                (*t).stack.guard()
            };
            if (lo..hi).contains(&addr) {
                OVERFLOWS.fetch_add(1, Ordering::Relaxed);
                let msg = b"agl: stack overflow in a task; the process ends (GT-6)\n";
                sys::write(2, msg.as_ptr().cast(), msg.len());
                sys::abort();
            }
        }
        // Not a task's guard page: restore the default action and return, so
        // the fault repeats and ends the process as it would have.
        let dfl = sys::SigAction {
            handler: 0,
            mask: Default::default(),
            flags: 0,
            #[cfg(target_os = "linux")]
            restorer: 0,
        };
        sys::sigaction(sig, &dfl, std::ptr::null_mut());
    }
}
