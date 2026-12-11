//! #699: proofs of the lowerings that are not obvious, and the cost of
//! counting (W-7). Each function runs one demo and returns table rows.

use crate::rt::{heap, trap};
use crate::{Ch, go, median, ns, run_root};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn agl_list_new(cap: i64) -> *mut u8;
    fn agl_list_push(slot: *mut *mut u8, v: i64);
    fn agl_list_set(slot: *mut *mut u8, i: i64, v: i64);
    fn agl_retain(p: *mut u8);
    fn agl_release(p: *mut u8);
    fn agl_release_ls(p: *mut u8);
    fn agl_share_ls(p: *mut u8);
    fn agl_ls_push(slot: *mut *mut u8, e: *mut u8);
    fn agl_retain_plain(p: *mut u8);
}

const SHARED: i64 = i64::MIN;

fn live() -> i64 {
    heap::LIVE_BUFS.load(Ordering::Relaxed)
}
fn copies() -> (u64, u64) {
    (
        heap::COPIES.load(Ordering::Relaxed),
        heap::COPIED_BYTES.load(Ordering::Relaxed),
    )
}
fn marks() -> u64 {
    heap::MARKS.load(Ordering::Relaxed)
}

/// The count word of a buffer.
fn rc(p: *mut u8) -> i64 {
    // SAFETY: p is a live buffer; its first word is the count.
    unsafe { std::ptr::read_volatile(p.cast::<i64>()) }
}

/// Copy on write of a `List<Int>`.
pub fn cow() -> Vec<String> {
    let live0 = live();
    let (c0, b0) = copies();
    let n = 1_000_000;
    let mut xs = unsafe { agl_list_new(0) };
    for i in 0..n {
        // SAFETY: xs is a live List<Int> held only here.
        unsafe { agl_list_push(&mut xs, i) };
    }
    let (c_push, _) = copies();
    // `let ys = xs`: the buffer gains an owner.
    unsafe { agl_retain(xs) };
    let ys = xs;
    // SAFETY: both are live; set takes xs as `mut`.
    unsafe { agl_list_set(&mut xs, 0, -1) };
    let (c_set, b_set) = copies();
    let b_set = b_set - b0;
    let (x0, y0) = unsafe { (agl_list_get(xs, 0), agl_list_get(ys, 0)) };
    unsafe { agl_list_set(&mut xs, 1, -2) };
    let (c_again, _) = copies();
    assert_eq!((x0, y0), (-1, 0), "the write must not show through ys");
    assert_eq!((c_push - c0, c_set - c_push, c_again - c_set), (0, 1, 0));
    unsafe {
        agl_release(xs);
        agl_release(ys);
    }
    assert_eq!(live(), live0, "every buffer freed");

    // The other branches: a push onto a shared list copies; a SHARED list
    // whose other owner released is unique again and set in place; an index
    // out of range traps (code 2).
    let (c1, _) = copies();
    let mut a = unsafe { agl_list_new(0) };
    for i in 0..10 {
        unsafe { agl_list_push(&mut a, i) };
    }
    unsafe { agl_retain(a) };
    let b = a;
    unsafe { agl_list_push(&mut a, 10) };
    let push_shared = copies().0 - c1;
    let (alen, blen) = unsafe { (*a.cast::<i64>().add(1), *b.cast::<i64>().add(1)) };
    unsafe {
        agl_retain(a);
        *a.cast::<i64>() |= SHARED; // `a` crossed tasks: marked
        agl_release(a); // the other task's reference goes
    }
    let (c2, _) = copies();
    unsafe { agl_list_set(&mut a, 0, 99) };
    let set_unique_shared = copies().0 - c2;
    let oob = std::panic::catch_unwind(|| unsafe { agl_list_get(b, 10) });
    let oob_code = oob
        .err()
        .and_then(|p| p.downcast_ref::<trap::Trap>().map(|t| t.code));
    unsafe {
        agl_release(a);
        agl_release(b);
    }
    assert_eq!(
        (push_shared, alen, blen, set_unique_shared, oob_code),
        (1, 11, 10, 0, Some(2))
    );
    assert_eq!(live(), live0);

    // The in-place path's speed: push and set on a count-one buffer.
    let m = 10_000_000;
    let d_push = median(|| {
        let mut b = unsafe { agl_list_new(0) };
        let t0 = Instant::now();
        for i in 0..m {
            unsafe { agl_list_push(&mut b, i) };
        }
        let d = t0.elapsed();
        unsafe { agl_release(b) };
        d
    });
    let d_set = median(|| {
        let mut b = unsafe { agl_list_new(m) };
        for i in 0..m {
            unsafe { agl_list_push(&mut b, i) };
        }
        let t0 = Instant::now();
        for i in 0..m {
            unsafe { agl_list_set(&mut b, black_box(i), i + 1) };
        }
        let d = t0.elapsed();
        unsafe { agl_release(b) };
        d
    });
    vec![
        format!(
            "| List copy on write: {n} pushes on a count-one list, then `let ys = xs; xs[0] = -1`, then `xs[1] = -2` | copies during the pushes {}; the first set copies once ({} copy, {} bytes): xs[0] = {x0}, ys[0] = {y0}; the second set copies {}; buffers live after both are released {} |",
            c_push - c0,
            c_set - c_push,
            b_set,
            c_again - c_set,
            live() - live0,
        ),
        format!(
            "| List branches: push onto a shared list; set on a SHARED list whose other owner released; `ys[10]` on a list of 10 | push copies {push_shared} (xs has {alen} elements, ys {blen}); the set copies {set_unique_shared}; the read traps with code {} |",
            oob_code.unwrap_or(-1)
        ),
        format!(
            "| In-place cost on a count-one List<Int> | push {:.2} ns, set {:.2} ns per element |",
            ns(d_push, m as u64),
            ns(d_set, m as u64)
        ),
    ]
}

/// Builds a List<String>-shaped value: an outer buffer of `n` pointers to
/// flat one-element buffers, every count one.
fn make_ls(n: i64) -> *mut u8 {
    unsafe {
        let outer = agl_list_new(n);
        let words = outer.cast::<i64>();
        for i in 0..n {
            let e = agl_list_new(1);
            *words.add(3 + i as usize) = e as i64;
        }
        *words.add(1) = n;
        outer
    }
}

fn elem(outer: *mut u8, i: i64) -> *mut u8 {
    // SAFETY: outer is a live List<String> with more than i elements.
    unsafe { *outer.cast::<i64>().add(3 + i as usize) as *mut u8 }
}

#[derive(Clone, Copy)]
struct P(usize);
impl P {
    fn get(self) -> *mut u8 {
        self.0 as *mut u8
    }
}

/// Values crossing tasks: move when unique, mark and count atomically
/// otherwise. Returns table rows.
pub fn crossing(workers: usize) -> Vec<String> {
    let mut rows = Vec::new();
    let n = 1000;

    // 1. A unique List<String> moves: the walk marks nothing.
    let live0 = live();
    let m0 = marks();
    let outer = make_ls(n);
    let p = P(outer as usize);
    unsafe { agl_share_ls(outer) };
    let marked_unique = marks() - m0;
    run_root(workers, move || {
        let ch = Ch::new(1);
        go(move || {
            let v = ch.recv().expect("value");
            // SAFETY: the receiver owns the moved list.
            unsafe { agl_release_ls(v as *mut u8) };
        });
        ch.send(p.0 as i64);
    });
    let unique_left = live() - live0;

    // 1b. A unique list one of whose elements is also held by the sender.
    let m1 = marks();
    let outer = make_ls(n);
    let kept = elem(outer, 7);
    unsafe {
        agl_retain(kept);
        agl_share_ls(outer);
    }
    let marked_partial = marks() - m1;
    let kept_shared = rc(kept) < 0;
    unsafe {
        agl_release_ls(outer);
        agl_release(kept);
    }

    assert_eq!(
        (marked_unique, unique_left, marked_partial, kept_shared),
        (0, 0, 1, true)
    );

    // 1c. The invariant agl_share_ls relies on: every element of SHARED
    // storage is SHARED. The list crosses (shared, so marked), the receiver
    // releases it, and the sender, unique again, pushes a new element that it
    // also keeps. The push is in place and marks the new element, so sending
    // the list again (which stops at the marked list) is still sound.
    let live0 = live();
    let (c0, _) = copies();
    let mut outer = make_ls(4);
    unsafe {
        agl_retain(outer);
        agl_share_ls(outer);
    }
    let p = P(outer as usize);
    run_root(workers, move || {
        let ch = Ch::new(1);
        go(move || {
            let v = ch.recv().expect("value");
            unsafe { agl_release_ls(v as *mut u8) };
        });
        ch.send(p.0 as i64);
    });
    let unique_again = rc(outer) == SHARED | 1;
    let s_new = unsafe { agl_list_new(1) };
    unsafe {
        agl_retain(s_new); // the sender keeps `s` as well
        agl_ls_push(&mut outer, s_new);
    }
    let new_marked = rc(s_new) < 0;
    let push_copies = copies().0 - c0;
    unsafe {
        agl_release(s_new);
        agl_release_ls(outer);
    }
    assert!(
        unique_again && new_marked && push_copies == 0,
        "SHARED-container invariant"
    );
    assert_eq!(live(), live0);

    rows.push(format!(
        "| A SHARED List<String> whose other owner released it, then `xs.push(s)` with `s` also kept by the sender | count back to 1 with SHARED {unique_again}; pushed in place (copies {push_copies}); `s` marked SHARED {new_marked}; buffers live after release {} |",
        live() - live0
    ));
    rows.push(format!(
        "| A unique List<String> ({n} elements) crosses tasks | moved: buffers marked {marked_unique}, buffers live after the receiver released it {unique_left}. With one element also held by the sender: marked {marked_partial} (that element: SHARED {kept_shared}) |"
    ));

    // 2. A shared List<String> sent to `k` tasks that each retain and release
    // the list and its elements concurrently.
    let k = 8;
    let iters = 200_000;
    let live0 = live();
    let freed0 = heap::FREED.load(Ordering::Relaxed);
    let m2 = marks();
    let outer = make_ls(n);
    let p = P(outer as usize);
    let elapsed = Arc::new(AtomicU64::new(0));
    let e2 = elapsed.clone();
    run_root(workers, move || {
        let o = p.get();
        // The root keeps its own reference and sends one to each task.
        for _ in 0..k {
            unsafe { agl_retain(o) };
        }
        unsafe { agl_share_ls(o) };
        let done = Ch::new(k);
        let t0 = Instant::now();
        for t in 0..k {
            let ch = Ch::new(1);
            go(move || {
                let o = ch.recv().expect("value") as *mut u8;
                for i in 0..iters {
                    let e = elem(o, ((i + t) % n as usize) as i64);
                    unsafe {
                        agl_retain(o);
                        agl_retain(e);
                        agl_release(e);
                        agl_release_ls(o);
                    }
                }
                unsafe { agl_release_ls(o) };
                done.send(1);
            });
            ch.send(o as i64);
        }
        for _ in 0..k {
            done.recv();
        }
        e2.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    });
    let marked_shared = marks() - m2;
    let final_rc = rc(outer);
    unsafe { agl_release_ls(outer) };
    let freed = heap::FREED.load(Ordering::Relaxed) - freed0;
    let left = live() - live0;
    assert_eq!(
        final_rc,
        SHARED | 1,
        "the shared list's count after the tasks"
    );
    assert_eq!((marked_shared, freed, left), (1001, 1001, 0));
    rows.push(format!(
        "| A shared List<String> ({n} elements) sent to {k} tasks, each doing {iters} retain/release pairs on the list and on an element, {workers} workers | marked {marked_shared}; the list's count after the tasks: {} with SHARED {}; after the root's release: {freed} buffers freed, {left} live; {:.1} ns per pair, contended |",
        final_rc & i64::MAX,
        final_rc < 0,
        elapsed.load(Ordering::Relaxed) as f64 / (k as f64 * iters as f64 * 2.0),
    ));

    // 3. Negative control: plain counts (storage not marked) under the same
    // contention. Retains only, so lost updates cannot cancel out: any lost
    // update leaves the count short of the exact total.
    let iters_c = iters * 10;
    let base: i64 = 1 << 40;
    let hdr = Box::into_raw(Box::new([base, 0i64, 0i64]));
    let h = P(hdr as usize);
    run_root(workers, move || {
        let done = Ch::new(k);
        for _ in 0..k {
            go(move || {
                for _ in 0..iters_c {
                    unsafe { agl_retain_plain(h.get()) };
                }
                done.send(1);
            });
        }
        for _ in 0..k {
            done.recv();
        }
    });
    let expected = base + (k * iters_c) as i64;
    let lost = expected - rc(hdr.cast());
    // SAFETY: the tasks ended; the header is ours again.
    drop(unsafe { Box::from_raw(hdr) });
    if workers > 1 {
        assert!(
            lost > 0,
            "plain counts under contention lost no update; the control shows nothing"
        );
    }
    // The same retains on SHARED storage lose nothing.
    let hdr = Box::into_raw(Box::new([base | SHARED, 0i64, 0i64]));
    let h = P(hdr as usize);
    run_root(workers, move || {
        let done = Ch::new(k);
        for _ in 0..k {
            go(move || {
                for _ in 0..iters_c {
                    unsafe { agl_retain(h.get()) };
                }
                done.send(1);
            });
        }
        for _ in 0..k {
            done.recv();
        }
    });
    let lost_shared = expected - (rc(hdr.cast()) & i64::MAX);
    drop(unsafe { Box::from_raw(hdr) });
    assert_eq!(lost_shared, 0, "SHARED counts lost an update");
    rows.push(format!(
        "| Negative control: {k} tasks × {iters_c} retains on one count, {workers} workers | plain counts (storage not marked) lost {lost} updates; SHARED counts lost {lost_shared} |"
    ));

    // 4. Uncontended cost of a pair: unshared (plain path) and SHARED (atomic).
    let m = 50_000_000u64;
    let b = unsafe { agl_list_new(1) };
    let pair = |b: *mut u8| {
        median(|| {
            let t0 = Instant::now();
            for _ in 0..m {
                unsafe {
                    agl_retain(black_box(b));
                    agl_release(black_box(b));
                }
            }
            t0.elapsed()
        })
    };
    let plain = pair(b);
    unsafe { *b.cast::<i64>() |= SHARED };
    let atomic = pair(b);
    unsafe { agl_release(b) };
    rows.push(format!(
        "| One retain/release pair, one thread, not inlined | unshared (plain path) {:.2} ns; SHARED (atomic path, uncontended) {:.2} ns |",
        ns(plain, m),
        ns(atomic, m)
    ));
    rows
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct Pair {
    tag: i64,
    val: i64,
}

unsafe extern "C-unwind" {
    /// Traps (code 2) on an index out of range, so it may unwind.
    fn agl_list_get(b: *const u8, i: i64) -> i64;
    fn defer_demo(mode: i64) -> Pair;
}

/// `defer` at each normal exit; `?` and a trap run the abandon action.
/// A trap in a group body while a child still runs (DOC-SPEC 9, 11 Groups).
/// The lowering of `group` and `task.each` is a catch point: the landing pad
/// catches the trap, so the unwind is over; ordinary code then cancels the
/// children and waits for them (a switch point, now legal), and raises the
/// trap again from there. The opener sees the same trap code.
pub fn group_trap(workers: usize) -> String {
    let out = Arc::new(AtomicU64::new(0));
    let o = out.clone();
    run_root(workers, move || {
        // The opener: `io.isolate(fn(i) { io.group(...) })` stands in as a catch.
        let opener = std::panic::catch_unwind(|| {
            let cancel = Ch::new(0);
            let done = Ch::new(1);
            // g.spawn: the child blocks until it is cancelled.
            go(move || {
                let cancelled = cancel.recv().is_none();
                done.send(i64::from(cancelled));
            });
            // The group body: `assert false` traps while the child is live.
            let body = std::panic::catch_unwind(|| -> () { trap::raise(21) });
            let Err(p) = body else { unreachable!() };
            // Catch point reached: no unwind in progress, so waiting is legal.
            let unwinding = std::thread::panicking();
            cancel.close();
            let child_saw_cancel = done.recv() == Some(1);
            o.store(
                u64::from(child_saw_cancel) | (u64::from(unwinding) << 1),
                Ordering::Relaxed,
            );
            std::panic::resume_unwind(p)
        });
        let code = opener
            .err()
            .and_then(|p| p.downcast_ref::<trap::Trap>().map(|t| t.code))
            .unwrap_or(-1);
        o.fetch_or((code as u64) << 8, Ordering::Relaxed);
    });
    let v = out.load(Ordering::Relaxed);
    let (saw_cancel, unwinding, code) = (v & 1 == 1, v & 2 == 2, (v >> 8) as i64);
    assert!(saw_cancel && !unwinding && code == 21, "group catch point");
    format!(
        "| A trap in a group body while a child blocks: the `group` catch point catches, cancels, waits, raises again | waited while unwinding {unwinding}; child saw the cancel {saw_cancel}; the opener got trap {code} |"
    )
}

pub fn defer() -> Vec<String> {
    let names = [
        "0: `return Ok(i)` (normal exit)",
        "1: `break`, then `return Ok(i)` (normal exit)",
        "2: `step(i)?` returns Err (failure exit)",
        "3: `trap(9)` (failure exit)",
        "4: as 0, but `finish` fails, so `defer w.finish()?` returns its Err",
        "5: as 0, but `finish` traps after taking the resource (failure exit)",
    ];
    let mut rows = Vec::new();
    for (mode, name) in names.iter().enumerate() {
        let f0 = trap::FINISHED.load(Ordering::Relaxed);
        let a0 = trap::ABANDONED.load(Ordering::Relaxed);
        let l0 = trap::LIVE_COUNTED.load(Ordering::Relaxed);
        // SAFETY: defer_demo may unwind with a trap, caught here.
        let r = std::panic::catch_unwind(|| unsafe { defer_demo(mode as i64) });
        let result = match r {
            Ok(Pair { tag: 0, val }) => format!("Ok({val})"),
            Ok(Pair { val, .. }) => format!("Err({val})"),
            Err(p) => format!(
                "trap {}",
                p.downcast_ref::<trap::Trap>().map_or(-1, |t| t.code)
            ),
        };
        let (fin, ab, leak) = (
            trap::FINISHED.load(Ordering::Relaxed) - f0,
            trap::ABANDONED.load(Ordering::Relaxed) - a0,
            trap::LIVE_COUNTED.load(Ordering::Relaxed) - l0,
        );
        let want = [(1, 0), (1, 0), (0, 1), (0, 1), (1, 0), (1, 0)][mode];
        assert_eq!(((fin, ab), leak), (want, 0), "defer mode {mode}");
        rows.push(format!(
            "| defer, mode {name} | {result}; finish ran {}, abandon ran {}, counted values leaked {} |",
            trap::FINISHED.load(Ordering::Relaxed) - f0,
            trap::ABANDONED.load(Ordering::Relaxed) - a0,
            trap::LIVE_COUNTED.load(Ordering::Relaxed) - l0,
        ));
    }
    rows
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Res {
    tag: i64,
    payload: i64,
    n: u32,
    sites: [u32; 16],
}

#[repr(C)]
struct Site {
    file: *const std::ffi::c_char,
    line: i32,
    col: i32,
    text: *const std::ffi::c_char,
}

unsafe extern "C" {
    fn trace_hop(x: i64, depth: i64) -> Res;
    static agl_trace_sites: [Site; 3];
    fn bench_result_plain(n: i64) -> i64;
    fn bench_result_traced(n: i64) -> i64;
}

fn show_trace(r: &Res) -> String {
    let kept = (r.n as usize).min(16);
    let mut parts = Vec::new();
    for &s in &r.sites[..kept] {
        // SAFETY: the compiler-emitted table covers every site index it records.
        let site = unsafe { &agl_trace_sites[s as usize] };
        let file = unsafe { std::ffi::CStr::from_ptr(site.file) }.to_string_lossy();
        let text = unsafe { std::ffi::CStr::from_ptr(site.text) }.to_string_lossy();
        parts.push(format!("{file}:{}:{} {}", site.line, site.col, text.trim()));
    }
    let mut s = parts.join(" ← ").replace(" ← ", "; ");
    if r.n as usize > kept {
        s.push_str(&format!("; … {} more dropped", r.n as usize - kept));
    }
    s
}

/// Return traces: built inline, passed up through `?`, no allocation.
pub fn traces() -> Vec<String> {
    let mut rows = Vec::new();
    for depth in [3, 20] {
        let b0 = live();
        // SAFETY: plain call; the result comes back through sret.
        let r = unsafe { trace_hop(-5, depth) };
        assert_eq!(live(), b0);
        rows.push(format!(
            "| Return trace: Err made {depth} calls down, passed up by {depth} `?` | tag {} payload {}; {} positions recorded, {} kept: {} |",
            r.tag,
            r.payload,
            r.n,
            (r.n as usize).min(16),
            show_trace(&r)
        ));
    }
    let ok = unsafe { trace_hop(5, 3) };
    assert_eq!((ok.tag, ok.payload), (0, 13));
    let n = 200_000_000i64;
    let plain = median(|| {
        let t0 = Instant::now();
        black_box(unsafe { bench_result_plain(black_box(n)) });
        t0.elapsed()
    });
    let traced = median(|| {
        let t0 = Instant::now();
        black_box(unsafe { bench_result_traced(black_box(n)) });
        t0.elapsed()
    });
    assert_eq!(unsafe { bench_result_plain(1000) }, unsafe {
        bench_result_traced(1000)
    });
    rows.push(format!(
        "| Ok path of a hot call returning Result<Int, E>: 16 bytes in registers / 88 bytes with the inline trace, through sret | {:.2} ns / {:.2} ns per call ({:+.0}%) |",
        ns(plain, n as u64),
        ns(traced, n as u64),
        (traced.as_secs_f64() / plain.as_secs_f64() - 1.0) * 100.0
    ));
    rows
}

type Build = unsafe extern "C" fn(i64, u64) -> *mut u8;
type Lookup = unsafe extern "C" fn(*mut u8, i64, u64) -> i64;
type Fold = unsafe extern "C" fn(*mut u8) -> i64;
type Free = unsafe extern "C" fn(*mut u8);

macro_rules! variants {
    ($($v:ident),*) => {
        mod rcb {
            unsafe extern "C" {
                $(
                    #[link_name = concat!("rc_build_", stringify!($v))]
                    pub fn $v(n: i64, seed: u64) -> *mut u8;
                )*
            }
            pub mod lookup {
                unsafe extern "C" {
                    $(
                        #[link_name = concat!("rc_lookup_", stringify!($v))]
                        pub fn $v(m: *mut u8, n: i64, seed: u64) -> i64;
                    )*
                }
            }
            pub mod fold {
                unsafe extern "C" {
                    $(
                        #[link_name = concat!("rc_fold_", stringify!($v))]
                        pub fn $v(m: *mut u8) -> i64;
                    )*
                }
            }
            pub mod free {
                unsafe extern "C" {
                    $(
                        #[link_name = concat!("rc_free_", stringify!($v))]
                        pub fn $v(m: *mut u8);
                    )*
                }
            }
        }
        const RC_VARIANTS: &[(&str, Build, Lookup, Fold, Free)] = &[
            $((stringify!($v), rcb::$v, rcb::lookup::$v, rcb::fold::$v, rcb::free::$v)),*
        ];
    };
}

variants!(none, elided, naive_plain, naive, naive_atomic);

/// W-7: the cost of counting on one workload, a Map<Int, Int> as an ordered
/// tree. The variants run interleaved (each run measures every variant once,
/// in turn), so heap state and frequency drift fall on all of them alike; each
/// figure is the median over runs. Returns one row per (size, variant).
pub fn rc_cost() -> Vec<String> {
    let mut rows = Vec::new();
    let runs = crate::runs().max(5);
    for (n, lookups, folds) in [(1i64 << 14, 64i64, 64usize), (1 << 20, 2, 8)] {
        // samples[variant][phase] over runs; phase 4 is the total.
        let mut samples = vec![vec![Vec::new(); 5]; RC_VARIANTS.len()];
        let mut check = None;
        for _ in 0..runs {
            for (vi, &(name, build, lookup, fold, free)) in RC_VARIANTS.iter().enumerate() {
                let seed = 0x2545_F491_4F6C_DD1D;
                let t0 = Instant::now();
                let m = unsafe { build(n, seed) };
                let t1 = Instant::now();
                let mut s1 = 0;
                for _ in 0..lookups {
                    s1 += unsafe { lookup(m, n, seed) };
                }
                let t2 = Instant::now();
                let mut s2 = 0;
                for _ in 0..folds {
                    s2 += unsafe { fold(m) };
                }
                let t3 = Instant::now();
                unsafe { free(m) };
                let t4 = Instant::now();
                for (k, d) in [t1 - t0, t2 - t1, t3 - t2, t4 - t3, t4 - t0]
                    .into_iter()
                    .enumerate()
                {
                    samples[vi][k].push(d);
                }
                match check {
                    None => check = Some((s1, s2)),
                    Some(c) => assert_eq!(c, (s1, s2), "variant {name} computed something else"),
                }
            }
        }
        let med = |v: &mut Vec<Duration>| {
            v.sort();
            v[v.len() / 2].as_secs_f64() * 1e3
        };
        let base = med(&mut samples[0][4]);
        for (vi, &(name, ..)) in RC_VARIANTS.iter().enumerate() {
            let p: Vec<f64> = (0..5).map(|k| med(&mut samples[vi][k])).collect();
            rows.push(format!(
                "| Map<Int, Int> of {n} keys: insert all, {lookups}× look up all, {folds}× fold, release — `{name}` | {:.1} ms ({:+.1}%): insert {:.1}, lookup {:.1}, fold {:.1}, release {:.1} |",
                p[4],
                (p[4] / base - 1.0) * 100.0,
                p[0],
                p[1],
                p[2],
                p[3],
            ));
        }
    }
    rows
}
