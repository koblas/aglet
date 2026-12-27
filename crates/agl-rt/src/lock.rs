//! A lock for a few instructions at a time (design 997, choice 3): one word,
//! which a thread that finds it held tries again for a moment, and then sleeps
//! for on a gate. Letting go is one store into the word, after which the holder
//! touches nothing that the lock guards. So what it guards may be freed by the
//! next to hold it. Nothing may switch tasks inside.

use crate::gate::Gate;
use core::sync::atomic::{
    AtomicU32,
    Ordering::{Acquire, Relaxed, Release},
};

const FREE: u32 = 0;
const HELD: u32 = 1;
/// Held, and someone may sleep.
const AWAITED: u32 = 2;

/// How often a thread tries before it sleeps.
const TRIES: u32 = 100;

pub(crate) struct Lock {
    word: AtomicU32,
    gate: Gate,
}

/// A [`Lock`] held, until this is dropped.
pub(crate) struct Held<'a>(&'a Lock);

impl Lock {
    pub(crate) const fn new() -> Lock {
        Lock {
            word: AtomicU32::new(FREE),
            gate: Gate::new(),
        }
    }

    pub(crate) fn lock(&self) -> Held<'_> {
        for _ in 0..TRIES {
            if self.word.load(Relaxed) == FREE
                && (self.word)
                    .compare_exchange(FREE, HELD, Acquire, Relaxed)
                    .is_ok()
            {
                return Held(self);
            }
            core::hint::spin_loop();
        }
        self.sleep();
        Held(self)
    }

    /// Takes the word as one that is awaited, since others may sleep too.
    #[cold]
    fn sleep(&self) {
        let gate = self.gate.lock();
        while self.word.swap(AWAITED, Acquire) != FREE {
            gate.wait();
        }
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        if self.0.word.swap(FREE, Release) == AWAITED {
            self.0.gate.lock().wake_all();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::at_once;
    use core::cell::UnsafeCell;

    #[test]
    fn what_four_threads_add_under_the_lock_is_all_there() {
        const EACH: usize = 20_000;
        struct Guarded(Lock, UnsafeCell<usize>);
        // SAFETY: the lock guards the number.
        unsafe impl Sync for Guarded {}
        let g = Guarded(Lock::new(), UnsafeCell::new(0));
        let shared = &g;
        at_once(4, |_| {
            for _ in 0..EACH {
                let _held = shared.0.lock();
                // SAFETY: under the lock.
                unsafe { *shared.1.get() += 1 };
            }
        });
        assert_eq!(g.1.into_inner(), 4 * EACH);
        assert_eq!(g.0.word.into_inner(), FREE);
    }
}
