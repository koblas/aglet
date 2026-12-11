//! The M:N scheduler: N worker threads, each with a local run queue and a
//! `runnext` slot, a global inject queue for wake-ups from outside the
//! workers, work stealing between workers, and a monitor thread that asks a
//! task to yield once it has held its worker for a whole time slice while
//! another task waits for that worker (D-72).
//!
//! Lock order (D-73): channel locks, in address order, then run-queue locks,
//! one at a time, then the idle mutex. The timer heap is never held with any
//! of them.

use super::arch;
use super::chan::Chan;
use super::lock::SpinLock;
use super::stack::Stack;
use super::trap;
use std::cell::{Cell, UnsafeCell};
use std::collections::VecDeque;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU8, AtomicU64, AtomicUsize, Ordering, fence};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

pub type Entry = unsafe extern "C-unwind" fn(*mut u8);

pub const MAX_ARMS: usize = 32;

pub struct Task {
    pub sp: *mut u8,
    pub stack: Stack,
    /// The top of the guard page: the lowest usable stack address, cached so
    /// the entry check makes no system call.
    pub stack_lo: usize,
    entry: Option<Entry>,
    arg: *mut u8,
    /// Set by the monitor when another task wants this task's worker. Read by
    /// the back-edge check in compiled loops and at every switch point.
    pub preempt: AtomicU8,
}

// SAFETY: a task is owned by exactly one place at a time (a run queue, a
// channel waiter, or the worker running it); it moves between threads only
// through those locked structures.
unsafe impl Send for Task {}

/// What the worker does on its own stack right after a task switches out.
/// Releasing a channel lock here, not on the task's stack, is what stops a
/// waker from resuming a task whose context is not saved yet.
pub enum Post {
    None,
    Unlock(*const Chan),
    UnlockMany([*const Chan; MAX_ARMS], usize),
    Yield,
    Finish,
}

pub struct Worker {
    sched_sp: UnsafeCell<*mut u8>,
    queue: SpinLock<VecDeque<*mut Task>>,
    /// Length of `queue`, readable without its lock (one counter per worker,
    /// not one shared cache line).
    qlen: AtomicUsize,
    runnext: AtomicPtr<Task>,
    current: AtomicPtr<Task>,
    schedtick: AtomicU64,
    post: UnsafeCell<Post>,
    rng: Cell<u64>,
}

// SAFETY: the UnsafeCell and Cell fields are only touched by the worker's own
// thread (and by tasks running on that thread); the rest are atomics or locks.
unsafe impl Sync for Worker {}
unsafe impl Send for Worker {}

pub struct Options {
    pub workers: usize,
    pub stack_len: usize,
    pub slice: Duration,
    pub overflow_handler: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            workers: 1,
            stack_len: env_usize("AGL_STACK_KIB", 256) * 1024,
            slice: Duration::from_micros(env_usize("AGL_SLICE_US", 1000) as u64),
            overflow_handler: false,
        }
    }
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

pub struct Runtime {
    workers: Box<[Worker]>,
    inject: SpinLock<VecDeque<*mut Task>>,
    live: AtomicUsize,
    /// Length of `inject`, readable without its lock.
    inject_len: AtomicUsize,
    n_idle: AtomicUsize,
    idle: Mutex<()>,
    idle_cv: Condvar,
    done: Mutex<bool>,
    done_cv: Condvar,
    shutdown: AtomicBool,
    pool: SpinLock<Vec<Box<Task>>>,
    stack_len: usize,
    pub stacks_mapped: AtomicUsize,
}

// SAFETY: the raw task pointers in the queues are only touched under their locks.
unsafe impl Sync for Runtime {}
unsafe impl Send for Runtime {}

static RT: AtomicPtr<Runtime> = AtomicPtr::new(ptr::null_mut());

pub fn rt() -> &'static Runtime {
    let p = RT.load(Ordering::Acquire);
    assert!(!p.is_null(), "no runtime is running");
    // SAFETY: RT points at a live Runtime from `run` until every worker joined.
    unsafe { &*p }
}

thread_local! {
    static CUR: Cell<*const Worker> = const { Cell::new(ptr::null()) };
}

/// The worker the calling code runs on, or null off the workers. Never
/// inlined: a task can move to another thread across a switch, so the TLS
/// address must be computed afresh after every switch.
#[inline(never)]
pub fn cur_worker() -> *const Worker {
    CUR.with(|c| c.get())
}

/// The task running on this thread, or null.
pub fn cur_task() -> *mut Task {
    let w = cur_worker();
    if w.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: w is this thread's live worker.
    unsafe { (*w).current.load(Ordering::Relaxed) }
}

/// Runs `entry(arg)` as the root task on a fresh runtime and returns when
/// every task has ended.
pub fn run(opts: Options, entry: Entry, arg: *mut u8) {
    let workers = (0..opts.workers.max(1))
        .map(|i| Worker {
            sched_sp: UnsafeCell::new(ptr::null_mut()),
            queue: SpinLock::new(VecDeque::new()),
            qlen: AtomicUsize::new(0),
            runnext: AtomicPtr::new(ptr::null_mut()),
            current: AtomicPtr::new(ptr::null_mut()),
            schedtick: AtomicU64::new(0),
            post: UnsafeCell::new(Post::None),
            rng: Cell::new(
                0x9E37_79B9_7F4A_7C15 ^ (i as u64 + 1).wrapping_mul(0xD1B5_4A32_D192_ED03),
            ),
        })
        .collect();
    let rt = Box::new(Runtime {
        workers,
        inject: SpinLock::new(VecDeque::new()),
        live: AtomicUsize::new(0),
        inject_len: AtomicUsize::new(0),
        n_idle: AtomicUsize::new(0),
        idle: Mutex::new(()),
        idle_cv: Condvar::new(),
        done: Mutex::new(false),
        done_cv: Condvar::new(),
        shutdown: AtomicBool::new(false),
        pool: SpinLock::new(Vec::new()),
        stack_len: opts.stack_len,
        stacks_mapped: AtomicUsize::new(0),
    });
    let rtp = Box::into_raw(rt);
    let prev = RT.swap(rtp, Ordering::AcqRel);
    assert!(prev.is_null(), "one runtime at a time");
    // SAFETY: just created; freed below after every thread that uses it joined.
    let rt: &'static Runtime = unsafe { &*rtp };
    super::timer::start();
    if opts.overflow_handler {
        trap::install_overflow_handler();
    }
    // SAFETY: entry is a task entry point supplied by the caller.
    unsafe { spawn(entry, arg) };

    std::thread::scope(|s| {
        for (i, w) in rt.workers.iter().enumerate() {
            let overflow = opts.overflow_handler;
            std::thread::Builder::new()
                .name(format!("agl-worker-{i}"))
                .spawn_scoped(s, move || {
                    if overflow {
                        trap::install_altstack();
                    }
                    worker_loop(w)
                })
                .expect("spawn worker");
        }
        let slice = opts.slice;
        s.spawn(move || monitor(rt, slice));

        let mut done = rt.done.lock().expect("done lock");
        let mut last = (Instant::now(), rt.live.load(Ordering::Relaxed));
        while !*done {
            done = rt
                .done_cv
                .wait_timeout(done, Duration::from_secs(1))
                .expect("done wait")
                .0;
            let live = rt.live.load(Ordering::Relaxed);
            if live != last.1 {
                last = (Instant::now(), live);
            } else if last.0.elapsed() > Duration::from_secs(60) {
                eprintln!("runtime stuck: {live} tasks live, none ended for 60 s");
                std::process::abort();
            }
        }
        drop(done);
        rt.shutdown.store(true, Ordering::SeqCst);
        let _g = rt.idle.lock().expect("idle lock");
        rt.idle_cv.notify_all();
    });
    super::timer::stop();
    RT.store(ptr::null_mut(), Ordering::Release);
    // SAFETY: every worker and the monitor joined at the end of the scope.
    drop(unsafe { Box::from_raw(rtp) });
}

/// Starts a task running `entry(arg)`.
///
/// # Safety
/// `entry` must be safe to call with `arg` on a task stack.
pub unsafe fn spawn(entry: Entry, arg: *mut u8) {
    let rt = rt();
    let pooled = rt.pool.lock().pop();
    let t = match pooled {
        Some(b) => Box::into_raw(b),
        None => {
            let stack = Stack::new(rt.stack_len).unwrap_or_else(|| {
                eprintln!("mmap of a task stack failed");
                std::process::abort()
            });
            rt.stacks_mapped.fetch_add(1, Ordering::Relaxed);
            let stack_lo = stack.guard().1;
            Box::into_raw(Box::new(Task {
                sp: ptr::null_mut(),
                stack,
                stack_lo,
                entry: None,
                arg: ptr::null_mut(),
                preempt: AtomicU8::new(0),
            }))
        }
    };
    // SAFETY: t is owned here until enqueued.
    unsafe {
        (*t).entry = Some(entry);
        (*t).arg = arg;
        (*t).preempt.store(0, Ordering::Relaxed);
        (*t).sp = arch::init_stack((*t).stack.top(), task_main, t.cast());
    }
    rt.live.fetch_add(1, Ordering::Relaxed);
    enqueue(t, false);
}

extern "C" fn task_main(t: *mut u8) -> ! {
    let t: *mut Task = t.cast();
    // SAFETY: t is the task this stack belongs to.
    let (entry, arg) = unsafe { ((*t).entry.expect("task entry"), (*t).arg) };
    // The isolation boundary: a trap unwinds the task's frames (their landing
    // pads release counted values and run abandon actions) and stops here.
    // SAFETY: entry was supplied with arg by `spawn`'s caller.
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { entry(arg) }));
    if let Err(payload) = r {
        trap::record(payload);
    }
    // SAFETY: on a task; Finish never resumes this context.
    unsafe { switch_out(Post::Finish) };
    std::process::abort()
}

/// Makes `t` runnable. A hand-off puts it in this worker's `runnext` so it
/// runs next (the receiver of a channel hand-off).
pub fn enqueue(t: *mut Task, handoff: bool) {
    let rt = rt();
    let w = cur_worker();
    if w.is_null() {
        rt.inject.lock().push_back(t);
        rt.inject_len.fetch_add(1, Ordering::SeqCst);
    } else {
        // SAFETY: w is this thread's live worker.
        let w = unsafe { &*w };
        if handoff {
            let old = w.runnext.swap(t, Ordering::AcqRel);
            if !old.is_null() {
                w.queue.lock().push_back(old);
                w.qlen.fetch_add(1, Ordering::SeqCst);
            }
        } else {
            w.queue.lock().push_back(t);
            w.qlen.fetch_add(1, Ordering::SeqCst);
        }
    }
    notify_idle(rt);
}

fn notify_idle(rt: &Runtime) {
    fence(Ordering::SeqCst);
    if rt.n_idle.load(Ordering::SeqCst) > 0 {
        let _g = rt.idle.lock().expect("idle lock");
        rt.idle_cv.notify_one();
    }
}

/// Switches from the running task to its worker, which then does `post`.
///
/// # Safety
/// Must be called on a task stack.
#[inline(never)]
pub unsafe fn switch_out(post: Post) {
    // A switch point reached while a trap unwinds (from a landing pad or an
    // abandon action) could resume the task on another worker. Rust keeps its
    // panic count per thread, so the unwind would finish with the wrong count
    // on both threads. Detected here and fatal; the compiler must emit no
    // switch point on a cleanup path.
    if std::thread::panicking() {
        fatal(b"agl: a switch point was reached while a trap unwinds\n");
    }
    let w = cur_worker();
    // SAFETY: on a task, so w is this thread's worker and current is us.
    unsafe {
        *(*w).post.get() = post;
        let t = (*w).current.load(Ordering::Relaxed);
        arch::rt_switch(&raw mut (*t).sp, *(*w).sched_sp.get());
    }
}

/// Stack a runtime call may use on the task's stack. A call that finds less
/// than this between sp and the guard page ends the process before it takes
/// any lock, with a message, instead of faulting somewhere inside.
pub const RT_HEADROOM: usize = 16 * 1024;

/// Writes `msg` to stderr and aborts. Async-signal-safe.
pub fn fatal(msg: &[u8]) -> ! {
    // SAFETY: write and abort have no preconditions.
    unsafe {
        super::sys::write(2, msg.as_ptr().cast(), msg.len());
        super::sys::abort()
    }
}

/// Entry check of each `rt_*` call that can block or allocate: is there
/// `RT_HEADROOM` left above the running task's guard page? Off a task it does
/// nothing. The difference wraps when sp is not on the task's stack (the
/// worker's own stack during a C call), so the check fires only within
/// `RT_HEADROOM` above the guard.
#[inline(always)]
pub fn check_stack() {
    let marker = 0u8;
    let sp = std::hint::black_box(&raw const marker) as usize;
    let t = cur_task();
    if t.is_null() {
        return;
    }
    // SAFETY: t is the running task.
    let lo = unsafe { (*t).stack_lo };
    if sp.wrapping_sub(lo) < RT_HEADROOM {
        fatal(
            b"agl: stack overflow in a task, on entry to a runtime call; the process ends (GT-6)\n",
        );
    }
}

/// Gives up the worker; the task goes to the back of the local queue.
pub fn yield_now() {
    if cur_task().is_null() {
        return;
    }
    // SAFETY: on a task.
    unsafe { switch_out(Post::Yield) };
}

/// At a switch point, honour a pending preemption request first.
pub fn preempt_point() {
    let t = cur_task();
    // SAFETY: t is the running task.
    if !t.is_null() && unsafe { (*t).preempt.load(Ordering::Relaxed) } != 0 {
        yield_now();
    }
}

fn worker_loop(w: &Worker) {
    CUR.with(|c| c.set(w));
    let rt = rt();
    loop {
        let Some((t, inherit)) = find_task(w) else {
            if rt.shutdown.load(Ordering::SeqCst) {
                break;
            }
            idle(w);
            continue;
        };
        if !inherit {
            w.schedtick.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: t came off a run queue, so nothing else runs or owns it.
        unsafe {
            (*t).preempt.store(0, Ordering::Relaxed);
            w.current.store(t, Ordering::Relaxed);
            arch::rt_switch(w.sched_sp.get(), (*t).sp);
            w.current.store(ptr::null_mut(), Ordering::Relaxed);
            let post = std::mem::replace(&mut *w.post.get(), Post::None);
            after_switch(rt, w, t, post);
        }
    }
    CUR.with(|c| c.set(ptr::null()));
}

/// # Safety
/// `t` has just switched out of this worker with `post`.
unsafe fn after_switch(rt: &Runtime, w: &Worker, t: *mut Task, post: Post) {
    match post {
        Post::None => {
            eprintln!("task switched out without saying why");
            std::process::abort();
        }
        // SAFETY: the task took these locks before switching out.
        Post::Unlock(c) => unsafe { (*c).unlock() },
        Post::UnlockMany(list, n) => {
            // `list` was copied out of the task's frame before the first
            // unlock, since a waker may resume the task (and reuse that frame)
            // as soon as one lock is free.
            for c in list.iter().take(n).rev() {
                // SAFETY: as above.
                unsafe { (**c).unlock() };
            }
        }
        Post::Yield => {
            w.queue.lock().push_back(t);
            w.qlen.fetch_add(1, Ordering::SeqCst);
            notify_idle(rt);
        }
        Post::Finish => {
            // SAFETY: the task ended; its stack and struct go back to the pool.
            unsafe {
                (*t).entry = None;
                rt.pool.lock().push(Box::from_raw(t));
            }
            if rt.live.fetch_sub(1, Ordering::AcqRel) == 1 {
                *rt.done.lock().expect("done lock") = true;
                rt.done_cv.notify_all();
            }
        }
    }
}

fn next_rand(w: &Worker) -> u64 {
    let mut x = w.rng.get();
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    w.rng.set(x);
    x
}

/// A random number from the current worker's generator (used by `select`).
pub fn rand_below(n: usize) -> usize {
    let w = cur_worker();
    if w.is_null() || n == 0 {
        return 0;
    }
    // SAFETY: w is this thread's worker.
    (next_rand(unsafe { &*w }) % n as u64) as usize
}

fn find_task(w: &Worker) -> Option<(*mut Task, bool)> {
    let rt = rt();
    let t = w.runnext.swap(ptr::null_mut(), Ordering::AcqRel);
    if !t.is_null() {
        return Some((t, true));
    }
    // Every 61st pick looks at the inject queue first, so tasks woken from
    // outside the workers (timers) are not starved by a busy local queue.
    let inject_first = w.schedtick.load(Ordering::Relaxed) % 61 == 0;
    if inject_first && let Some(t) = rt.inject.lock().pop_front() {
        rt.inject_len.fetch_sub(1, Ordering::SeqCst);
        return Some((t, false));
    }
    if let Some(t) = w.queue.lock().pop_front() {
        w.qlen.fetch_sub(1, Ordering::SeqCst);
        return Some((t, false));
    }
    if let Some(t) = rt.inject.lock().pop_front() {
        rt.inject_len.fetch_sub(1, Ordering::SeqCst);
        return Some((t, false));
    }
    let n = rt.workers.len();
    let start = next_rand(w) as usize % n;
    for k in 0..n {
        let v = &rt.workers[(start + k) % n];
        if ptr::eq(v, w) {
            continue;
        }
        let mut stolen: VecDeque<*mut Task> = {
            let mut q = v.queue.lock();
            let half = q.len().div_ceil(2);
            v.qlen.fetch_sub(half, Ordering::SeqCst);
            q.drain(..half).collect()
        };
        if let Some(first) = stolen.pop_front() {
            if !stolen.is_empty() {
                let k = stolen.len();
                w.queue.lock().append(&mut stolen);
                w.qlen.fetch_add(k, Ordering::SeqCst);
            }
            return Some((first, false));
        }
        // A victim's `runnext` is not stolen: it holds the receiver of a
        // hand-off, which should run on the sender's worker (warm cache).
        // Stealing it tripled the 8-worker fan-in time and doubled the
        // 2-worker hand-off latency. Go steals it only after about 3 us.
    }
    None
}

fn work_available(rt: &Runtime) -> bool {
    rt.inject_len.load(Ordering::SeqCst) > 0
        || rt.workers.iter().any(|v| v.qlen.load(Ordering::SeqCst) > 0)
}

/// How long an idle worker spins looking for work before it sleeps. A
/// sleeping worker costs a futex wake on the next enqueue; Go keeps a few
/// "spinning" threads for the same reason.
fn spin_budget() -> Duration {
    static US: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    Duration::from_micros(*US.get_or_init(|| env_usize("AGL_SPIN_US", 50) as u64))
}

fn idle(_w: &Worker) {
    let rt = rt();
    let t0 = Instant::now();
    loop {
        if work_available(rt) {
            return;
        }
        if t0.elapsed() >= spin_budget() {
            break;
        }
        for _ in 0..32 {
            std::hint::spin_loop();
        }
    }
    rt.n_idle.fetch_add(1, Ordering::SeqCst);
    fence(Ordering::SeqCst);
    let g = rt.idle.lock().expect("idle lock");
    if !work_available(rt) && !rt.shutdown.load(Ordering::SeqCst) {
        let _ = rt
            .idle_cv
            .wait_timeout(g, Duration::from_millis(10))
            .expect("idle wait");
    } else {
        drop(g);
    }
    rt.n_idle.fetch_sub(1, Ordering::SeqCst);
}

/// The monitor: once per slice, a worker whose scheduling tick has not moved
/// has run one task (or one hand-off chain) for a whole slice. If another
/// task is waiting for that worker, ask the running task to yield.
fn monitor(rt: &Runtime, slice: Duration) {
    let mut last: Vec<u64> = rt
        .workers
        .iter()
        .map(|w| w.schedtick.load(Ordering::Relaxed))
        .collect();
    while !rt.shutdown.load(Ordering::SeqCst) {
        std::thread::sleep(slice);
        let inject_waiting = !rt.inject.lock().is_empty();
        for (w, seen) in rt.workers.iter().zip(last.iter_mut()) {
            let tick = w.schedtick.load(Ordering::Relaxed);
            let cur = w.current.load(Ordering::Relaxed);
            let waiting = inject_waiting
                || !w.runnext.load(Ordering::Acquire).is_null()
                || !w.queue.lock().is_empty();
            if tick == *seen && !cur.is_null() && waiting {
                // SAFETY: task structs are pooled, never freed while the
                // runtime runs, so a stale pointer only costs a spurious yield.
                unsafe { (*cur).preempt.store(1, Ordering::Relaxed) };
            }
            *seen = tick;
        }
    }
}

/// Runs the foreign function `f(a)` on the worker's OS stack instead of the
/// task's stack (DOC-SPEC 15 "Calls into C").
pub fn ccall(f: unsafe extern "C" fn(i64) -> i64, a: i64) -> i64 {
    let w = cur_worker();
    if w.is_null() || cur_task().is_null() {
        // SAFETY: f is a plain C function.
        return unsafe { f(a) };
    }
    // SAFETY: while a task runs, the worker's stack below its saved scheduler
    // frame is unused; leave a margin for the red zone.
    unsafe {
        let sp = ((*(*w).sched_sp.get() as usize - 256) & !15) as *mut u8;
        arch::ccall_on(f, a, sp)
    }
}

pub fn stacks_mapped() -> usize {
    rt().stacks_mapped.load(Ordering::Relaxed)
}
