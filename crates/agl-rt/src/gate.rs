//! A lock that a thread sleeps on (design 997): the host's mutex, with one
//! condition for those that wait for a change of what it guards. Whoever
//! holds it is on one thread throughout, so nothing may switch tasks inside.

use core::cell::UnsafeCell;

unsafe extern "C" {
    fn pthread_mutex_lock(m: *mut Mutex) -> i32;
    fn pthread_mutex_unlock(m: *mut Mutex) -> i32;
    fn pthread_cond_wait(c: *mut Cond, m: *mut Mutex) -> i32;
    fn pthread_cond_broadcast(c: *mut Cond) -> i32;
    #[cfg(target_os = "macos")]
    fn pthread_cond_signal(c: *mut Cond) -> i32;
    #[cfg(target_os = "macos")]
    fn pthread_cond_timedwait_relative_np(c: *mut Cond, m: *mut Mutex, rel: *const [i64; 2])
    -> i32;
    #[cfg(not(target_os = "macos"))]
    fn pthread_cond_timedwait(c: *mut Cond, m: *mut Mutex, at: *const [i64; 2]) -> i32;
    #[cfg(not(target_os = "macos"))]
    fn pthread_cond_init(c: *mut Cond, attr: *const u8) -> i32;
    #[cfg(not(target_os = "macos"))]
    fn pthread_condattr_init(attr: *mut u8) -> i32;
    #[cfg(not(target_os = "macos"))]
    fn pthread_condattr_setclock(attr: *mut u8, clock: i32) -> i32;
    #[cfg(not(target_os = "macos"))]
    fn pthread_condattr_destroy(attr: *mut u8) -> i32;
}

/// `pthread_mutex_t`: 64 bytes on macOS; at most 48 on 64-bit Linux, where
/// zeros are a fresh one.
#[repr(C, align(16))]
struct Mutex([usize; 8]);
/// `pthread_cond_t`: 48 bytes on both.
#[repr(C, align(16))]
struct Cond([usize; 6]);

/// What `PTHREAD_MUTEX_INITIALIZER` and `PTHREAD_COND_INITIALIZER` start
/// with.
#[cfg(target_os = "macos")]
const FRESH: (usize, usize) = (0x32AA_ABA7, 0x3CB0_B1BB);
#[cfg(not(target_os = "macos"))]
const FRESH: (usize, usize) = (0, 0);

pub(crate) struct Gate {
    mutex: UnsafeCell<Mutex>,
    changed: UnsafeCell<Cond>,
}

// SAFETY: only the host's calls touch either, which any thread may make.
unsafe impl Sync for Gate {}

/// A [`Gate`] held, until this is dropped.
pub(crate) struct Held<'a>(&'a Gate);

impl Gate {
    pub(crate) const fn new() -> Gate {
        Gate {
            mutex: UnsafeCell::new(Mutex([FRESH.0, 0, 0, 0, 0, 0, 0, 0])),
            changed: UnsafeCell::new(Cond([FRESH.1, 0, 0, 0, 0, 0])),
        }
    }

    /// Readies it for [`Held::wait_for`], which on Linux goes by the clock the
    /// condition was made with. Called once, before anyone uses it.
    // reason: the unit tests build without the caller.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn begin(&self) {
        #[cfg(not(target_os = "macos"))]
        {
            // `pthread_condattr_t` takes 4 bytes on 64-bit Linux.
            let mut attr = [0u64; 2];
            // SAFETY: room for the attributes, and a condition that nobody
            // uses yet.
            unsafe {
                pthread_condattr_init(attr.as_mut_ptr().cast());
                pthread_condattr_setclock(attr.as_mut_ptr().cast(), crate::cap::CLOCK_MONOTONIC);
                pthread_cond_init(self.changed.get(), attr.as_ptr().cast());
                pthread_condattr_destroy(attr.as_mut_ptr().cast());
            }
        }
    }

    pub(crate) fn lock(&self) -> Held<'_> {
        // SAFETY: a mutex set up, in a static or a block that stays put
        // while anyone uses it.
        unsafe { pthread_mutex_lock(self.mutex.get()) };
        Held(self)
    }
}

impl Held<'_> {
    /// Lets go, sleeps until another wakes it, or for no reason, and
    /// holds it again.
    pub(crate) fn wait(&self) {
        // SAFETY: as in `lock`; this thread holds the mutex.
        unsafe { pthread_cond_wait(self.0.changed.get(), self.0.mutex.get()) };
    }

    /// As [`Held::wait`], for `ns` nanoseconds at most, or about that.
    /// [`Gate::begin`] readied the gate.
    // reason: the unit tests build without the caller.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn wait_for(&self, ns: i64) {
        const SEC: i64 = 1_000_000_000;
        // Linux wants the instant.
        #[cfg(not(target_os = "macos"))]
        let ns = crate::cap::monotonic().saturating_add(ns);
        let ts = [ns / SEC, ns % SEC];
        // SAFETY: as in `lock`; this thread holds the mutex, and `ts` has the
        // layout of a 64-bit `struct timespec`.
        unsafe {
            #[cfg(target_os = "macos")]
            pthread_cond_timedwait_relative_np(self.0.changed.get(), self.0.mutex.get(), &ts);
            #[cfg(not(target_os = "macos"))]
            pthread_cond_timedwait(self.0.changed.get(), self.0.mutex.get(), &ts);
        }
    }

    /// Wakes one that waits, if any does. On Linux it wakes all, as every other
    /// wake does: glibc before 2.41 can lose a signal, so that nobody wakes
    /// (its bug 25847), and Ubuntu 24.04 has 2.39.
    pub(crate) fn wake_one(&self) {
        #[cfg(target_os = "macos")]
        // SAFETY: as in `lock`.
        unsafe {
            pthread_cond_signal(self.0.changed.get());
        }
        #[cfg(not(target_os = "macos"))]
        self.wake_all();
    }

    pub(crate) fn wake_all(&self) {
        // SAFETY: as in `lock`.
        unsafe { pthread_cond_broadcast(self.0.changed.get()) };
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // SAFETY: as in `lock`; this thread holds the mutex.
        unsafe { pthread_mutex_unlock(self.0.mutex.get()) };
    }
}
