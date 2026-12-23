//! What a runtime built with the address sanitizer tells it, and does
//! otherwise so that it can see more (DOC-SPEC 15, "Memory safety is a
//! property of the runtime", requirement 1; design 940).
//! `.claude/scripts/sanitize.sh` builds it so, with `--cfg agl_sanitize`;
//! in any other build every function here does nothing.
//!
//! `--cfg agl_sanitize_bug` adds faults, each named by the environment
//! variable `AGL_SANITIZE_BUG`, which the script needs to see reported.

#[cfg(not(agl_sanitize))]
pub(crate) use off::*;
#[cfg(agl_sanitize)]
pub(crate) use on::*;

#[cfg(not(agl_sanitize))]
mod off {
    #[cfg(not(test))]
    pub(crate) use entry::*;

    /// The stack to unmap when that of a task that ended, `len` bytes at
    /// `p`, is no longer needed: that one.
    #[inline(always)]
    pub(crate) fn hold_back(p: *mut u8, len: usize) -> Option<(*mut u8, usize)> {
        Some((p, len))
    }

    #[inline(always)]
    pub(crate) fn check(_p: *const u8, _len: usize) {}

    #[inline(always)]
    pub(crate) fn hide(_p: *mut u8, _len: usize) {}

    #[inline(always)]
    pub(crate) fn show(_p: *mut u8, _len: usize) {}

    #[cfg(not(test))]
    mod entry {
        #[inline(always)]
        pub(crate) fn main_stack(_len: usize) {}

        #[inline(always)]
        pub(crate) fn leave(_to: *mut u8, _len: usize) {}

        #[inline(always)]
        pub(crate) fn arrive() {}

        #[inline(always)]
        pub(crate) fn never_freed(_p: *mut u8) {}

        #[inline(always)]
        pub(crate) fn check_raw_blocks() {}

        #[inline(always)]
        pub(crate) fn watch_faults(act: crate::SigAction) -> crate::SigAction {
            act
        }
    }
}

#[cfg(agl_sanitize)]
mod on {
    use core::ptr::null_mut;
    use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::Relaxed};

    #[cfg(not(test))]
    pub(crate) use entry::*;

    unsafe extern "C" {
        fn mprotect(addr: *mut u8, len: usize, prot: i32) -> i32;
        fn __asan_region_is_poisoned(p: *const u8, len: usize) -> *const u8;
        fn __asan_poison_memory_region(p: *const u8, len: usize);
        fn __asan_unpoison_memory_region(p: *const u8, len: usize);
    }

    /// The first of the `len` bytes at `p` that may not be read, else null.
    pub(crate) fn first_hidden(p: *const u8, len: usize) -> *const u8 {
        // SAFETY: the sanitizer looks at its own record of them.
        unsafe { __asan_region_is_poisoned(p, len) }
    }

    /// Reports the `len` bytes at `p` unless all may be read. For a slice
    /// that rustc's prebuilt `core` may read, which checks nothing.
    pub(crate) fn check(p: *const u8, len: usize) {
        let bad = first_hidden(p, len);
        if !bad.is_null() {
            // SAFETY: none: this load is what makes the report.
            unsafe { bad.read_volatile() };
        }
    }

    /// The `len` bytes at `p`, inside a live block, hold nothing now: a
    /// use of them is reported until [`show`]. Bytes that share an aligned
    /// 8 with ones in use may stay as they are.
    pub(crate) fn hide(p: *mut u8, len: usize) {
        // SAFETY: the caller's bytes; only the sanitizer's record changes.
        unsafe { __asan_poison_memory_region(p, len) };
    }

    /// The `len` bytes at `p`, inside a live block, may be used again.
    pub(crate) fn show(p: *mut u8, len: usize) {
        // SAFETY: as in `hide`.
        unsafe { __asan_unpoison_memory_region(p, len) };
    }

    /// How many stacks of ended tasks stay mapped.
    pub(super) const HELD: usize = 16;
    static STACKS: [(AtomicPtr<u8>, AtomicUsize); HELD] =
        [const { (AtomicPtr::new(null_mut()), AtomicUsize::new(0)) }; HELD];
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    /// Keeps the stack of a task that ended, `len` bytes at `p`, mapped
    /// with no access, so that the next task's does not land on it and
    /// hide a stale pointer into it. The stack to unmap in its place, if any.
    pub(crate) fn hold_back(p: *mut u8, len: usize) -> Option<(*mut u8, usize)> {
        // SAFETY: a mapping `map_stack` made, which nothing runs on.
        if unsafe { mprotect(p, len, 0) } != 0 {
            return Some((p, len));
        }
        let (stack, size) = STACKS.get(NEXT.fetch_add(1, Relaxed) % HELD)?;
        let old = (stack.swap(p, Relaxed), size.swap(len, Relaxed));
        (!old.0.is_null()).then_some(old)
    }

    // The unit tests start no task and have std's `main`.
    #[cfg(not(test))]
    mod entry {
        use core::ptr::{null, null_mut};
        use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::Relaxed};

        unsafe extern "C" {
            fn __sanitizer_start_switch_fiber(save: *mut *mut u8, bottom: *const u8, size: usize);
            fn __sanitizer_finish_switch_fiber(
                fake: *mut u8,
                bottom: *mut *const u8,
                size: *mut usize,
            );
            #[cfg(target_os = "linux")]
            fn __lsan_ignore_object(p: *const u8);
            #[cfg(target_os = "linux")]
            fn __lsan_do_recoverable_leak_check() -> i32;
        }

        /// The sanitizer's options, which the script gives as it builds
        /// this: the suites clear the environment.
        #[unsafe(no_mangle)]
        extern "C" fn __asan_default_options() -> *const u8 {
            concat!(env!("AGL_SANITIZE_OPTIONS"), "\0").as_ptr()
        }

        /// The stack of `main`'s thread, as the sanitizer knows it: what
        /// the first switch left. No length before that.
        static MAIN: AtomicPtr<u8> = AtomicPtr::new(null_mut());
        static MAIN_LEN: AtomicUsize = AtomicUsize::new(0);

        /// Where a fault is a stack overflow on `main`'s thread, and on the
        /// running stack: from below its guard to its top. What is mapped
        /// there cannot fault, so that is the guard.
        static MAIN_LOW: AtomicUsize = AtomicUsize::new(0);
        static MAIN_TOP: AtomicUsize = AtomicUsize::new(0);
        static LOW: AtomicUsize = AtomicUsize::new(0);
        static TOP: AtomicUsize = AtomicUsize::new(0);

        /// More than any system's guard below a thread's stack.
        const GUARD: usize = 64 << 10;

        /// `main`'s thread starts, on a stack of `len` bytes.
        #[inline(never)]
        pub(crate) fn main_stack(len: usize) {
            let here = 0u8;
            let top = (&raw const here).addr();
            MAIN_LOW.store(top.saturating_sub(len + GUARD), Relaxed);
            MAIN_TOP.store(top, Relaxed);
            running(null_mut(), 0);
        }

        /// Notes the running stack, for [`on_fault`].
        fn running(p: *mut u8, len: usize) {
            let (low, top) = if p.is_null() {
                (MAIN_LOW.load(Relaxed), MAIN_TOP.load(Relaxed))
            } else {
                (p.addr(), p.addr() + len)
            };
            LOW.store(low, Relaxed);
            TOP.store(top, Relaxed);
        }

        /// The next switch goes to the stack of `len` bytes at `to`, null
        /// for `main`'s. No side stack is saved: the options turn it off.
        pub(crate) fn leave(to: *mut u8, len: usize) {
            running(to, len);
            let (bottom, size) = if to.is_null() {
                (MAIN.load(Relaxed), MAIN_LEN.load(Relaxed))
            } else {
                (to, len)
            };
            // SAFETY: the bounds of a mapped stack.
            unsafe { __sanitizer_start_switch_fiber(null_mut(), bottom, size) };
        }

        /// The first thing done on the stack [`leave`] named.
        pub(crate) fn arrive() {
            let (mut bottom, mut size) = (null(), 0);
            // SAFETY: follows a `leave`; the two are written.
            unsafe { __sanitizer_finish_switch_fiber(null_mut(), &mut bottom, &mut size) };
            // Task 0 runs first, so the first switch leaves its stack.
            if MAIN_LEN.load(Relaxed) == 0 {
                MAIN.store(bottom.cast_mut(), Relaxed);
                MAIN_LEN.store(size, Relaxed);
            }
        }

        /// Block `p` is never freed, on purpose.
        pub(crate) fn never_freed(_p: *mut u8) {
            // SAFETY: a live block of the sanitizer's allocator.
            #[cfg(target_os = "linux")]
            unsafe {
                __lsan_ignore_object(_p);
            }
        }

        /// Reports the raw blocks nothing points to, on Linux.
        pub(crate) fn check_raw_blocks() {
            // SAFETY: the sanitizer's own entry point.
            #[cfg(target_os = "linux")]
            unsafe {
                __lsan_do_recoverable_leak_check();
            }
        }

        /// The handler the sanitizer has for a fault, which reports it and
        /// ends the process.
        static REPORTER: AtomicUsize = AtomicUsize::new(0);

        /// `act`, which has the runtime's fault handler, with
        /// [`on_fault`] in front of it and of the sanitizer's.
        pub(crate) fn watch_faults(mut act: crate::SigAction) -> crate::SigAction {
            // SAFETY: libc's query; the sanitizer has one for both signals.
            unsafe {
                let mut old: crate::SigAction = core::mem::zeroed();
                crate::sigaction(crate::SIGSEGV, null(), &mut old);
                REPORTER.store(old.handler, Relaxed);
            }
            act.handler = on_fault as Handler as usize;
            act.flags |= SA_SIGINFO;
            act
        }

        #[cfg(target_os = "macos")]
        const SA_SIGINFO: i32 = 0x0040;
        #[cfg(not(target_os = "macos"))]
        const SA_SIGINFO: i32 = 4;
        /// Where `siginfo_t` has the address that faulted.
        #[cfg(target_os = "macos")]
        const SI_ADDR: usize = 24;
        #[cfg(not(target_os = "macos"))]
        const SI_ADDR: usize = 16;

        type Handler = extern "C" fn(i32, *const u8, *mut u8);

        /// A fault: the runtime's handler has it when it is a stack
        /// overflow, else the sanitizer's.
        extern "C" fn on_fault(sig: i32, info: *const u8, context: *mut u8) {
            // SAFETY: the kernel passes a `siginfo_t`.
            let at = unsafe { info.add(SI_ADDR).cast::<usize>().read() };
            if !(LOW.load(Relaxed)..TOP.load(Relaxed)).contains(&at) {
                // SAFETY: the handler `sigaction` gave, of this signature.
                let report: Option<Handler> =
                    unsafe { core::mem::transmute(REPORTER.load(Relaxed)) };
                if let Some(report) = report {
                    report(sig, info, context);
                }
            }
            crate::on_fault(sig);
        }
    }
}

/// The faults a runtime built with `--cfg agl_sanitize_bug` holds.
#[cfg(all(agl_sanitize_bug, not(test)))]
pub(crate) mod bug {
    use crate::{Str, count, cstr, getenv, sys, text};
    use core::hint::black_box;

    /// Whether `AGL_SANITIZE_BUG` names this fault.
    pub(crate) fn seeded(name: &[u8]) -> bool {
        // SAFETY: libc `getenv` with a NUL-terminated name.
        let p = unsafe { getenv(c"AGL_SANITIZE_BUG".as_ptr().cast()) };
        !p.is_null() && cstr(p) == name
    }

    /// The faults that need no program, before `main` runs.
    pub(crate) fn at_start() {
        if seeded(b"retain-after-free") {
            let p = count::new_obj(16);
            // SAFETY: a new object, its count written.
            unsafe { p.cast::<i64>().write(1) };
            count::release(p, None);
            count::retain(p);
        }
        if seeded(b"double-free") {
            let p = black_box(count::new_obj(16));
            count::free_obj(p);
            // Its block alone: the ledger would read the object first.
            sys::free_raw(count::ledger::block(p));
        }
        // Two reads that only `core` makes, of a string of `len` bytes in
        // a buffer of 40.
        let string = |len| {
            let ptr = count::text_buf(40);
            // SAFETY: a new buffer of 40 bytes.
            unsafe { ptr.write_bytes(b'a', 40) };
            Str { ptr, off: 0, len }
        };
        if seeded(b"utf8-after-free") {
            let s = string(40);
            count::agl_rt_str_release(s.ptr);
            black_box(text::agl_rt_bytes_utf8(&s));
        }
        if seeded(b"has-past-end") {
            let part = Str {
                len: 1,
                ..string(40)
            };
            black_box(text::agl_rt_str_has(&string(48), &part, 1));
        }
        if seeded(b"wild-load") {
            // SAFETY: none: nothing is mapped there.
            unsafe { core::ptr::without_provenance::<u64>(16).read_volatile() };
        }
        if seeded(b"raw-leak") {
            // SAFETY: a new block, whose only pointer is dropped here.
            unsafe { sys::alloc(64).write_volatile(1) };
        }
    }
}

#[cfg(all(test, agl_sanitize))]
mod tests {
    use super::on::HELD;
    use crate::sched::{map_stack, unmap_stack};

    #[test]
    fn an_ended_tasks_stack_is_not_mapped_again_at_once() {
        let len = 1 << 20;
        let first = map_stack(len).expect("a stack");
        assert!(unmap_stack(first, len));
        // Half of what is held: the other tests end stacks too.
        for _ in 1..HELD / 2 {
            let p = map_stack(len).expect("a stack");
            assert_ne!(p, first);
            assert!(unmap_stack(p, len));
        }
    }

    /// The faults the script needs the unit tests to report.
    #[cfg(agl_sanitize_bug)]
    mod bug {
        use crate::sys::{alloc, bytes, free_raw, grow_raw};

        #[test]
        fn seeded_bytes_of_a_freed_string() {
            let ptr = alloc(16);
            free_raw(ptr);
            let s = crate::Str {
                ptr,
                off: 0,
                len: 16,
            };
            std::hint::black_box(bytes(&s));
        }

        #[test]
        fn seeded_load_of_a_freed_block() {
            let p = alloc(16);
            free_raw(p);
            // SAFETY: none: the block was freed.
            unsafe { p.read_volatile() };
        }

        #[test]
        fn seeded_load_of_a_block_that_grew() {
            let p = alloc(16);
            grow_raw(p, 16, 32);
            // SAFETY: none: the block was freed.
            unsafe { p.read_volatile() };
        }
    }
}
