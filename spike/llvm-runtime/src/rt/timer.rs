//! Timers: one thread with a heap of deadlines. A timer is a one-slot
//! channel that receives `0` at its deadline, so a timeout is just another
//! `select` arm (the fan-in workload's timer).

use super::chan::{self, Chan};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::sync::{Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

struct State {
    heap: BinaryHeap<Reverse<(Instant, usize)>>,
    stop: bool,
}

static STATE: Mutex<State> = Mutex::new(State { heap: BinaryHeap::new(), stop: false });
static CV: Condvar = Condvar::new();
static THREAD: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

pub fn start() {
    STATE.lock().expect("timer lock").stop = false;
    let h = std::thread::Builder::new().name("agl-timer".into()).spawn(run).expect("spawn timer");
    *THREAD.lock().expect("timer thread") = Some(h);
}

pub fn stop() {
    STATE.lock().expect("timer lock").stop = true;
    CV.notify_all();
    if let Some(h) = THREAD.lock().expect("timer thread").take() {
        h.join().expect("join timer");
    }
    let mut st = STATE.lock().expect("timer lock");
    while let Some(Reverse((_, c))) = st.heap.pop() {
        // SAFETY: the heap held one reference to each pending timer channel.
        unsafe { chan::release(c as *const Chan) };
    }
}

/// A channel that receives one value after `after`. The caller owns one
/// reference; the timer thread holds the other until it fires.
pub fn after(after: Duration) -> *mut Chan {
    let c = Chan::new(1, 2);
    STATE.lock().expect("timer lock").heap.push(Reverse((Instant::now() + after, c as usize)));
    CV.notify_one();
    c
}

fn run() {
    let mut st = STATE.lock().expect("timer lock");
    loop {
        if st.stop {
            return;
        }
        let now = Instant::now();
        match st.heap.peek() {
            None => st = CV.wait_timeout(st, Duration::from_millis(50)).expect("timer wait").0,
            Some(Reverse((due, _))) if *due > now => {
                let wait = *due - now;
                st = CV.wait_timeout(st, wait).expect("timer wait").0;
            }
            Some(_) => {
                let Some(Reverse((_, c))) = st.heap.pop() else { continue };
                // Never hold the heap lock with a channel lock (fixed order).
                drop(st);
                // SAFETY: the heap's reference keeps the channel alive.
                unsafe {
                    chan::send_nonblocking(c as *const Chan, 0);
                    chan::release(c as *const Chan);
                }
                st = STATE.lock().expect("timer lock");
            }
        }
    }
}
