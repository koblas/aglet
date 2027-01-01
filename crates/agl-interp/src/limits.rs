//! The interpreter's resource limits (DOC-SPEC 15, "Interpreter"; DOC-SPEC
//! 9, `StackOverflow` and `OutOfMemory`; design note 035).
//!
//! Three limits keep every run clean: a call depth, a share of the host
//! stack, and a heap budget. Each is checked before the host could fail, so
//! a program that passes one traps instead of ending the process.

use std::sync::atomic::{AtomicU64, Ordering};

/// The stack the caller must run the interpreter on: the evaluator
/// recurses over the program's tree, and [`Limits::stack`] is a share of
/// this.
pub const STACK_SIZE: usize = 1 << 30;

/// The limits one run enforces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Calls on the frame stack at once; one more traps `StackOverflow`.
    pub calls: usize,
    /// Bytes of host stack the evaluator may use below where the run
    /// began; past them it traps `StackOverflow`.
    pub stack: usize,
    /// Bytes of heap a test may hold beyond what was live when it began;
    /// past them it traps `OutOfMemory`.
    pub heap: usize,
    /// Evaluation steps one constant's initializer may take at compile
    /// time; past them it stops with [`Exceeded::Steps`], E0262, which is
    /// not a trap. `None` for tests, which run as long as they run.
    pub steps: Option<u64>,
    /// Evaluation steps one test may take, counted across all its tasks;
    /// past them it stops, not as a trap (decision TL-13).
    pub test_steps: u64,
}

impl Limits {
    /// The defaults (decision TL-1).
    pub const DEFAULT: Limits = Limits {
        calls: 50_000,
        stack: STACK_SIZE - (64 << 20),
        heap: 512 << 20,
        steps: None,
        test_steps: TEST_STEPS,
    };

    /// The limits of compile-time evaluation: a test's, and the step
    /// budget of decision TL-7.
    pub const COMPILE_TIME: Limits = Limits {
        steps: Some(COMPILE_TIME_STEPS),
        ..Limits::DEFAULT
    };
}

/// The compile-time evaluation budget, in evaluation steps (decision
/// TL-7): each expression the interpreter evaluates, and each item a
/// sequence yields, is one step.
pub const COMPILE_TIME_STEPS: u64 = 100_000_000;

/// A test's step budget (decision TL-13): far above the heaviest test of
/// the conformance suite, about 37 million steps, and never wall time, so
/// a test that spins stops at the same step on every host.
pub const TEST_STEPS: u64 = 1_000_000_000;

impl Default for Limits {
    fn default() -> Self {
        Limits::DEFAULT
    }
}

/// Counts the process's live heap bytes, so every program that links the
/// interpreter (`agl`, and `agl check`'s callers in process) enforces the
/// same heap limit (decision TL-3). It sets no limit of its own: the
/// interpreter traps `OutOfMemory` before the host would refuse.
///
/// The count is the whole process's: two runs on parallel threads charge
/// each other. `agl` runs one at a time; an in-process caller that runs
/// several at once must expect a run near the limit to trap early. A
/// per-thread count needs an allocator of our own, which `unsafe_code =
/// "forbid"` rules out.
#[global_allocator]
static HEAP: cap::Cap<std::alloc::System> = cap::Cap::new(std::alloc::System, usize::MAX);

/// The live heap bytes of the process, less what return traces hold:
/// DOC-SPEC 9 says recording a trace never allocates, so trace storage
/// never brings a run nearer `OutOfMemory` (decision TR-8).
pub fn heap_now() -> usize {
    HEAP.allocated().saturating_sub(crate::trace::live_bytes())
}

/// An address on the current thread's stack: the stack grows down from
/// where a run began, so the difference is how much of it the run uses.
#[inline(never)]
pub(crate) fn stack_mark() -> usize {
    let here = 0u8;
    std::hint::black_box(std::ptr::addr_of!(here)) as usize
}

/// Counts evaluation steps against [`Limits::test_steps`]: those of one test
/// across its tasks (decision TL-13), or those of one run of a `t.forall`
/// body, a contract or a law (design 1091, GI-7). Each task of the test
/// holds the meter of what it runs for; only the one with the baton counts.
#[derive(Debug, Default)]
pub(crate) struct Meter {
    steps: AtomicU64,
    /// Whether it counts one run, not the whole test.
    pub(crate) run: bool,
    /// Whether that run is a far one (GI-8).
    pub(crate) far: bool,
}

impl Meter {
    /// The meter of a run that has taken `steps` already.
    pub(crate) fn of_run(steps: u64, far: bool) -> Meter {
        Meter {
            steps: AtomicU64::new(steps),
            run: true,
            far,
        }
    }

    pub(crate) fn steps(&self) -> u64 {
        self.steps.load(Ordering::Relaxed)
    }

    pub(crate) fn set(&self, steps: u64) {
        self.steps.store(steps, Ordering::Relaxed);
    }

    /// Counts `n` more steps: how many there are now.
    pub(crate) fn add(&self, n: u64) -> u64 {
        // No other task runs, so nothing comes between the two.
        let steps = self.steps().saturating_add(n);
        self.set(steps);
        steps
    }
}

/// One of the resource traps, before it is placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exceeded {
    Stack,
    Heap,
    /// The compile-time step budget ran out.
    Steps,
}

/// Where a run began, and the limits it runs under.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Budget {
    pub(crate) limits: Limits,
    stack_base: usize,
    heap_base: usize,
    /// Steps taken since the run began.
    steps: u64,
    /// What the run's live spawned tasks hold, counted with the heap: each
    /// one's fixed charge and the host stack it touched past the floor,
    /// held until it ends (`Sched::charged`; decisions TK-13, TK-13a).
    pub(crate) stacks: usize,
}

impl Budget {
    /// A budget measured from here and now.
    pub(crate) fn start(limits: Limits) -> Budget {
        Budget {
            limits,
            stack_base: stack_mark(),
            heap_base: heap_now(),
            steps: 0,
            stacks: 0,
        }
    }

    /// The same budget for a task on another thread, whose host stack is
    /// `stack` bytes: its stack is measured from here, and its share is
    /// at most that stack less a margin.
    pub(crate) fn rebased(mut self, stack: usize) -> Budget {
        self.stack_base = stack_mark();
        self.limits.stack = self.limits.stack.min(stack.saturating_sub(32 << 20));
        self
    }

    /// Bytes of host stack in use below where the run began.
    pub(crate) fn depth(&self) -> usize {
        self.stack_base.abs_diff(stack_mark())
    }

    /// Counts one evaluation step and checks every limit.
    pub(crate) fn step(&mut self) -> Option<Exceeded> {
        self.steps = self.steps.saturating_add(1);
        if self.limits.steps.is_some_and(|max| self.steps > max) {
            return Some(Exceeded::Steps);
        }
        self.check()
    }

    /// Steps taken so far, and a way to put them back: a constant
    /// evaluated while another is gets a count of its own.
    pub(crate) fn steps(&self) -> u64 {
        self.steps
    }

    pub(crate) fn set_steps(&mut self, steps: u64) {
        self.steps = steps;
    }

    /// Whether the run has passed its stack or heap limit.
    pub(crate) fn check(&self) -> Option<Exceeded> {
        if self.depth() > self.limits.stack {
            return Some(Exceeded::Stack);
        }
        if self.heap_used() > self.limits.heap {
            return Some(Exceeded::Heap);
        }
        None
    }

    /// Heap bytes the process holds beyond the run's start.
    fn heap_used(&self) -> usize {
        heap_now()
            .saturating_sub(self.heap_base)
            .saturating_add(self.stacks)
    }

    /// Heap bytes the run may still allocate.
    pub(crate) fn left(&self) -> usize {
        self.limits.heap.saturating_sub(self.heap_used())
    }

    /// Whether `n` more items of `item` bytes each fit the heap limit.
    pub(crate) fn fits(&self, n: usize, item: usize) -> bool {
        n.checked_mul(item.max(1))
            .and_then(|bytes| bytes.checked_add(self.heap_used()))
            .is_some_and(|total| total <= self.limits.heap)
    }
}

/// `bytes` as people read a limit: `512 MiB`.
pub(crate) fn show_bytes(bytes: usize) -> String {
    if bytes >= 1 << 20 && bytes.is_multiple_of(1 << 20) {
        format!("{} MiB", bytes >> 20)
    } else {
        format!("{bytes} bytes")
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::{Mutex, MutexGuard};

    /// The heap counter is the process's: a test that holds 2 MiB would
    /// push every other test's budget past `TINY`'s heap. The tests that
    /// read it run one at a time.
    static HEAP: Mutex<()> = Mutex::new(());

    pub(crate) fn heap_lock() -> MutexGuard<'static, ()> {
        HEAP.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    const TINY: Limits = Limits {
        calls: 50,
        stack: 64 << 10,
        heap: 1 << 20,
        steps: Some(10),
        test_steps: 10,
    };

    #[test]
    fn a_step_past_the_budget_is_reported() {
        let _heap = heap_lock();
        let mut b = Budget::start(TINY);
        for _ in 0..10 {
            assert_eq!(b.step(), None);
        }
        assert_eq!(b.step(), Some(Exceeded::Steps));
        let unbounded = Limits {
            steps: None,
            ..TINY
        };
        let mut b = Budget::start(unbounded);
        b.set_steps(u64::MAX);
        assert_eq!(b.step(), None);
    }

    #[test]
    fn sizes_past_the_heap_or_past_usize_do_not_fit() {
        let _heap = heap_lock();
        let b = Budget::start(TINY);
        assert!(b.fits(1000, 16));
        assert!(!b.fits(1 << 20, 2));
        assert!(!b.fits(usize::MAX, 2));
        assert!(b.left() <= TINY.heap);
    }

    #[test]
    fn a_live_allocation_passes_the_heap_limit() {
        let _heap = heap_lock();
        let b = Budget::start(TINY);
        assert_eq!(b.check(), None);
        let held = vec![0u8; 2 << 20];
        assert_eq!(b.check(), Some(Exceeded::Heap));
        drop(held);
    }

    #[test]
    fn deep_recursion_passes_the_stack_limit() {
        fn down(b: &Budget, n: u32) -> Option<Exceeded> {
            let pad = std::hint::black_box([0u8; 512]);
            match b.check() {
                Some(e) => Some(e),
                None if n == 0 => None,
                None => down(b, n - 1).or(std::hint::black_box(pad).first().and(None)),
            }
        }
        let _heap = heap_lock();
        let b = Budget::start(TINY);
        assert_eq!(down(&b, 4), None);
        assert_eq!(down(&b, 1_000), Some(Exceeded::Stack));
    }

    #[test]
    fn limits_read_in_mebibytes() {
        assert_eq!(show_bytes(512 << 20), "512 MiB");
        assert_eq!(show_bytes(1000), "1000 bytes");
    }
}
