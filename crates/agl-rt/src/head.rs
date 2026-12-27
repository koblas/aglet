//! What a task has of its own while it runs (design 997, choice 2): its
//! shadow stack, its pending trap and the like, in the top bytes of the
//! task's own stack. A stack is a power of two long and aligned to its
//! length, so any address in it gives its [`Head`]: a switch copies nothing,
//! and code may keep the address over one.
//!
//! Only code that runs on such a stack may ask for the head. A signal
//! handler and the poller's helper threads run on others. A debug build ends
//! the program when a thread that is no worker asks.

use crate::TrapData;
#[cfg(all(agl_counts, not(test)))]
use crate::count::ledger::Ledger;
#[cfg(not(test))]
use crate::free;
use crate::par::Turn;
use crate::worker::Worker;
use core::cell::Cell;
use core::mem::{offset_of, size_of};
use core::ptr::{null, null_mut};
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};

/// The state of the task on one stack. Emitted code reads and writes
/// `frames`, `passes` and `exc` itself, at offsets from the stack's end
/// (`agl-llvm`'s `head_of_a_task`): keep the two in step.
#[repr(C, align(16))]
pub(crate) struct Head {
    /// The counted objects that are its own. First, as not every build
    /// has it and the offsets from the end are the same in every build.
    #[cfg(all(agl_counts, not(test)))]
    pub(crate) ledger: Ledger,
    /// The trap it reported last, if any.
    pub(crate) report: Cell<Report>,
    /// How many of its frames lie under the constant's initializer it runs,
    /// 0 outside one: the `calls` limit counts from here.
    pub(crate) base: Cell<usize>,
    /// The seed of a table it makes now ([`crate::table`]).
    pub(crate) seed: Cell<u64>,
    /// The `Locked.with` bodies and constants' initializers under way in it
    /// ([`crate::sched::hold`]).
    pub(crate) held: Cell<u32>,
    /// Set by a callback thunk that caught a trap; the runtime call that
    /// called it returns at once and its compiled caller raises again.
    pub(crate) pending: Cell<bool>,
    /// The worker that runs it, written each time it resumes
    /// ([`crate::worker::worker`]).
    pub(crate) worker: AtomicPtr<Worker>,
    /// What it does for a `par_map`, while it runs an item: in the frame of
    /// what called the item, or null.
    pub(crate) turn: Cell<*const Turn>,
    /// How many entries its shadow stack has room for.
    room: Cell<usize>,
    exc: Exc,
    /// The passes of its loops that no strip check counted yet.
    passes: Cell<u32>,
    pub(crate) frames: Frames,
}

/// A shadow stack: one location index per open frame, the task's first. It
/// grows on demand, up to the `calls` limit.
#[repr(C)]
pub(crate) struct Frames {
    pub(crate) stack: Cell<*mut i32>,
    /// How many frames may be open before the runtime has to look: as many as
    /// `stack` has room for ([`Head::set_room`]), or 0, which any thread may
    /// store (`crate::par`).
    pub(crate) cap: AtomicUsize,
    /// How many frames are open.
    pub(crate) depth: Cell<usize>,
}

/// The one exception a task's traps throw (design 712): its class, then room
/// for any unwinder's private words. It has no payload: the report is written
/// at the raise.
#[repr(C, align(16))]
struct Exc {
    class: Cell<u64>,
    private: [Cell<u64>; 7],
}

/// The class of the exception a trap throws. Which one does not matter, as
/// nothing but a trap unwinds.
const EXC_CLASS: u64 = 0x4845_171D_21AF_1241;

const _: () = {
    const END: usize = size_of::<Head>();
    assert!(
        END == if cfg!(all(agl_counts, not(test))) {
            192
        } else {
            176
        }
    );
    assert!(offset_of!(Head, exc) == END - 96);
    assert!(offset_of!(Head, passes) == END - 32);
    assert!(offset_of!(Head, frames) == END - 24);
    assert!(offset_of!(Frames, cap) == 8 && offset_of!(Frames, depth) == 16);
};

impl Head {
    /// That of a task that has not run, whose tables hash under `seed`.
    pub(crate) const fn new(seed: u64) -> Head {
        Head {
            #[cfg(all(agl_counts, not(test)))]
            ledger: Ledger::new(),
            report: Cell::new(Report::NONE),
            base: Cell::new(0),
            seed: Cell::new(seed),
            held: Cell::new(0),
            pending: Cell::new(false),
            worker: AtomicPtr::new(null_mut()),
            turn: Cell::new(null()),
            room: Cell::new(0),
            exc: Exc {
                class: Cell::new(EXC_CLASS),
                private: [const { Cell::new(0) }; 7],
            },
            passes: Cell::new(0),
            frames: Frames {
                stack: Cell::new(null_mut()),
                cap: AtomicUsize::new(0),
                depth: Cell::new(0),
            },
        }
    }

    /// How many entries its shadow stack has room for.
    pub(crate) fn room(&self) -> usize {
        self.room.get()
    }

    /// Its shadow stack has room for `n` entries now, so its calls open frames
    /// up to there. But when the item it runs is given up they still look
    /// first. Whoever gives it up stores that and then closes the room, and
    /// here the room is stored first and that read after it. All four are
    /// sequentially consistent, so one of the two sees the other.
    pub(crate) fn set_room(&self, n: usize) {
        self.room.set(n);
        self.frames.cap.store(n, Ordering::SeqCst);
        if self.past() {
            self.frames.cap.store(0, Ordering::SeqCst);
        }
    }

    /// Whether it runs an item of a `par_map` that `map` never reaches, and
    /// is to raise with no report where it can.
    pub(crate) fn past(&self) -> bool {
        // SAFETY: null, or the turn of a frame that is still open.
        unsafe { self.turn.get().as_ref() }.is_some_and(Turn::past)
    }

    /// The next count of a loop's passes asks the runtime.
    #[cfg(not(test))]
    pub(crate) fn ask_soon(&self) {
        self.passes.set(1 << 31);
    }

    /// Its loops count their passes from zero.
    #[cfg(not(test))]
    pub(crate) fn ask_anew(&self) {
        self.passes.set(0);
    }

    /// Calls count from zero, as in an initializer under `agl run`, on top
    /// of the frames open, which a trap's trace still shows. Gives the base
    /// that was.
    pub(crate) fn calls_fresh(&self) -> usize {
        self.base.replace(self.frames.depth.get())
    }

    /// Closes the frames opened since [`Head::calls_fresh`]; calls count
    /// from `base` again, under `limit`. The stack may have grown past what
    /// `base` allows: the room comes down to it, so that a call past the limit
    /// still finds none. The block keeps its size until it next grows.
    pub(crate) fn calls_back(&self, base: usize, limit: usize) {
        self.frames.depth.set(self.base.replace(base));
        self.set_room(self.room().min(base.saturating_add(limit)));
    }

    /// The task has ended: frees its shadow stack and gives its report.
    #[cfg(not(test))]
    pub(crate) fn end(&self) -> Report {
        // SAFETY: null or a block `realloc` returned, freed once.
        unsafe { free(self.frames.stack.replace(null_mut()).cast()) };
        self.set_room(0);
        self.frames.depth.set(0);
        self.report.replace(Report::NONE)
    }
}

/// A trap reported and not yet raised to its end.
#[derive(Clone, Copy)]
pub(crate) struct Report {
    /// Its text (BK-33): `len` bytes of a `cap`-byte block, written to
    /// stderr only when `main` ends.
    pub(crate) text: *mut u8,
    pub(crate) len: usize,
    pub(crate) cap: usize,
    /// The trap as data, or null: `isolate` builds its `Trap` from it
    /// (design 734).
    pub(crate) trap: *mut TrapData,
}

impl Report {
    pub(crate) const NONE: Report = Report {
        text: null_mut(),
        len: 0,
        cap: 0,
        trap: null_mut(),
    };

    /// Frees it: nothing will raise it.
    #[cfg(not(test))]
    pub(crate) fn drop(self) {
        // SAFETY: each null or a block the runtime allocated, freed once:
        // whoever held the report held it alone.
        unsafe {
            free(self.text);
            free(self.trap.cast());
        }
    }

    /// Makes it the running task's, whose own (there is none while it runs
    /// code that can raise) is dropped: a re-raise of a task's trap (TK-6,
    /// TK-7) writes nothing of its own.
    #[cfg(not(test))]
    pub(crate) fn raise_again(self) {
        head().report.replace(self).drop();
    }
}

/// Where the head is of the stack that address `at` lies in, if a stack is
/// `mask + 1` bytes long.
#[inline(always)]
pub(crate) fn head_at(at: usize, mask: usize) -> *mut Head {
    core::ptr::with_exposed_provenance_mut((at | mask) + 1 - size_of::<Head>())
}

/// Writes the head of a task that has not run at the top of `stack`, `len`
/// bytes long. What is below it is the task's to use.
///
/// # Safety
/// `stack` is a stack [`crate::stacks`] made, which nothing runs on.
pub(crate) unsafe fn lay(stack: *mut u8, len: usize, seed: u64) -> *mut Head {
    let h = head_at(stack.expose_provenance(), len - 1);
    // SAFETY: the caller's; the top of a stack is writable.
    unsafe { h.write(Head::new(seed)) };
    h
}

/// The running task's.
#[cfg(not(test))]
#[inline(always)]
pub(crate) fn head<'a>() -> &'a Head {
    #[cfg(agl_audit)]
    crate::worker::check_thread();
    // SAFETY: a constant the emitted module defines; and `lay` wrote the
    // head before anything ran on this stack.
    unsafe {
        let mask = crate::agl_stack_mask as usize;
        &*head_at(crate::arch::sp(), mask)
    }
}

/// The unit tests run on ordinary threads: each has a head of its own.
#[cfg(test)]
pub(crate) fn head<'a>() -> &'a Head {
    std::thread_local! {
        static HEAD: Head = const { Head::new(0) };
    }
    // SAFETY: it has no destructor, so it lasts as long as its thread, and
    // no test gives what this returns to another.
    HEAD.with(|h| unsafe { &*core::ptr::from_ref(h) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::arch;
    use crate::stacks::{map_stack, unmap_stack};

    const LEN: usize = 1 << 20;

    #[test]
    fn any_address_in_a_stack_gives_its_head() {
        let (low, mask) = (5 * LEN, LEN - 1);
        let top = 6 * LEN;
        let h = top - size_of::<Head>();
        for at in [low, low + 1, top - LEN / 2, h, top - 1] {
            assert_eq!(head_at(at, mask).addr(), h, "{at:x}");
        }
        assert_eq!(head_at(top, mask).addr(), h + LEN, "the next stack's");
        assert_eq!(head_at(low - 1, mask).addr(), low - size_of::<Head>());
    }

    /// What the task of the test below finds.
    struct Seen {
        main: *mut u8,
        task: *mut u8,
        head: usize,
        seed: u64,
        depth: usize,
    }

    extern "C" fn looks(arg: *mut u8) -> ! {
        let s: *mut Seen = arg.cast();
        loop {
            // SAFETY: `s` outlives every switch into this task, and `lay`
            // wrote the head of this stack.
            unsafe {
                let h = head_at(arch::sp(), LEN - 1);
                (*s).head = h.addr();
                (*s).seed = (*h).seed.get();
                (*h).frames.depth.set((*h).frames.depth.get() + 1);
                (*s).depth = (*h).frames.depth.get();
                arch::switch(&raw mut (*s).task, (*s).main);
            }
        }
    }

    #[test]
    fn a_task_finds_its_own_head_and_keeps_it_over_a_switch() {
        let mut runs = [7u64, 8].map(|seed| {
            let stack = map_stack(LEN).expect("a stack");
            let s = Box::into_raw(Box::new(Seen {
                main: null_mut(),
                task: null_mut(),
                head: 0,
                seed: 0,
                depth: 0,
            }));
            // SAFETY: a new stack.
            let h = unsafe { lay(stack, LEN, seed) };
            assert_eq!(h.addr() + size_of::<Head>(), stack.addr() + LEN);
            // SAFETY: the bytes below the head; `s` lives to the end.
            unsafe { (*s).task = arch::init_stack(h.cast(), looks, s.cast()) };
            (stack, s, h.addr(), seed)
        });
        for round in 1..4 {
            for (_, s, h, seed) in &runs {
                // SAFETY: each task was made or switched back from.
                unsafe {
                    arch::switch(&raw mut (**s).main, (**s).task);
                    assert_eq!(((**s).head, (**s).seed), (*h, *seed));
                    assert_eq!((**s).depth, round, "a count of its own");
                }
            }
        }
        for (stack, s, ..) in &mut runs {
            assert!(unmap_stack(*stack, LEN));
            // SAFETY: made above, dropped once.
            drop(unsafe { Box::from_raw(*s) });
        }
    }

    #[test]
    fn an_initializer_counts_calls_from_zero_and_gives_the_count_back() {
        let h = Head::new(0);
        let at = |cap, depth| {
            h.set_room(cap);
            h.frames.depth.set(depth);
        };
        let now = || {
            let cap = h.frames.cap.load(Ordering::Relaxed);
            assert_eq!(h.room(), cap);
            (cap, h.frames.depth.get(), h.base.get())
        };
        at(100, 60);
        let main = h.calls_fresh();
        assert_eq!((main, now()), (0, (100, 60, 60)));
        at(160, 150);
        let outer = h.calls_fresh();
        assert_eq!((outer, now()), (60, (160, 150, 150)));
        // Trapped with its frames open.
        at(250, 249);
        h.calls_back(60, 100);
        assert_eq!(now(), (160, 150, 60));
        h.calls_back(0, 100);
        assert_eq!(now(), (100, 60, 0), "no room past the limit");
        at(80, 70);
        h.calls_back(h.calls_fresh(), 100);
        assert_eq!(now(), (80, 70, 0), "a stack that did not grow");
    }
}
