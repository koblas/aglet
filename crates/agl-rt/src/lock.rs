//! A lock for a few instructions at a time (design 997, choice 3): one word,
//! which a thread that finds it held tries again for a moment, and then sleeps
//! for on a gate. Letting go is one store into the word, after which the holder
//! touches nothing that the lock guards. So what it guards may be freed by the
//! next to hold it. A switch of tasks inside carries the hold along: who
//! leaves forgets it, and who arrives on the same thread has it
//! ([`Lock::adopt`]).
//!
//! And the [`Word`] of a `Locked` cell, which tasks hold and not threads.

use crate::gate::Gate;
use core::sync::atomic::{
    AtomicBool, AtomicU32,
    Ordering::{self, Acquire, Relaxed, Release},
};

const FREE: u32 = 0;
const HELD: u32 = 1;
/// Held, and someone may sleep.
const AWAITED: u32 = 2;

/// Whether the program has made a second thread that may take a lock. Until
/// then the words below are changed by plain loads and stores: one that no
/// other thread can write between the two needs no more, and a
/// read-modify-write costs about 20 cycles on x86-64. The words hold the same
/// as they would, so it may be set while a lock is held.
static SHARED: AtomicBool = AtomicBool::new(false);

/// Before each such thread is made: what is written before the first, the new
/// thread sees, as making it orders the two. Whether this is the first.
pub(crate) fn share() -> bool {
    !SHARED.swap(true, Relaxed)
}

/// Unit tests make threads of their own.
#[inline(always)]
fn shared() -> bool {
    cfg!(test) || SHARED.load(Relaxed)
}

/// Puts `to` in `word` if it holds `from`: whether it did.
#[inline]
fn change(word: &AtomicU32, from: u32, to: u32, order: Ordering) -> bool {
    if shared() {
        return word.compare_exchange(from, to, order, Relaxed).is_ok();
    }
    let was = word.load(Relaxed) == from;
    if was {
        word.store(to, Relaxed);
    }
    was
}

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

    #[inline]
    pub(crate) fn lock(&self) -> Held<'_> {
        if !self.take() {
            self.wait();
        }
        Held(self)
    }

    /// The hold that the calling thread has, but forgot with the stack that it
    /// left.
    ///
    /// # Safety
    /// The thread holds the lock, and nothing on it has the [`Held`].
    #[inline]
    pub(crate) unsafe fn adopt(&self) -> Held<'_> {
        Held(self)
    }

    #[inline]
    fn take(&self) -> bool {
        change(&self.word, FREE, HELD, Acquire)
    }

    /// Tries for a moment, then sleeps for the word. It takes it as one that
    /// is awaited, since others may sleep too: letting go wakes one of them
    /// at least, and that one the next.
    #[cold]
    fn wait(&self) {
        for _ in 0..TRIES {
            core::hint::spin_loop();
            if self.word.load(Relaxed) == FREE && self.take() {
                return;
            }
        }
        let gate = self.gate.lock();
        while self.word.swap(AWAITED, Acquire) != FREE {
            gate.wait();
        }
    }
}

impl Drop for Held<'_> {
    #[inline]
    fn drop(&mut self) {
        if !shared() {
            self.0.word.store(FREE, Relaxed);
        } else if self.0.word.swap(FREE, Release) == AWAITED {
            self.0.gate.lock().wake_one();
        }
    }
}

/// Who has a `Locked` cell (design 997, choice 3). While nobody waits, taking
/// it and giving it back are one compare-and-swap each. The rest is under the
/// scheduler's lock, which guards the list of those that wait: a task that
/// finds the cell taken lists itself in the same hold as [`Word::want`], and
/// whoever could not just give the cell back hands it to the first of them,
/// the word never free, or [`Word::free`]s it when the list is empty.
pub(crate) struct Word(AtomicU32);

impl Word {
    pub(crate) const fn new() -> Word {
        Word(AtomicU32::new(FREE))
    }

    /// Takes the cell if it is free.
    #[inline]
    pub(crate) fn take(&self) -> bool {
        change(&self.0, FREE, HELD, Acquire)
    }

    /// Takes the cell if it is free by now, else notes that someone waits: the
    /// caller, who holds the lock. The note stays with a cell so taken, which
    /// costs whoever gives it back a look at the list.
    pub(crate) fn want(&self) -> bool {
        self.0.swap(AWAITED, Acquire) == FREE
    }

    /// Gives the cell back, unless someone waits: then it is still taken.
    #[inline]
    pub(crate) fn give(&self) -> bool {
        change(&self.0, HELD, FREE, Release)
    }

    /// The caller has the cell and the lock, and nobody waits.
    pub(crate) fn free(&self) {
        self.0.store(FREE, Release);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::at_once;
    use core::cell::UnsafeCell;
    use core::sync::atomic::AtomicUsize;

    /// Nobody waits for a cell that is free, and each who waited had it in the
    /// order they came: no number is lost, and the program ends.
    #[test]
    fn a_cell_goes_from_one_thread_to_the_next_and_none_waits_in_vain() {
        const THREADS: usize = 4;
        const EACH: usize = 5_000;
        /// The threads that wait, the longest first, and the number that the
        /// cell guards. `mine[t]` says that the cell was handed to thread `t`.
        struct Cell {
            word: Word,
            lock: Lock,
            line: UnsafeCell<Vec<usize>>,
            n: UnsafeCell<usize>,
            mine: [AtomicUsize; THREADS],
        }
        // SAFETY: the lock guards the line, and the word the number.
        unsafe impl Sync for Cell {}
        let c = Cell {
            word: Word::new(),
            lock: Lock::new(),
            line: UnsafeCell::new(Vec::with_capacity(THREADS)),
            n: UnsafeCell::new(0),
            mine: [const { AtomicUsize::new(0) }; THREADS],
        };
        let c = &c;
        let taken = |t: usize| {
            if c.word.take() {
                return true;
            }
            let _held = c.lock.lock();
            if c.word.want() {
                return true;
            }
            // SAFETY: under the lock.
            unsafe { (*c.line.get()).push(t) };
            false
        };
        at_once(THREADS, |t| {
            for _ in 0..EACH {
                if !taken(t) {
                    while c.mine[t].swap(0, Acquire) == 0 {
                        core::hint::spin_loop();
                    }
                }
                // SAFETY: this thread has the cell.
                unsafe { *c.n.get() += 1 };
                if !c.word.give() {
                    let _held = c.lock.lock();
                    // SAFETY: under the lock.
                    let line = unsafe { &mut *c.line.get() };
                    if line.is_empty() {
                        c.word.free();
                    } else {
                        c.mine[line.remove(0)].store(1, Release);
                    }
                }
            }
        });
        // SAFETY: every thread has ended.
        assert_eq!(unsafe { *c.n.get() }, THREADS * EACH);
        assert!(c.word.take(), "the last to have it left it free");
    }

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
