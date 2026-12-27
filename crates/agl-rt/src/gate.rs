//! A lock that a thread sleeps on (design 997): the host's mutex, with one
//! condition for those that wait for a change of what it guards. Whoever
//! holds it is on one thread throughout, so nothing may switch tasks inside.

use core::cell::UnsafeCell;

unsafe extern "C" {
    fn pthread_mutex_lock(m: *mut Mutex) -> i32;
    fn pthread_mutex_unlock(m: *mut Mutex) -> i32;
    fn pthread_cond_wait(c: *mut Cond, m: *mut Mutex) -> i32;
    fn pthread_cond_broadcast(c: *mut Cond) -> i32;
    fn pthread_cond_signal(c: *mut Cond) -> i32;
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

    /// Wakes one of those that wait, at least.
    // reason: the unit tests build without the caller.
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn wake_one(&self) {
        // SAFETY: as in `lock`.
        unsafe { pthread_cond_signal(self.0.changed.get()) };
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
