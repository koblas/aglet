//! The flag of a module constant (DOC-SPEC 5; design 997, choice 6): the
//! first task to read a constant makes it, and one on another worker that
//! reads it meanwhile sleeps, worker and all, until it is made. An
//! initializer has no `Io`, so nothing it calls switches tasks, and
//! `sched::hold` keeps its loops from yielding: its worker is running it. And
//! no constant depends on itself (E0260), so no two workers wait for each
//! other.
//!
//! The emitted reader (`agl-llvm`'s `konst.rs`) loads the flag, acquiring,
//! and comes here unless it is [`MADE`].

use crate::gate::Gate;
use crate::worker::worker;
use crate::{pool, races};
use core::sync::atomic::{
    AtomicU8,
    Ordering::{Acquire, Relaxed, Release},
};

const NOT_MADE: u8 = 0;
/// Its value is there to read.
const MADE: u8 = 1;
const BEING_MADE: u8 = 2;
/// Being made, and some worker sleeps until it is.
const AWAITED: u8 = 3;

/// Where workers sleep until a constant is made, whichever it is.
static AWAITS: Gate = Gate::new();

/// The constant whose flag is `f` was not [`MADE`] when the caller looked.
/// True when the caller is to make it, and then to call [`end`]. False when
/// it is to look again: another has made it, or gave it up.
pub(crate) fn begin(f: &AtomicU8) -> bool {
    match f.compare_exchange(NOT_MADE, BEING_MADE, Acquire, Relaxed) {
        Ok(_) => true,
        Err(MADE) => false,
        Err(_) => {
            sleep(f);
            false
        }
    }
}

/// Sleeps while the constant whose flag is `f` is being made.
#[cold]
fn sleep(f: &AtomicU8) {
    // Before the gate, which whoever made the constant needs to go on.
    pool::waits(&worker().heap);
    let held = AWAITS.lock();
    // [`end`] stores first and takes the gate next, so a flag seen awaited
    // under the gate is one whose wake is still to come.
    while f.load(Relaxed) == AWAITED
        || f.compare_exchange(BEING_MADE, AWAITED, Relaxed, Relaxed)
            .is_ok()
    {
        held.wait();
    }
}

/// Whoever [`begin`] told to make the constant whose flag is `f` stored its
/// value when `made`. Else the initializer trapped, and the next to read the
/// constant makes it.
pub(crate) fn end(f: &AtomicU8, made: bool) {
    let now = if made { MADE } else { NOT_MADE };
    let was = races::atomic(|| f.swap(now, Release));
    if was == AWAITED {
        AWAITS.lock().wake_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::threads::{Meeting, at_once};
    use core::cell::UnsafeCell;
    use core::sync::atomic::AtomicUsize;

    /// A constant as the emitted module has it: its flag, and its value,
    /// which only the flag orders.
    struct Constant {
        flag: AtomicU8,
        value: UnsafeCell<[usize; 8]>,
        /// How often its initializer began and how often it trapped.
        begun: AtomicUsize,
        trapped: AtomicUsize,
        /// How many readers got the whole value.
        right: AtomicUsize,
    }

    // SAFETY: `value` is written by the one that makes it and read once the
    // flag says made.
    unsafe impl Sync for Constant {}

    impl Constant {
        fn new() -> Constant {
            Constant {
                flag: AtomicU8::new(NOT_MADE),
                value: UnsafeCell::new([0; 8]),
                begun: AtomicUsize::new(0),
                trapped: AtomicUsize::new(0),
                right: AtomicUsize::new(0),
            }
        }

        /// What the emitted reader does, with an initializer that traps the
        /// first `traps` times and else gives `n` eight times.
        fn read(&self, n: usize, traps: usize) {
            while self.flag.load(Acquire) != MADE {
                if !begin(&self.flag) {
                    continue;
                }
                let trapped = self.begun.fetch_add(1, Relaxed) < traps;
                std::thread::yield_now();
                if trapped {
                    self.trapped.fetch_add(1, Relaxed);
                    return end(&self.flag, false);
                }
                // SAFETY: no other reader makes it or reads it yet.
                unsafe { self.value.get().write([n; 8]) };
                end(&self.flag, true);
            }
            // SAFETY: made, and not written again.
            let got = unsafe { self.value.get().read() };
            self.right.fetch_add(usize::from(got == [n; 8]), Relaxed);
        }

        /// How often its initializer began and trapped, and how many readers
        /// got the value.
        fn seen(self) -> (usize, usize, usize) {
            assert_eq!(self.flag.into_inner(), MADE);
            (
                self.begun.into_inner(),
                self.trapped.into_inner(),
                self.right.into_inner(),
            )
        }
    }

    /// Many new constants, each read by `readers` threads at once.
    fn read_at_once(readers: usize, traps: usize) -> Vec<Constant> {
        let constants: Vec<Constant> = (0..2_000).map(|_| Constant::new()).collect();
        let all = Meeting::new(readers);
        at_once(readers, |_| {
            for (i, c) in constants.iter().enumerate() {
                all.wait(i + 1);
                c.read(i + 1, traps);
            }
        });
        constants
    }

    #[test]
    fn two_readers_of_one_constant_make_it_once() {
        for (i, c) in read_at_once(2, 0).into_iter().enumerate() {
            assert_eq!(c.seen(), (1, 0, 2), "constant {i}");
        }
    }

    /// The trap is its reader's alone; the next reader makes the constant.
    #[test]
    fn a_constant_whose_initializer_traps_is_made_by_the_next_reader() {
        for (i, c) in read_at_once(3, 1).into_iter().enumerate() {
            assert_eq!(c.seen(), (2, 1, 2), "constant {i}");
        }
    }

    #[test]
    fn a_sleeping_reader_wakes_when_the_constant_is_made() {
        let c = Constant::new();
        assert!(begin(&c.flag));
        at_once(2, |i| {
            if i == 0 {
                return c.read(7, 0);
            }
            let began = std::time::Instant::now();
            while c.flag.load(Relaxed) != AWAITED {
                assert!(began.elapsed().as_secs() < 20, "the reader sleeps");
                std::thread::yield_now();
            }
            // SAFETY: this test is making it.
            unsafe { c.value.get().write([7; 8]) };
            end(&c.flag, true);
        });
        assert_eq!(c.seen(), (0, 0, 1), "the reader made none");
    }
}
