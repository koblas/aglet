//! What a runtime built with the thread sanitizer tells it (DOC-SPEC 15,
//! "Memory safety is a property of the runtime", requirement 1; design
//! 940). `.claude/scripts/sanitize.sh` builds it so, with `--cfg
//! agl_sanitize_thread`; in any other build every function here does
//! nothing.
//!
//! One worker runs every task, so no two accesses overlap. The check is
//! that the program would be right if they did: two tasks may touch the
//! same bytes only when one handed them to the other, which it says with
//! [`give`] and the other with [`take`] (MS-7). A switch orders nothing.
//! Each task therefore ignores what the sanitizer takes for ordering, but
//! in [`give`], [`take`] and [`atomic`]; [`mine`] turns those off too.
//!
//! With `--cfg agl_sanitize_workers` as well, `AGL_WORKERS` counts and the
//! accesses do overlap (design 997). The check is then of what really orders
//! them: no task ignores ordering, a switch orders the two tasks as they run
//! on one thread, and [`mine`] covers nothing.

#[cfg(not(agl_sanitize_thread))]
pub(crate) use off::*;
#[cfg(agl_sanitize_thread)]
pub(crate) use on::*;

/// Whether `AGL_SANITIZE_BUG` names this fault, in a runtime built with
/// `--cfg agl_sanitize_bug`; no other build has one.
#[cfg(all(agl_sanitize_thread, agl_sanitize_bug, not(test)))]
pub(crate) fn seeded(name: &[u8]) -> bool {
    crate::fiber::bug::seeded(name)
}

#[cfg(not(all(agl_sanitize_thread, agl_sanitize_bug, not(test))))]
#[inline(always)]
pub(crate) fn seeded(_name: &[u8]) -> bool {
    false
}

#[cfg(not(agl_sanitize_thread))]
mod off {
    #[derive(Clone, Copy)]
    pub(crate) struct Fiber;

    impl Fiber {
        pub(crate) const NONE: Fiber = Fiber;

        #[inline(always)]
        pub(crate) fn running() -> Fiber {
            Fiber
        }

        #[inline(always)]
        pub(crate) fn made() -> Fiber {
            Fiber
        }

        #[inline(always)]
        pub(crate) fn idle() -> Fiber {
            Fiber
        }

        #[inline(always)]
        pub(crate) fn gone(self) {}

        #[inline(always)]
        pub(crate) fn switch(self) {}
    }

    pub(crate) struct Keys;

    impl Keys {
        #[inline(always)]
        pub(crate) const fn new() -> Keys {
            Keys
        }

        #[inline(always)]
        pub(crate) fn give(&mut self) {}

        #[inline(always)]
        pub(crate) fn take(&mut self) {}
    }

    pub(crate) struct Mine;

    #[inline(always)]
    pub(crate) fn mine() -> Mine {
        Mine
    }

    #[inline(always)]
    pub(crate) fn atomic<R>(f: impl FnOnce() -> R) -> R {
        f()
    }

    #[inline(always)]
    pub(crate) fn read(_p: *const u8) {}

    #[inline(always)]
    pub(crate) fn reads(_p: *const u8, _n: usize) {}

    #[inline(always)]
    pub(crate) fn write(_p: *const u8) {}

    #[inline(always)]
    pub(crate) fn freed(_p: *mut u8) {}

    #[inline(always)]
    pub(crate) fn give(_p: *const u8) {}

    #[inline(always)]
    pub(crate) fn take(_p: *const u8) {}

    #[inline(always)]
    pub(crate) fn starts() {}

    #[inline(always)]
    pub(crate) fn ends() {}

    #[inline(always)]
    pub(crate) fn exits() {}
}

#[cfg(agl_sanitize_thread)]
mod on {
    use core::ptr::{null, null_mut};
    use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering::Relaxed};

    /// Whether the program has the workers `AGL_WORKERS` asks for.
    const WORKERS: bool = cfg!(agl_sanitize_workers);

    unsafe extern "C" {
        fn __tsan_create_fiber(flags: u32) -> *mut u8;
        fn __tsan_destroy_fiber(f: *mut u8);
        fn __tsan_switch_to_fiber(f: *mut u8, flags: u32);
        fn __tsan_get_current_fiber() -> *mut u8;
        fn __tsan_acquire(p: *const u8);
        fn __tsan_release(p: *const u8);
        fn __tsan_ignore_thread_begin();
        fn __tsan_ignore_thread_end();
        fn __tsan_read8(p: *const u8);
        fn __tsan_write8(p: *const u8);
        fn __tsan_read_range(p: *const u8, n: usize);
        fn __tsan_write_range(p: *const u8, n: usize);
        fn AnnotateIgnoreSyncBegin(file: *const u8, line: i32);
        fn AnnotateIgnoreSyncEnd(file: *const u8, line: i32);
        fn open(path: *const u8, flags: i32) -> i32;
        /// The file that says a program started a task, NUL-terminated:
        /// the script's wrapper adds it to the compiled module.
        static agl_sanitize_tasks: u8;
    }

    /// The sanitizer's options, which the script gives as it builds this:
    /// the suites clear the environment.
    #[unsafe(no_mangle)]
    extern "C" fn __tsan_default_options() -> *const u8 {
        concat!(env!("AGL_SANITIZE_OPTIONS"), "\0").as_ptr()
    }

    /// A task as the sanitizer knows it: what it did, and what came
    /// before that. Null for none.
    #[derive(Clone, Copy)]
    pub(crate) struct Fiber(*mut u8);

    /// The most fibers there are, live and kept. The sanitizer stops the
    /// program past 8,128 threads and fibers.
    const MOST: usize = 6000;
    /// The fibers of ended tasks, the oldest at `HEAD`, `KEPT` of them. The
    /// sanitizer forgets what a destroyed one did once about 32 more have
    /// come and gone, and with that every race with it.
    static ENDED: [AtomicPtr<u8>; MOST] = [const { AtomicPtr::new(null_mut()) }; MOST];
    static HEAD: AtomicUsize = AtomicUsize::new(0);
    static KEPT: AtomicUsize = AtomicUsize::new(0);
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static STARTED: AtomicBool = AtomicBool::new(false);

    impl Fiber {
        pub(crate) const NONE: Fiber = Fiber(null_mut());

        /// That of the running task, or of `main`'s thread before any ran.
        pub(crate) fn running() -> Fiber {
            // SAFETY: the sanitizer's own entry point.
            Fiber(unsafe { __tsan_get_current_fiber() })
        }

        /// A new task's.
        pub(crate) fn made() -> Fiber {
            if !STARTED.swap(true, Relaxed) {
                note_tasks();
            }
            Fiber::idle()
        }

        /// That of an idle stack, whose record lasts as a task's does not.
        pub(crate) fn idle() -> Fiber {
            LIVE.fetch_add(1, Relaxed);
            destroy_oldest();
            // SAFETY: as in `running`.
            Fiber(unsafe { __tsan_create_fiber(0) })
        }

        /// The task ended and another runs. Destroyed only when there are
        /// too many.
        pub(crate) fn gone(self) {
            let at = HEAD.load(Relaxed) + KEPT.load(Relaxed);
            if let Some(slot) = ENDED.get(at % MOST) {
                slot.store(self.0, Relaxed);
                KEPT.fetch_add(1, Relaxed);
            }
            LIVE.fetch_sub(1, Relaxed);
            destroy_oldest();
        }

        /// The next instruction switches to this task's stack.
        ///
        /// Inlined into the function that switches: the sanitizer notes a
        /// function's exit on the fiber then current, so one of this
        /// function's own would take a frame off the other task's record,
        /// whose first is then missing. For the same reason nothing
        /// instrumented may return between this and the switch.
        #[inline(always)]
        pub(crate) fn switch(self) {
            /// 1 where the switch orders nothing.
            const FLAGS: u32 = !WORKERS as u32;
            // SAFETY: a live task's fiber.
            unsafe { __tsan_switch_to_fiber(self.0, FLAGS) };
        }
    }

    /// Destroys the longest ended fibers until at most [`MOST`] are left.
    fn destroy_oldest() {
        while KEPT.load(Relaxed) > 0 && LIVE.load(Relaxed) + KEPT.load(Relaxed) > MOST {
            let head = HEAD.load(Relaxed);
            if let Some(slot) = ENDED.get(head) {
                // SAFETY: the fiber of an ended task, taken out here.
                unsafe { __tsan_destroy_fiber(slot.swap(null_mut(), Relaxed)) };
            }
            HEAD.store((head + 1) % MOST, Relaxed);
            KEPT.fetch_sub(1, Relaxed);
        }
    }

    /// Says that this program started a task, a line in a file that the
    /// script counts and made.
    fn note_tasks() {
        const O_WRONLY: i32 = 1;
        #[cfg(target_os = "macos")]
        const O_APPEND: i32 = 8;
        #[cfg(not(target_os = "macos"))]
        const O_APPEND: i32 = 0o2000;
        // SAFETY: libc, with a NUL-terminated path; no mode, as no file is
        // made.
        unsafe {
            let fd = open(&raw const agl_sanitize_tasks, O_WRONLY | O_APPEND);
            if fd >= 0 {
                crate::write(fd, b"tasks\n".as_ptr(), 6);
                crate::close(fd);
            }
        }
    }

    /// What hands each queued message of a channel over, oldest first: a
    /// block of its own, as the slot it is in moves when the ring grows
    /// and is used again by a send that no receipt ordered.
    pub(crate) struct Keys {
        first: *mut Key,
        last: *mut Key,
    }

    struct Key {
        next: *mut Key,
    }

    impl Keys {
        pub(crate) const fn new() -> Keys {
            Keys {
                first: null_mut(),
                last: null_mut(),
            }
        }

        /// The running task queued a message.
        pub(crate) fn give(&mut self) {
            let k: *mut Key = crate::sys::alloc(core::mem::size_of::<Key>()).cast();
            // SAFETY: a fresh block the size of a `Key`; `last` is live.
            unsafe {
                k.write(Key { next: null_mut() });
                if self.first.is_null() {
                    self.first = k;
                } else {
                    (*self.last).next = k;
                }
            }
            self.last = k;
            if !super::seeded(b"no-hand-over") {
                give(k.cast());
            }
        }

        /// The running task takes the oldest message out.
        pub(crate) fn take(&mut self) {
            let k = self.first;
            if !k.is_null() {
                take(k.cast());
                // SAFETY: a live key, freed only here.
                self.first = unsafe { (*k).next };
                crate::sys::free_raw(k.cast());
            }
        }
    }

    /// Until it is dropped, the running task touches the worker's own
    /// records, which every task does by design: nothing is checked, and
    /// no hand-over is made. A module of such records is not checked at all
    /// (`lib.rs`), but that reaches neither the generic functions of `core`
    /// it calls nor libc's, which need this. Never held across a switch, nor over a
    /// retain, a release or a drop of an AGL value, whose order would be
    /// lost.
    pub(crate) struct Mine;

    pub(crate) fn mine() -> Mine {
        if !WORKERS {
            // SAFETY: the sanitizer's own entry points, whose effect is the
            // running fiber's alone and nests.
            unsafe {
                __tsan_ignore_thread_begin();
                AnnotateIgnoreSyncBegin(null(), 0);
            }
        }
        Mine
    }

    impl Drop for Mine {
        fn drop(&mut self) {
            if !WORKERS {
                // SAFETY: ends what `mine` began, on the same fiber.
                unsafe {
                    AnnotateIgnoreSyncEnd(null(), 0);
                    __tsan_ignore_thread_end();
                }
            }
        }
    }

    /// `f`, an atomic access of a count, with the order it asks for.
    pub(crate) fn atomic<R>(f: impl FnOnce() -> R) -> R {
        if WORKERS {
            return f();
        }
        // SAFETY: a task ignores ordering from `starts` to `ends`.
        unsafe { AnnotateIgnoreSyncEnd(null(), 0) };
        let r = f();
        // SAFETY: as above.
        unsafe { AnnotateIgnoreSyncBegin(null(), 0) };
        r
    }

    /// A plain read of the count at `p`. The code reads an unmarked count
    /// with an atomic load, and atomics never race.
    pub(crate) fn read(p: *const u8) {
        // SAFETY: the caller's live count word.
        unsafe { __tsan_read8(p) }
    }

    /// A read of the `n` bytes at `p`, for a slice that rustc's prebuilt
    /// `core` may read or a [`mine`] covers. Inlined, so that a report names
    /// the reader.
    #[inline(always)]
    pub(crate) fn reads(p: *const u8, n: usize) {
        // SAFETY: the sanitizer looks only at the addresses.
        unsafe { __tsan_read_range(p, n) }
    }

    /// As [`read`], a plain write.
    pub(crate) fn write(p: *const u8) {
        // SAFETY: as above.
        unsafe { __tsan_write8(p) }
    }

    /// Object `p` is freed: a write of all of it.
    pub(crate) fn freed(p: *mut u8) {
        let n = crate::count::size(p);
        // The fault is to be seen by a read of the items, not of the count.
        let skip = if super::seeded(b"free-shared") { 8 } else { 0 };
        // SAFETY: a live object of `n` bytes, of which the count is 8.
        unsafe { __tsan_write_range(p.add(skip), n - skip) }
    }

    /// What the running task did so far comes before what follows a later
    /// [`take`] of `p`, a live block.
    pub(crate) fn give(p: *const u8) {
        // SAFETY: the sanitizer looks only at the address.
        atomic(|| unsafe { __tsan_release(p) });
    }

    /// See [`give`].
    pub(crate) fn take(p: *const u8) {
        // SAFETY: as above.
        atomic(|| unsafe { __tsan_acquire(p) });
    }

    /// The flag of a module constant at `p` was just loaded, acquiring. The
    /// wrapper of `sanitize.sh` calls this beside the load, which alone
    /// orders nothing here, as a task ignores ordering.
    #[unsafe(no_mangle)]
    extern "C" fn agl_rt_race_take(p: *const u8) {
        if !WORKERS {
            take(p);
        }
    }

    /// A task's, `main`'s or a helper's first act: from here on nothing
    /// but [`give`], [`take`] and [`atomic`] orders it with another.
    pub(crate) fn starts() {
        if !WORKERS {
            // SAFETY: the sanitizer's own entry point.
            unsafe { AnnotateIgnoreSyncBegin(null(), 0) };
        }
    }

    /// Its last act: the sanitizer reports a thread that ends still
    /// ignoring.
    pub(crate) fn ends() {
        if !WORKERS {
            // SAFETY: ends what `starts` began.
            unsafe { AnnotateIgnoreSyncEnd(null(), 0) };
        }
    }

    /// The process exits now, maybe inside a [`mine`] and before the task
    /// [`ends`]. It does so on a fiber of its own, which ignores nothing.
    /// Inlined as [`Fiber::switch`] is.
    #[inline(always)]
    pub(crate) fn exits() {
        // SAFETY: as in `running`.
        Fiber(unsafe { __tsan_create_fiber(0) }).switch();
    }
}
