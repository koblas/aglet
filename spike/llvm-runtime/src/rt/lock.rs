//! A spin lock for the runtime's own structures (run queues, channels).
//! D-73: the runtime may lock its own structures, never user data. Unlike a
//! pthread mutex it may be released by a different code path than the one
//! that took it, which the park protocol needs (the lock is taken on a task's
//! stack and released on the worker's scheduler stack, same OS thread).

use std::cell::UnsafeCell;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, Ordering};

pub struct RawSpin(AtomicBool);

impl RawSpin {
    pub const fn new() -> Self {
        RawSpin(AtomicBool::new(false))
    }

    pub fn lock(&self) {
        let mut spins = 0u32;
        while self.0.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            while self.0.load(Ordering::Relaxed) {
                spins += 1;
                if spins < 1000 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
            }
        }
    }

    pub fn unlock(&self) {
        self.0.store(false, Ordering::Release);
    }
}

pub struct SpinLock<T> {
    raw: RawSpin,
    data: UnsafeCell<T>,
}

// SAFETY: access to `data` is serialised by `raw`.
unsafe impl<T: Send> Sync for SpinLock<T> {}
unsafe impl<T: Send> Send for SpinLock<T> {}

impl<T> SpinLock<T> {
    pub const fn new(v: T) -> Self {
        SpinLock { raw: RawSpin::new(), data: UnsafeCell::new(v) }
    }

    pub fn lock(&self) -> Guard<'_, T> {
        self.raw.lock();
        Guard { l: self }
    }
}

pub struct Guard<'a, T> {
    l: &'a SpinLock<T>,
}

impl<T> Deref for Guard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the guard holds the lock.
        unsafe { &*self.l.data.get() }
    }
}

impl<T> DerefMut for Guard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: the guard holds the lock.
        unsafe { &mut *self.l.data.get() }
    }
}

impl<T> Drop for Guard<'_, T> {
    fn drop(&mut self) {
        self.l.raw.unlock();
    }
}
