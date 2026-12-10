//! Bounded FIFO channels of `i64` (DOC-SPEC 11 "Channels"), with a direct
//! hand-off to a waiting receiver, and a receive-only `select` that locks its
//! channels in one fixed (address) order.

use super::sched::{self, MAX_ARMS, Post, Task};
use std::cell::UnsafeCell;
use std::collections::VecDeque;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use super::lock::RawSpin;

/// A parked sender or receiver. It lives in the parked task's frame.
struct Waiter {
    task: *mut Task,
    value: i64,
    ok: bool,
    /// Non-null for a `select` arm: the first channel to claim `sel.done`
    /// completes the select, and the others skip this waiter.
    sel: *const SelState,
    arm: usize,
}

struct SelState {
    done: AtomicBool,
    arm: UnsafeCell<usize>,
}

struct Inner {
    buf: VecDeque<i64>,
    cap: usize,
    closed: bool,
    recvq: VecDeque<*mut Waiter>,
    sendq: VecDeque<*mut Waiter>,
}

pub struct Chan {
    lock: RawSpin,
    inner: UnsafeCell<Inner>,
    refs: AtomicUsize,
}

// SAFETY: `inner` is only touched with `lock` held.
unsafe impl Sync for Chan {}
unsafe impl Send for Chan {}

impl Chan {
    pub fn new(cap: usize, refs: usize) -> *mut Chan {
        Box::into_raw(Box::new(Chan {
            lock: RawSpin::new(),
            inner: UnsafeCell::new(Inner {
                buf: VecDeque::with_capacity(cap),
                cap,
                closed: false,
                recvq: VecDeque::new(),
                sendq: VecDeque::new(),
            }),
            refs: AtomicUsize::new(refs),
        }))
    }

    pub fn lock(&self) {
        self.lock.lock()
    }

    pub fn unlock(&self) {
        self.lock.unlock()
    }

    /// # Safety
    /// The caller holds `self.lock`.
    #[allow(clippy::mut_from_ref)]
    unsafe fn inner(&self) -> &mut Inner {
        // SAFETY: by the caller's contract.
        unsafe { &mut *self.inner.get() }
    }
}

/// # Safety
/// `c` is a live channel.
pub unsafe fn retain(c: *const Chan) {
    // SAFETY: by contract.
    unsafe { (*c).refs.fetch_add(1, Ordering::Relaxed) };
}

/// # Safety
/// `c` is a live channel and the caller gives up one reference.
pub unsafe fn release(c: *const Chan) {
    // SAFETY: by contract; the last reference frees it.
    unsafe {
        if (*c).refs.fetch_sub(1, Ordering::AcqRel) == 1 {
            drop(Box::from_raw(c.cast_mut()));
        }
    }
}

/// Hands `v` to the first live waiting receiver. Called with the lock held;
/// returns the receiver's task to wake, or `None` if no receiver waits.
unsafe fn deliver(inner: &mut Inner, v: i64, ok: bool) -> Option<*mut Task> {
    while let Some(w) = inner.recvq.pop_front() {
        // SAFETY: a queued waiter's frame stays alive until it is dequeued
        // (by us, under the lock, or by the select that owns it).
        unsafe {
            let sel = (*w).sel;
            if !sel.is_null() {
                if (*sel).done.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err() {
                    continue; // that select already completed on another arm
                }
                *(*sel).arm.get() = (*w).arm;
            }
            (*w).value = v;
            (*w).ok = ok;
            return Some((*w).task);
        }
    }
    None
}

/// Returns 0 when sent, 1 when the channel is closed.
///
/// # Safety
/// `c` is a live channel; called on a task.
pub unsafe fn send(c: *const Chan, v: i64) -> i32 {
    sched::preempt_point();
    // SAFETY: c is live; inner is touched only under the lock.
    unsafe {
        let ch = &*c;
        ch.lock();
        let inner = ch.inner();
        if inner.closed {
            ch.unlock();
            return 1;
        }
        if let Some(t) = deliver(inner, v, true) {
            ch.unlock();
            sched::enqueue(t, true); // direct hand-off: the receiver runs next
            return 0;
        }
        if inner.buf.len() < inner.cap {
            inner.buf.push_back(v);
            ch.unlock();
            return 0;
        }
        let mut w = Waiter { task: sched::cur_task(), value: v, ok: false, sel: ptr::null(), arm: 0 };
        inner.sendq.push_back(&raw mut w);
        sched::switch_out(Post::Unlock(c));
        if w.ok { 0 } else { 1 }
    }
}

/// Sends without blocking, from outside a task (the timer thread). Drops the
/// value when the buffer is full.
///
/// # Safety
/// `c` is a live channel.
pub unsafe fn send_nonblocking(c: *const Chan, v: i64) {
    // SAFETY: as in `send`.
    unsafe {
        let ch = &*c;
        ch.lock();
        let inner = ch.inner();
        if !inner.closed {
            if let Some(t) = deliver(inner, v, true) {
                ch.unlock();
                sched::enqueue(t, false);
                return;
            }
            if inner.buf.len() < inner.cap {
                inner.buf.push_back(v);
            }
        }
        ch.unlock();
    }
}

/// Takes a value that is ready now. Called with the lock held.
unsafe fn try_take(inner: &mut Inner) -> Option<i64> {
    if let Some(v) = inner.buf.pop_front() {
        // A parked sender's value moves into the freed slot.
        if let Some(s) = inner.sendq.pop_front() {
            // SAFETY: as in `deliver`.
            unsafe {
                inner.buf.push_back((*s).value);
                (*s).ok = true;
                sched::enqueue((*s).task, false);
            }
        }
        return Some(v);
    }
    if let Some(s) = inner.sendq.pop_front() {
        // Unbuffered: take straight from the sender.
        // SAFETY: as in `deliver`.
        // Read the value before the wake: once runnable, the sender can be
        // stolen, resume and pop the frame that holds it.
        unsafe {
            let v = (*s).value;
            (*s).ok = true;
            sched::enqueue((*s).task, false);
            return Some(v);
        }
    }
    None
}

/// Returns 0 and writes `*out` when a value arrived, 1 when the channel is
/// closed and drained.
///
/// # Safety
/// `c` is a live channel; called on a task.
pub unsafe fn recv(c: *const Chan, out: *mut i64) -> i32 {
    sched::preempt_point();
    // SAFETY: as in `send`.
    unsafe {
        let ch = &*c;
        ch.lock();
        let inner = ch.inner();
        if let Some(v) = try_take(inner) {
            ch.unlock();
            *out = v;
            return 0;
        }
        if inner.closed {
            ch.unlock();
            return 1;
        }
        let mut w = Waiter { task: sched::cur_task(), value: 0, ok: false, sel: ptr::null(), arm: 0 };
        inner.recvq.push_back(&raw mut w);
        sched::switch_out(Post::Unlock(c));
        if w.ok {
            *out = w.value;
            0
        } else {
            1
        }
    }
}

/// Closes the channel: waiting receivers see the end once the buffer is
/// drained, waiting senders get `Closed`. Also how a receiver gives up (the
/// last `Receiver` released), which the sieve uses to shut its chain down.
///
/// # Safety
/// `c` is a live channel.
pub unsafe fn close(c: *const Chan) {
    // SAFETY: as in `send`.
    unsafe {
        let ch = &*c;
        ch.lock();
        let inner = ch.inner();
        inner.closed = true;
        let mut wake = Vec::new();
        while let Some(t) = deliver(inner, 0, false) {
            wake.push(t);
        }
        while let Some(s) = inner.sendq.pop_front() {
            (*s).ok = false;
            wake.push((*s).task);
        }
        ch.unlock();
        for t in wake {
            sched::enqueue(t, false);
        }
    }
}

/// Receives from whichever of `chans` is ready; picks at random among ready
/// arms. Returns the arm, and `(value, true)` or `(0, false)` for a closed arm.
///
/// # Safety
/// Every pointer in `chans` is a live channel; called on a task.
pub unsafe fn select_recv(chans: &[*const Chan]) -> (usize, i64, bool) {
    sched::preempt_point();
    let n = chans.len();
    assert!((1..=MAX_ARMS).contains(&n), "select takes 1 to {MAX_ARMS} arms");
    // One fixed global order: by address, each channel once. Two selects over
    // overlapping channels therefore cannot deadlock each other.
    let mut order = [ptr::null::<Chan>(); MAX_ARMS];
    order[..n].copy_from_slice(chans);
    order[..n].sort_unstable();
    let mut m = 0;
    for i in 0..n {
        if m == 0 || order[i] != order[m - 1] {
            order[m] = order[i];
            m += 1;
        }
    }
    // SAFETY: channels are live; inner is touched only with all locks held.
    unsafe {
        for c in &order[..m] {
            (**c).lock();
        }
        let unlock_all = |order: &[*const Chan]| {
            for c in order.iter().rev() {
                (**c).unlock();
            }
        };
        let start = sched::rand_below(n);
        for k in 0..n {
            let i = (start + k) % n;
            if let Some(v) = try_take((*chans[i]).inner()) {
                unlock_all(&order[..m]);
                return (i, v, true);
            }
        }
        for (i, c) in chans.iter().enumerate() {
            if (**c).inner().closed {
                unlock_all(&order[..m]);
                return (i, 0, false);
            }
        }
        // Park on every arm.
        let sel = SelState { done: AtomicBool::new(false), arm: UnsafeCell::new(usize::MAX) };
        let task = sched::cur_task();
        let mut ws: [Waiter; MAX_ARMS] = std::array::from_fn(|arm| Waiter {
            task,
            value: 0,
            ok: false,
            sel: &raw const sel,
            arm,
        });
        for (i, c) in chans.iter().enumerate() {
            (**c).inner().recvq.push_back(&raw mut ws[i]);
        }
        sched::switch_out(Post::UnlockMany(order, m));
        // Woken by the arm that claimed `sel`. Take the stale waiters off the
        // other channels before this frame (and `ws`) goes away.
        for c in &order[..m] {
            (**c).lock();
        }
        for (i, c) in chans.iter().enumerate() {
            let q = &mut (**c).inner().recvq;
            let me = &raw mut ws[i];
            if let Some(pos) = q.iter().position(|p| *p == me) {
                q.remove(pos);
            }
        }
        unlock_all(&order[..m]);
        let arm = *sel.arm.get();
        (arm, ws[arm].value, ws[arm].ok)
    }
}
