//! The scheduler's lock (design 997, choice 3): a [`Lock`] that a worker which
//! has taken it many times in a row owns, and from then on takes and lets go
//! with plain stores. A read-modify-write costs some 20 cycles on x86-64, and
//! a program whose tasks pass values takes this lock a few times for each,
//! mostly on one worker.
//!
//! A worker that finds another the owner first takes the [`Lock`], which the
//! owner no longer does, and then ends the ownership ([`Biased::revoke`]).
//! The owner says that it is inside and then looks whether it still owns the
//! lock; the other says that it no longer does and then looks whether it is
//! inside. One of them sees the other's store, provided that each has made its
//! own before it looks. The other has the host see to that for both, with
//! `membarrier`, so that the owner pays for no fence. That costs the other a
//! few microseconds, at most once in [`STREAK`] holds.
//!
//! Only Linux has that call. Elsewhere, or where the host refuses it, nobody
//! owns the lock and it is a [`Lock`] as any other.

use crate::gate::Gate;
use crate::lock::Lock;
use core::ptr::{from_ref, null_mut};
use core::sync::atomic::{
    AtomicBool, AtomicPtr, AtomicU32,
    Ordering::{self, Acquire, Relaxed, Release},
    compiler_fence,
};

/// How many times in a row a worker takes the lock before it owns it. A debug
/// build and the unit tests change owners often.
const STREAK: u32 = if cfg!(any(agl_audit, test)) { 20 } else { 1000 };

/// How often one that ends an ownership looks before it sleeps.
const TRIES: u32 = 100;

/// Whether [`barrier`] works here, from [`offer`] on.
static OFFERED: AtomicBool = AtomicBool::new(false);

/// Asked at each hold, so elsewhere than on Linux it costs nothing.
#[inline(always)]
fn offered() -> bool {
    cfg!(target_os = "linux") && OFFERED.load(Relaxed)
}

/// Lets workers own the lock, if the host has what that takes. Called by the
/// only worker there is, before it makes a second. Not again if the host
/// refuses: a worker that took the lock without [`Biased::took`], as nobody
/// could own it when it asked, would not see that another owns it since.
pub(crate) fn offer() {
    if host::register() {
        OFFERED.store(true, Relaxed);
    }
}

/// Every other thread of the program has made its stores before this one goes
/// on, and does its later loads after what this one has stored.
fn barrier() {
    let done = host::barrier();
    #[cfg(test)]
    assert!(done);
    #[cfg(not(test))]
    if !done {
        crate::sched::run::internal(b"the host refused a memory barrier");
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod host {
    unsafe extern "C" {
        fn syscall(number: i64, ...) -> i64;
    }

    const MEMBARRIER: i64 = if cfg!(target_arch = "x86_64") {
        324
    } else {
        283
    };
    /// `MEMBARRIER_CMD_PRIVATE_EXPEDITED`, and the one that readies it.
    const BARRIER: i64 = 1 << 3;
    const REGISTER: i64 = 1 << 4;

    pub(super) fn register() -> bool {
        // SAFETY: a system call that touches no memory of the program's.
        unsafe { syscall(MEMBARRIER, REGISTER, 0i64, 0i64) == 0 }
    }

    pub(super) fn barrier() -> bool {
        // SAFETY: as above.
        unsafe { syscall(MEMBARRIER, BARRIER, 0i64, 0i64) == 0 }
    }
}

#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
mod host {
    pub(super) fn register() -> bool {
        false
    }

    pub(super) fn barrier() -> bool {
        false
    }
}

/// What a worker has of its own here.
pub(crate) struct Seat {
    /// Whether it has the lock as its owner, or is looking whether it is. Its
    /// own, not the lock's: one that comes late, no longer the owner, must
    /// not say of the next owner that it left.
    inside: AtomicBool,
}

impl Seat {
    pub(crate) const fn new() -> Seat {
        Seat {
            inside: AtomicBool::new(false),
        }
    }
}

pub(crate) struct Biased {
    lock: Lock,
    /// Null for none. A worker makes itself the owner, and another ends that,
    /// each while it holds `lock`.
    owner: AtomicPtr<Seat>,
    /// Whoever has the lock uses these: the owner, where it has it as such,
    /// else null; who had it last through `lock`, and how many times in a row.
    inside: AtomicPtr<Seat>,
    last: AtomicPtr<Seat>,
    streak: AtomicU32,
    /// Where one that ends an ownership waits for the owner to leave.
    left: Gate,
}

/// A [`Biased`] lock held, until this is dropped.
pub(crate) struct Held<'a>(&'a Biased);

impl Biased {
    pub(crate) const fn new() -> Biased {
        Biased {
            lock: Lock::new(),
            owner: AtomicPtr::new(null_mut()),
            inside: AtomicPtr::new(null_mut()),
            last: AtomicPtr::new(null_mut()),
            streak: AtomicU32::new(0),
            left: Gate::new(),
        }
    }

    /// `seat` gives the calling worker's, which lasts as long as the lock. It
    /// is not asked where nobody may own the lock.
    #[inline(always)]
    pub(crate) fn lock<'a>(&'a self, seat: impl FnOnce() -> &'a Seat) -> Held<'a> {
        if offered() {
            let me = seat();
            if self.is_owner(me) && self.enter(me) {
                self.inside.store(from_ref(me).cast_mut(), Relaxed);
            } else {
                core::mem::forget(self.lock.lock());
                self.took(me);
            }
        } else {
            core::mem::forget(self.lock.lock());
        }
        Held(self)
    }

    /// The hold that the calling worker has, but forgot with the stack that it
    /// left.
    ///
    /// # Safety
    /// The worker holds the lock, and nothing on it has the [`Held`].
    #[inline]
    pub(crate) unsafe fn adopt(&self) -> Held<'_> {
        Held(self)
    }

    #[inline(always)]
    fn is_owner(&self, me: &Seat) -> bool {
        core::ptr::eq(self.owner.load(Relaxed), me)
    }

    /// `me`, the owner a moment ago, goes inside if it still is.
    #[inline(always)]
    fn enter(&self, me: &Seat) -> bool {
        me.inside.store(true, Relaxed);
        // The host's barrier makes a fence of it.
        compiler_fence(Ordering::SeqCst);
        if self.is_owner(me) {
            return true;
        }
        self.leave(me);
        false
    }

    /// `me` is inside no more. Whoever ended its ownership may sleep till then.
    #[inline(always)]
    fn leave(&self, me: &Seat) {
        me.inside.store(false, Release);
        compiler_fence(Ordering::SeqCst);
        if !self.is_owner(me) {
            self.let_in();
        }
    }

    #[cold]
    #[inline(never)]
    fn let_in(&self) {
        self.left.lock().wake_all();
    }

    /// `me` just took `lock`, and has all of this once an owner left.
    #[inline(never)]
    fn took(&self, me: &Seat) {
        let owner = self.owner.load(Relaxed);
        if !owner.is_null() {
            self.revoke(owner);
        }
        let me = from_ref(me).cast_mut();
        if self.last.load(Relaxed) != me {
            self.last.store(me, Relaxed);
            self.streak.store(0, Relaxed);
        }
        let n = self.streak.load(Relaxed) + 1;
        if n < STREAK {
            self.streak.store(n, Relaxed);
        } else {
            self.streak.store(0, Relaxed);
            // From its next hold on. This one is `lock`'s.
            self.owner.store(me, Relaxed);
        }
    }

    /// `owner` owns the lock no more, and is not inside.
    #[cold]
    fn revoke(&self, owner: *mut Seat) {
        self.owner.store(null_mut(), Relaxed);
        barrier();
        // SAFETY: a worker lasts, and its seat with it.
        let owner = unsafe { &*owner };
        for _ in 0..TRIES {
            if !owner.inside.load(Acquire) {
                return;
            }
            core::hint::spin_loop();
        }
        let gate = self.left.lock();
        while owner.inside.load(Acquire) {
            gate.wait();
        }
    }
}

impl Drop for Held<'_> {
    #[inline(always)]
    fn drop(&mut self) {
        let lock = self.0;
        if cfg!(target_os = "linux") {
            // SAFETY: null or the seat that `Biased::lock` was given, which
            // lasts as long as the lock.
            if let Some(me) = unsafe { lock.inside.load(Relaxed).as_ref() } {
                lock.inside.store(null_mut(), Relaxed);
                return lock.leave(me);
            }
        }
        // SAFETY: `Biased::lock` took it, and forgot it.
        drop(unsafe { lock.lock.adopt() });
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::worker::threads::at_once;
    use core::cell::UnsafeCell;
    use core::sync::atomic::AtomicUsize;

    #[test]
    fn a_seat_that_took_the_lock_often_owns_it_from_the_next_time_on() {
        let (b, a, c) = (Biased::new(), Seat::new(), Seat::new());
        let hold = |s| drop(b.lock(|| s));
        offer();
        assert!(OFFERED.load(Relaxed), "this host has no membarrier");
        for _ in 1..STREAK {
            assert!(!b.is_owner(&a));
            hold(&a);
        }
        hold(&a);
        assert!(b.is_owner(&a));
        let held = b.lock(|| &a);
        assert!(b.inside.load(Relaxed) == from_ref(&a).cast_mut() && a.inside.load(Relaxed));
        drop(held);
        assert!(b.inside.load(Relaxed).is_null() && !a.inside.load(Relaxed));
        // One that owns nothing ends that, and starts to count.
        hold(&c);
        assert!(b.owner.load(Relaxed).is_null());
        for _ in 1..STREAK {
            hold(&c);
        }
        assert!(b.is_owner(&c));
    }

    /// A worker that saw itself the owner, then slept while another became it,
    /// and then goes on: it has to go through the lock, and leaves the owner's
    /// hold as it is.
    #[test]
    fn an_owner_of_long_ago_does_not_open_the_lock_that_another_holds() {
        let (b, late, c) = (Biased::new(), Seat::new(), Seat::new());
        b.owner.store(from_ref(&c).cast_mut(), Relaxed);
        offer();
        let held = b.lock(|| &c);
        assert!(!b.enter(&late));
        assert!(!late.inside.load(Relaxed));
        assert!(c.inside.load(Relaxed), "`c` still holds the lock");
        drop(held);
    }

    struct Guarded(Biased, UnsafeCell<(usize, usize)>);
    // SAFETY: the lock guards the numbers.
    unsafe impl Sync for Guarded {}

    /// Each has it for long enough to own it, and some are then stopped
    /// inside, or between two holds: nobody else gets in, and nobody waits
    /// in vain.
    #[test]
    fn what_eight_threads_add_as_they_own_the_lock_by_turns_is_all_there() {
        const THREADS: usize = 8;
        const EACH: usize = 40_000;
        offer();
        assert!(OFFERED.load(Relaxed), "this host has no membarrier");
        let g = Guarded(Biased::new(), UnsafeCell::new((0, 0)));
        let shared = &g;
        let seats = [const { Seat::new() }; THREADS];
        at_once(THREADS, |t| {
            for i in 0..EACH {
                let held = shared.0.lock(|| &seats[t]);
                // SAFETY: under the lock.
                let n = unsafe { &mut *shared.1.get() };
                n.0 += 1;
                n.1 += usize::from(!shared.0.inside.load(Relaxed).is_null());
                if (i + t).is_multiple_of(997) {
                    std::thread::yield_now();
                }
                n.0 += 1;
                drop(held);
                if i.is_multiple_of(101) {
                    std::thread::yield_now();
                }
            }
        });
        let (n, owned) = g.1.into_inner();
        assert_eq!(n, 2 * THREADS * EACH);
        assert!(owned > 0, "nobody ever owned it");
    }

    /// One thread takes the lock all the time and so owns it again and again,
    /// and another ends that each time. Without the host's barrier both are
    /// inside now and then, as the owner's store is seen late.
    #[test]
    fn an_owner_and_the_one_that_ends_its_ownership_are_never_both_inside() {
        const TIMES: usize = 20_000;
        offer();
        let g = Guarded(Biased::new(), UnsafeCell::new((0, 0)));
        let shared = &g;
        let seats = [const { Seat::new() }; 2];
        let done = AtomicBool::new(false);
        let holds = [const { AtomicUsize::new(0) }; 2];
        at_once(2, |t| {
            let mut n = 0;
            while if t == 0 {
                !done.load(Relaxed)
            } else {
                n < TIMES
            } {
                let held = shared.0.lock(|| &seats[t]);
                let at = shared.1.get().cast::<usize>();
                // SAFETY: under the lock. Volatile, so that the two are apart.
                unsafe { at.write_volatile(at.read_volatile() + 1) };
                drop(held);
                n += 1;
                // Long enough for the other to own it.
                for _ in 0..300 * t {
                    core::hint::spin_loop();
                }
            }
            holds[t].store(n, Relaxed);
            done.store(true, Relaxed);
        });
        let all: usize = holds.iter().map(|n| n.load(Relaxed)).sum();
        assert_eq!(g.1.into_inner().0, all);
    }

    /// One that wants the lock sleeps while the owner is inside, and wakes
    /// as it leaves.
    #[test]
    fn a_thread_waits_for_an_owner_that_stays_inside() {
        offer();
        let g = Guarded(Biased::new(), UnsafeCell::new((0, 0)));
        let shared = &g;
        let seats = [const { Seat::new() }; 2];
        let inside = AtomicBool::new(false);
        at_once(2, |t| {
            if t == 0 {
                while !shared.0.is_owner(&seats[0]) {
                    drop(shared.0.lock(|| &seats[0]));
                }
                let _held = shared.0.lock(|| &seats[0]);
                inside.store(true, Relaxed);
                std::thread::sleep(std::time::Duration::from_millis(50));
                // SAFETY: under the lock.
                unsafe { (*shared.1.get()).0 = 1 };
            } else {
                while !inside.load(Relaxed) {
                    std::thread::yield_now();
                }
                let _held = shared.0.lock(|| &seats[1]);
                // SAFETY: under the lock.
                assert_eq!(unsafe { (*shared.1.get()).0 }, 1);
            }
        });
    }
}
