//! G2 spikes (#696, #699): measures the green-thread runtime and the LLVM IR
//! workloads that call it. One command runs everything (README.md has the
//! Linux commands):
//!
//!     devenv shell -- cargo run --release --manifest-path spike/llvm-runtime/Cargo.toml
//!
//! An argument picks one section: `runtime` (#696's table), `lower` (#699's
//! lowering proofs and counting cost) or `risks` (#699's open risks).
//!
//! Environment: AGL_RUNS (repeats, median reported, default 5), AGL_WORKERS
//! (N, default: performance cores), AGL_STACK_KIB (stack reserve, default
//! 256), AGL_SLICE_US (time slice, default 1000).

mod lower;
mod risks;
mod rt;

use rt::chan::{self, Chan};
use rt::sched::{self, Options};
use rt::trap;
use std::hint::black_box;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

unsafe extern "C-unwind" {
    fn sieve_main_check(args: *mut u8);
    fn sieve_main_nocheck(args: *mut u8);
    fn fanin_main(args: *mut u8);
    fn trap_task(arg: *mut u8);
    fn notrap_task(arg: *mut u8);
}

unsafe extern "C" {
    fn pure_sieve_check(n: i64) -> i64;
    fn pure_sieve_nocheck(n: i64) -> i64;
    fn pure_sieve_strip(n: i64) -> i64;
    fn c_dummy(x: i64) -> i64;
}

// ---- Running Rust closures as tasks ----

type BoxedFn = Box<dyn FnOnce() + Send>;

unsafe extern "C-unwind" fn call_boxed(arg: *mut u8) {
    // SAFETY: arg came from Box::into_raw in `go` or `run_root`.
    let f = unsafe { Box::from_raw(arg.cast::<BoxedFn>()) };
    f()
}

fn boxed(f: impl FnOnce() + Send + 'static) -> *mut u8 {
    let b: Box<BoxedFn> = Box::new(Box::new(f));
    Box::into_raw(b).cast()
}

fn go(f: impl FnOnce() + Send + 'static) {
    rt::rt_spawn(call_boxed, boxed(f));
}

fn run_root(workers: usize, f: impl FnOnce() + Send + 'static) {
    sched::run(
        Options {
            workers,
            ..Options::default()
        },
        call_boxed,
        boxed(f),
    );
}

/// A channel handle that can move into a task closure.
#[derive(Clone, Copy)]
struct Ch(*mut Chan);
// SAFETY: channels are shared between tasks by design; their state is locked.
unsafe impl Send for Ch {}
unsafe impl Sync for Ch {}

impl Ch {
    fn new(cap: usize) -> Ch {
        Ch(Chan::new(cap, 1))
    }
    fn send(self, v: i64) -> bool {
        // SAFETY: the bench keeps every channel alive until its tasks end.
        unsafe { chan::send(self.0, v) == 0 }
    }
    fn recv(self) -> Option<i64> {
        let mut v = 0;
        // SAFETY: as above.
        (unsafe { chan::recv(self.0, &mut v) } == 0).then_some(v)
    }
    fn close(self) {
        // SAFETY: as above.
        unsafe { chan::close(self.0) }
    }
}

// ---- Measurement helpers ----

fn runs() -> usize {
    std::env::var("AGL_RUNS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(5)
}

fn median(mut f: impl FnMut() -> Duration) -> Duration {
    let mut v: Vec<Duration> = (0..runs()).map(|_| f()).collect();
    v.sort();
    v[v.len() / 2]
}

fn ns(d: Duration, per: u64) -> f64 {
    d.as_nanos() as f64 / per as f64
}

fn sysctl(name: &str) -> Option<String> {
    let out = Command::new("sysctl").arg("-n").arg(name).output().ok()?;
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn n_workers() -> usize {
    if let Some(n) = std::env::var("AGL_WORKERS")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return n;
    }
    sysctl("hw.perflevel0.physicalcpu")
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(4, |n| n.get()))
}

/// Blocks the calling task until `pred` holds, yielding in between.
fn wait_until(pred: impl Fn() -> bool) {
    while !pred() {
        rt::rt_yield();
    }
}

// ---- The measurements ----

fn idle_memory(k: usize) -> (f64, f64) {
    let result = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let r = result.clone();
    run_root(1, move || {
        let ch = Ch::new(0);
        let parked = Arc::new(AtomicUsize::new(0));
        let before = rt::sys::footprint();
        for _ in 0..k {
            let p = parked.clone();
            go(move || {
                p.fetch_add(1, Ordering::Relaxed);
                let _ = ch.recv();
            });
        }
        let p = parked.clone();
        wait_until(move || p.load(Ordering::Relaxed) == k);
        let after = rt::sys::footprint();
        r.0.store(after.saturating_sub(before), Ordering::Relaxed);
        r.1.store(sched::stacks_mapped() as u64, Ordering::Relaxed);
        ch.close();
    });
    let bytes = result.0.load(Ordering::Relaxed) as f64 / k as f64;
    let reserved = Options::default().stack_len as f64;
    (bytes, reserved)
}

/// Spawn, run and end `k` empty tasks: (cold stacks, pooled stacks), ns/task.
fn spawn_cost(k: usize) -> (f64, f64) {
    let out = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let o = out.clone();
    run_root(1, move || {
        for round in 0..2 {
            let done = Arc::new(AtomicUsize::new(0));
            let t0 = Instant::now();
            for _ in 0..k {
                let d = done.clone();
                go(move || {
                    d.fetch_add(1, Ordering::Relaxed);
                });
            }
            let d = done.clone();
            wait_until(move || d.load(Ordering::Relaxed) == k);
            let el = t0.elapsed().as_nanos() as u64;
            if round == 0 { &o.0 } else { &o.1 }.store(el, Ordering::Relaxed);
        }
    });
    (
        out.0.load(Ordering::Relaxed) as f64 / k as f64,
        out.1.load(Ordering::Relaxed) as f64 / k as f64,
    )
}

static mut RAW_MAIN: *mut u8 = std::ptr::null_mut();
static mut RAW_CO: *mut u8 = std::ptr::null_mut();

extern "C" fn raw_co(_: *mut u8) -> ! {
    loop {
        // SAFETY: only this coroutine and `raw_switch` touch the statics, on one thread.
        unsafe { rt::arch::rt_switch(&raw mut RAW_CO, RAW_MAIN) };
    }
}

/// The bare context switch, no scheduler: ns per switch.
fn raw_switch(m: u64) -> f64 {
    let stack = rt::stack::Stack::new(64 * 1024).expect("stack");
    // SAFETY: single-threaded ping-pong between this frame and `raw_co`.
    unsafe {
        RAW_CO = rt::arch::init_stack(stack.top(), raw_co, std::ptr::null_mut());
        let d = median(|| {
            let t0 = Instant::now();
            for _ in 0..m {
                rt::arch::rt_switch(&raw mut RAW_MAIN, RAW_CO);
            }
            t0.elapsed()
        });
        ns(d, 2 * m)
    }
}

/// Two tasks yielding to each other on one worker: ns per yield. The root
/// parks on a channel meanwhile, so only the two tasks rotate.
fn yield_cost(m: u64) -> f64 {
    let d = median(|| {
        let t = Arc::new(AtomicU64::new(0));
        let t2 = t.clone();
        run_root(1, move || {
            let done = Ch::new(2);
            let t0 = Instant::now();
            for _ in 0..2 {
                go(move || {
                    for _ in 0..m {
                        rt::rt_yield();
                    }
                    done.send(1);
                });
            }
            done.recv();
            done.recv();
            t2.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
        });
        Duration::from_nanos(t.load(Ordering::Relaxed))
    });
    ns(d, 2 * m)
}

/// Ping-pong over two one-slot channels: ns per one-way hand-off.
fn handoff(workers: usize, m: u64) -> f64 {
    let d = median(|| {
        let t = Arc::new(AtomicU64::new(0));
        let t2 = t.clone();
        run_root(workers, move || {
            let (a, b) = (Ch::new(1), Ch::new(1));
            go(move || {
                while let Some(v) = a.recv() {
                    b.send(v);
                }
                b.close();
            });
            let t0 = Instant::now();
            for i in 0..m as i64 {
                a.send(i);
                black_box(b.recv());
            }
            t2.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
            a.close();
            while b.recv().is_some() {}
        });
        Duration::from_nanos(t.load(Ordering::Relaxed))
    });
    ns(d, 2 * m)
}

#[repr(C)]
struct SieveArgs {
    n: i64,
    sum: i64,
}

fn sieve(workers: usize, n: i64, check: bool) -> (Duration, i64) {
    let mut sum = 0;
    let d = median(|| {
        let mut args = SieveArgs { n, sum: 0 };
        let entry = if check {
            sieve_main_check
        } else {
            sieve_main_nocheck
        };
        let t0 = Instant::now();
        sched::run(
            Options {
                workers,
                ..Options::default()
            },
            entry,
            (&raw mut args).cast(),
        );
        sum = args.sum;
        t0.elapsed()
    });
    (d, sum)
}

#[repr(C)]
struct FaninArgs {
    p: i64,
    m: i64,
    cap: i64,
    tick_ns: i64,
    sum: i64,
    count: i64,
    ticks: i64,
}

fn fanin(workers: usize, p: i64, m: i64) -> (Duration, i64, i64) {
    let mut last = (0, 0);
    let d = median(|| {
        let mut args = FaninArgs {
            p,
            m,
            cap: 16,
            tick_ns: 1_000_000,
            sum: 0,
            count: 0,
            ticks: 0,
        };
        let t0 = Instant::now();
        sched::run(
            Options {
                workers,
                ..Options::default()
            },
            fanin_main,
            (&raw mut args).cast(),
        );
        let el = t0.elapsed();
        let total = p * m;
        assert_eq!(args.count, total, "fan-in lost messages");
        assert_eq!(args.sum, total * (total - 1) / 2, "fan-in sum");
        last = (args.count, args.ticks);
        el
    });
    (d, last.0, last.1)
}

type PureFn = unsafe extern "C" fn(i64) -> i64;

/// The pure sieve alone in one task on one worker.
fn pure(n: i64, f: PureFn) -> (Duration, i64) {
    let mut result = 0;
    let d = median(|| {
        let out = Arc::new((AtomicU64::new(0), AtomicI64::new(0)));
        let o = out.clone();
        run_root(1, move || {
            let t0 = Instant::now();
            // SAFETY: plain compiled functions.
            let c = unsafe { f(n) };
            o.0.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
            o.1.store(c, Ordering::Relaxed);
        });
        result = out.1.load(Ordering::Relaxed);
        Duration::from_nanos(out.0.load(Ordering::Relaxed))
    });
    (d, result)
}

/// One worker: a hot pure loop beside a ping-pong pair. Returns the longest
/// gap the ping-pong saw while the loop ran, and the loop's own time.
fn starvation(n: i64, reps: usize, f: PureFn) -> (Duration, Duration) {
    let out = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let o = out.clone();
    run_root(1, move || {
        let hot_done = Arc::new(AtomicBool::new(false));
        let (a, b) = (Ch::new(1), Ch::new(1));
        go(move || {
            while let Some(v) = a.recv() {
                b.send(v);
            }
            b.close();
        });
        let h = hot_done.clone();
        let o2 = o.clone();
        go(move || {
            let t0 = Instant::now();
            for _ in 0..reps {
                // SAFETY: plain compiled functions.
                black_box(unsafe { f(n) });
            }
            o2.1.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
            h.store(true, Ordering::Release);
        });
        let mut worst = Duration::ZERO;
        let mut last = Instant::now();
        while !hot_done.load(Ordering::Acquire) {
            a.send(1);
            black_box(b.recv());
            let now = Instant::now();
            worst = worst.max(now - last);
            last = now;
        }
        a.close();
        while b.recv().is_some() {}
        o.0.store(worst.as_nanos() as u64, Ordering::Relaxed);
    });
    (
        Duration::from_nanos(out.0.load(Ordering::Relaxed)),
        Duration::from_nanos(out.1.load(Ordering::Relaxed)),
    )
}

/// A foreign call made directly on the task stack, and one switched to the
/// worker's OS stack: ns per call.
fn ccall(m: u64) -> (f64, f64) {
    let out = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
    let o = out.clone();
    run_root(1, move || {
        let f: unsafe extern "C" fn(i64) -> i64 = black_box(c_dummy);
        let mut acc = 0i64;
        let d = median(|| {
            let t0 = Instant::now();
            for i in 0..m as i64 {
                // SAFETY: c_dummy is a plain function.
                acc = acc.wrapping_add(unsafe { f(black_box(i)) });
            }
            t0.elapsed()
        });
        o.0.store(d.as_nanos() as u64, Ordering::Relaxed);
        let d = median(|| {
            let t0 = Instant::now();
            for i in 0..m as i64 {
                acc = acc.wrapping_add(sched::ccall(f, black_box(i)));
            }
            t0.elapsed()
        });
        o.1.store(d.as_nanos() as u64, Ordering::Relaxed);
        black_box(acc);
    });
    (
        out.0.load(Ordering::Relaxed) as f64 / m as f64,
        out.1.load(Ordering::Relaxed) as f64 / m as f64,
    )
}

struct TrapReport {
    traps: usize,
    code: i64,
    live_before: i64,
    live_after: i64,
    abandoned: usize,
    closed: usize,
    others_done: usize,
    per_trap_ns: f64,
}

fn trap_demo(workers: usize) -> TrapReport {
    let traps0 = trap::TRAPS.load(Ordering::Relaxed);
    let live_before = trap::LIVE_COUNTED.load(Ordering::Relaxed);
    let others = Arc::new(AtomicUsize::new(0));
    let o = others.clone();
    run_root(workers, move || {
        for _ in 0..4 {
            rt::rt_spawn(notrap_task, std::ptr::null_mut());
        }
        rt::rt_spawn(trap_task, std::ptr::null_mut());
        // Unrelated tasks keep working through the trap.
        let (a, b) = (Ch::new(1), Ch::new(1));
        let o2 = o.clone();
        go(move || {
            while let Some(v) = a.recv() {
                b.send(v);
            }
            b.close();
            o2.fetch_add(1, Ordering::Relaxed);
        });
        for i in 0..10_000 {
            a.send(i);
            b.recv();
        }
        a.close();
        while b.recv().is_some() {}
    });
    let traps = trap::TRAPS.load(Ordering::Relaxed) - traps0;
    let code = trap::LAST_CODE.load(Ordering::Relaxed);
    let live_after = trap::LIVE_COUNTED.load(Ordering::Relaxed);
    let abandoned = trap::ABANDONED.load(Ordering::Relaxed);
    let closed = trap::CLOSED.load(Ordering::Relaxed);

    // Cost of a trap: spawn k trapping tasks (five frames unwound each).
    let k = 20_000;
    let t = Arc::new(AtomicU64::new(0));
    let t2 = t.clone();
    run_root(1, move || {
        let t0 = Instant::now();
        for _ in 0..k {
            rt::rt_spawn(trap_task, std::ptr::null_mut());
        }
        let base = trap::TRAPS.load(Ordering::Relaxed);
        wait_until(move || trap::TRAPS.load(Ordering::Relaxed) >= base + k);
        t2.store(t0.elapsed().as_nanos() as u64, Ordering::Relaxed);
    });
    let (sk, _) = spawn_cost(k);
    let per_trap_ns = t.load(Ordering::Relaxed) as f64 / k as f64 - sk;
    TrapReport {
        traps,
        code,
        live_before,
        live_after,
        abandoned,
        closed,
        others_done: others.load(Ordering::Relaxed),
        per_trap_ns,
    }
}

#[inline(never)]
fn recurse(depth: u64) -> u64 {
    let mut buf = [0u8; 512];
    buf[(depth % 512) as usize] = depth as u8;
    black_box(&mut buf);
    if depth == u64::MAX {
        0
    } else {
        recurse(depth + 1).wrapping_add(buf[3] as u64)
    }
}

/// Child-process mode: one task overflows its stack. GT-6: the process
/// ends; with the handler it says why first.
fn overflow_child(handled: bool) {
    let opts = Options {
        workers: 1,
        overflow_handler: handled,
        ..Options::default()
    };
    sched::run(
        opts,
        call_boxed,
        boxed(move || {
            go(|| {
                black_box(recurse(0));
            });
        }),
    );
    println!("process survived");
}

fn machine() -> String {
    if let Some(cpu) = sysctl("machdep.cpu.brand_string") {
        return format!("{cpu}, {}", std::env::consts::OS);
    }
    let info = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let model = info
        .lines()
        .find(|l| l.starts_with("model name"))
        .and_then(|l| l.split(':').nth(1))
        .map(|s| s.trim().to_string())
        .or_else(|| std::env::var("AGL_HOST_CPU").ok().filter(|s| !s.is_empty()))
        .unwrap_or_else(|| "unknown CPU".into());
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    let note = std::env::var("AGL_PLATFORM_NOTE").unwrap_or_default();
    format!(
        "{model}, {} {} Linux {}{}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        kernel.trim(),
        if note.is_empty() {
            String::new()
        } else {
            format!(" ({note})")
        }
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    trap::install_quiet_hook();
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    match arg(1) {
        "overflow" => return overflow_child(arg(2) == "handled"),
        "probe" => return risks::probe_child(arg(2) == "on"),
        "rtcheck" => return risks::rtcheck_child(),
        "unwind-switch" => return risks::unwind_switch_child(),
        "maps" => return risks::maps_child(),
        "spawn" => return risks::spawn_until_fail(arg(2).parse().unwrap_or(40_000)),
        _ => {}
    }
    let section = arg(1);
    let all = section.is_empty() || section == "all";

    let nw = n_workers();
    println!("# G2 spikes: green-thread runtime and lowerings on LLVM (#696, #699)\n");
    println!(
        "machine: {} | {} logical CPUs, {} performance cores | page {} B | N = {nw} workers | median of {} runs\n",
        machine(),
        std::thread::available_parallelism().map_or(0, |n| n.get()),
        sysctl("hw.perflevel0.physicalcpu").unwrap_or_else(|| "?".into()),
        rt::sys::page_size(),
        runs()
    );
    println!("| Measurement | Result |\n| --- | --- |");
    if all || section == "runtime" {
        runtime_table(nw);
    }
    if all || section == "lower" {
        for row in lower::cow()
            .into_iter()
            .chain(lower::crossing(nw))
            .chain(lower::defer())
            .chain([lower::group_trap(nw)])
            .chain(lower::traces())
            .chain(lower::rc_cost())
        {
            println!("{row}");
        }
    }
    if all || section == "risks" {
        println!(
            "| Stack probes: a 64 KiB frame on a 32 KiB stack above a canary mapping, without probes | {} |",
            risks::child(&["probe", "off"])
        );
        println!(
            "| Stack probes: the same frame with `\"probe-stack\"=\"inline-asm\"` | {} |",
            risks::child(&["probe", "on"])
        );
        println!(
            "| Runtime call made within 8 KiB of the guard page (entry check, headroom 16 KiB) | {} |",
            risks::child(&["rtcheck"])
        );
        println!(
            "| Entry check cost (inlined, plus the non-inlined TLS call that finds the running task) | {:.2} ns |",
            risks::check_cost()
        );
        println!(
            "| A landing pad that yields while a trap unwinds | {} |",
            risks::child(&["unwind-switch"])
        );
        if cfg!(target_os = "linux") {
            println!("| vm.max_map_count | {} |", risks::child(&["maps"]));
            let limit: usize = std::fs::read_to_string("/proc/sys/vm/max_map_count")
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(65530);
            let target = limit / 2 + 5000;
            println!(
                "| {target} idle tasks under vm.max_map_count = {limit} | {} |",
                risks::child(&["spawn", &target.to_string()])
            );
        }
    }
}

fn runtime_table(nw: usize) {
    let (bytes, reserved) = idle_memory(100_000);
    println!(
        "| Memory per idle task (100k parked on recv) | {:.0} B committed, {:.0} KiB reserved |",
        bytes,
        reserved / 1024.0
    );
    let (cold, warm) = spawn_cost(100_000);
    println!(
        "| Spawn + run + end an empty task | {cold:.0} ns fresh stack, {warm:.0} ns pooled stack |"
    );
    println!(
        "| Context switch, bare (`rt_switch`) | {:.1} ns |",
        raw_switch(5_000_000)
    );
    println!(
        "| Yield, task to scheduler to task | {:.1} ns |",
        yield_cost(1_000_000)
    );
    println!(
        "| Channel hand-off, one way, 1 worker | {:.0} ns |",
        handoff(1, 500_000)
    );
    println!(
        "| Channel hand-off, one way, 2 workers (the pair stays on one worker: `runnext` is not stolen) | {:.0} ns |",
        handoff(2, 200_000)
    );

    for n in [1000, 2000] {
        for check in [false, true] {
            let (d1, s1) = sieve(1, n, check);
            let (dn, sn) = sieve(nw, n, check);
            assert_eq!(s1, sn);
            if n == 1000 {
                assert_eq!(s1, 3_682_913, "sum of the first 1000 primes");
            }
            println!(
                "| coro-prime-sieve n={n}, filter check {} (whole run, incl. thread start and stop) | 1 worker {:.1} ms, {nw} workers {:.1} ms |",
                if check { "on" } else { "off" },
                d1.as_secs_f64() * 1e3,
                dn.as_secs_f64() * 1e3,
            );
        }
    }

    let (p, m) = (8, 250_000);
    let (d1, c1, t1) = fanin(1, p, m);
    let (dn, _, tn) = fanin(nw, p, m);
    println!(
        "| Fan-in: {p} producers x {m}, select over {} arms incl. 1 ms timer (whole run) | 1 worker {:.1} M msg/s ({t1} ticks), {nw} workers {:.1} M msg/s ({tn} ticks) |",
        p + 1,
        c1 as f64 / d1.as_secs_f64() / 1e6,
        c1 as f64 / dn.as_secs_f64() / 1e6,
    );

    let n = 20_000_000;
    let (off, c_off) = pure(n, pure_sieve_nocheck);
    let (on, c_on) = pure(n, pure_sieve_check);
    let (strip, c_strip) = pure(n, pure_sieve_strip);
    assert_eq!(
        (c_off, c_on, c_strip),
        (1_270_607, 1_270_607, 1_270_607),
        "primes below 20M"
    );
    let pct = |d: Duration| (d.as_secs_f64() / off.as_secs_f64() - 1.0) * 100.0;
    println!(
        "| Pure sieve n=20M: check off / every back-edge / once per 4096-iteration strip | {:.1} ms / {:.1} ms ({:+.1}%) / {:.1} ms ({:+.1}%) |",
        off.as_secs_f64() * 1e3,
        on.as_secs_f64() * 1e3,
        pct(on),
        strip.as_secs_f64() * 1e3,
        pct(strip),
    );
    for (name, f) in [
        ("off", pure_sieve_nocheck as PureFn),
        ("every back-edge", pure_sieve_check),
        ("per strip", pure_sieve_strip),
    ] {
        let (gap, hot) = starvation(n, 5, f);
        println!(
            "| Ping-pong beside a hot pure loop, 1 worker, check {name} | longest stall {:.2} ms; loop took {:.0} ms |",
            gap.as_secs_f64() * 1e3,
            hot.as_secs_f64() * 1e3,
        );
    }

    let (direct, switched) = ccall(10_000_000);
    println!(
        "| Dummy C call: on task stack / switched to worker stack | {direct:.2} ns / {switched:.2} ns (+{:.2} ns) |",
        switched - direct
    );

    let tr = trap_demo(nw.min(4));
    println!(
        "| Trap in one task (question 3) | {} trap (code {}), counted values live {} -> {}, abandon actions {}, normal closes {}, other tasks finished {}, process alive |",
        tr.traps, tr.code, tr.live_before, tr.live_after, tr.abandoned, tr.closed, tr.others_done
    );
    println!(
        "| Trap cost, unwinding 5 frames | {:.0} ns per trap |",
        tr.per_trap_ns
    );
    println!(
        "| Stack overflow, no handler | {} |",
        risks::child(&["overflow", "default"])
    );
    println!(
        "| Stack overflow, guard-page handler (GT-6: report, then end the process) | {} |",
        risks::child(&["overflow", "handled"])
    );
}
