//! #699: the open risks from #697 that were cheap to close. Each demo that
//! must end the process runs in a child (`spike <mode>`), and the parent
//! reports how the child ended.

use crate::rt::{self, sched, stack::Stack, sys, trap};
use crate::{boxed, call_boxed, go, median, ns};
use std::hint::black_box;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Instant;

unsafe extern "C" {
    fn big_frame_probed();
    fn big_frame_unprobed();
}

unsafe extern "C-unwind" {
    fn unwind_switch_task(arg: *mut u8);
}

#[unsafe(no_mangle)]
pub extern "C" fn probe_sink(p: *mut u8) {
    black_box(p);
}

/// Runs the child `self <args>` and says how it ended: its stdout, the last
/// line of its stderr, and the signal or exit status.
pub fn child(args: &[&str]) -> String {
    let exe = std::env::current_exe().expect("current exe");
    let out = Command::new(exe).args(args).output().expect("run child");
    let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&out.stderr);
    let last_err = stderr
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim()
        .to_string();
    let how = {
        use std::os::unix::process::ExitStatusExt;
        match out.status.signal() {
            Some(sig) => format!("killed by signal {sig}"),
            None => format!("exit {}", out.status.code().unwrap_or(-1)),
        }
    };
    let mut parts = vec![how];
    if !last_err.is_empty() {
        parts.push(format!("stderr: \"{last_err}\""));
    }
    if !stdout.is_empty() {
        parts.push(format!("stdout: \"{stdout}\""));
    }
    parts.join("; ")
}

static mut PROBE_MAIN: *mut u8 = std::ptr::null_mut();
static mut PROBE_CO: *mut u8 = std::ptr::null_mut();

extern "C" fn probe_co(arg: *mut u8) -> ! {
    // SAFETY: arg is a pointer to the function to call.
    let f: unsafe extern "C" fn() = unsafe { std::mem::transmute(arg) };
    unsafe { f() };
    // SAFETY: back to `probe_child`, which never resumes this context.
    unsafe { rt::arch::rt_switch(&raw mut PROBE_CO, PROBE_MAIN) };
    std::process::abort()
}

/// Child: a 64 KiB frame on a 32 KiB stack whose guard page sits on top of a
/// canary mapping. Unprobed, the frame writes into the canary; probed, it
/// hits the guard page.
pub fn probe_child(probed: bool) {
    let page = sys::page_size();
    let canary_len = 256 * 1024;
    let stack_len = 32 * 1024;
    let total = canary_len + page + stack_len;
    // SAFETY: one fresh mapping, carved into canary | guard | stack.
    unsafe {
        let base = sys::mmap(
            std::ptr::null_mut(),
            total,
            sys::PROT_READ | sys::PROT_WRITE,
            sys::MAP_PRIVATE | sys::MAP_ANON,
            -1,
            0,
        ) as *mut u8;
        assert!(base as isize != -1, "mmap");
        std::ptr::write_bytes(base, 0xAA, canary_len);
        let guard = base.add(canary_len);
        assert_eq!(sys::mprotect(guard.cast(), page, sys::PROT_NONE), 0);
        trap::EXTRA_GUARD[0].store(guard as usize, Ordering::Relaxed);
        trap::EXTRA_GUARD[1].store(guard as usize + page, Ordering::Relaxed);
        trap::install_overflow_handler();
        trap::install_altstack();
        let f: unsafe extern "C" fn() = if probed {
            big_frame_probed
        } else {
            big_frame_unprobed
        };
        PROBE_CO = rt::arch::init_stack(base.add(total), probe_co, f as *mut u8);
        rt::arch::rt_switch(&raw mut PROBE_MAIN, PROBE_CO);
        let canary = std::slice::from_raw_parts(base, canary_len);
        let changed = canary.iter().filter(|&&b| b != 0xAA).count();
        println!("no fault; {changed} canary bytes below the guard page were overwritten");
    }
}

#[inline(never)]
fn descend_then_call(guard_hi: usize) {
    let mut buf = [0u8; 256];
    black_box(&mut buf);
    let sp = &raw const buf as usize;
    if sp > guard_hi + 8 * 1024 {
        descend_then_call(guard_hi);
    } else {
        // Within 8 KiB of the guard page: less than a runtime call's headroom.
        rt::rt_yield();
        println!("the runtime call returned");
    }
}

/// Child: a task recurses to within 8 KiB of its guard page, then makes a
/// runtime call.
pub fn rtcheck_child() {
    let opts = sched::Options {
        workers: 1,
        ..Default::default()
    };
    sched::run(
        opts,
        call_boxed,
        boxed(|| {
            let t = sched::cur_task();
            // SAFETY: t is the running task.
            let (_, hi) = unsafe { (*t).stack.guard() };
            descend_then_call(hi);
        }),
    );
}

/// Child: a landing pad that yields while a trap unwinds.
pub fn unwind_switch_child() {
    let opts = sched::Options {
        workers: 2,
        ..Default::default()
    };
    sched::run(opts, unwind_switch_task, std::ptr::null_mut());
    println!("the unwind finished");
}

/// Cost of the entry check, measured on a task.
pub fn check_cost() -> f64 {
    let m = 50_000_000u64;
    let out = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let o = out.clone();
    let opts = sched::Options {
        workers: 1,
        ..Default::default()
    };
    sched::run(
        opts,
        call_boxed,
        boxed(move || {
            let d = median(|| {
                let t0 = Instant::now();
                for _ in 0..m {
                    sched::check_stack();
                    black_box(());
                }
                t0.elapsed()
            });
            o.store(d.as_nanos() as u64, Ordering::Relaxed);
        }),
    );
    ns(
        std::time::Duration::from_nanos(out.load(Ordering::Relaxed)),
        m,
    )
}

fn maps_lines() -> usize {
    std::fs::read_to_string("/proc/self/maps").map_or(0, |s| s.lines().count())
}

/// Child (Linux): how many task stacks fit under `vm.max_map_count`, and
/// whether carving them from one reservation changes the count of mappings.
pub fn maps_child() {
    let limit = std::fs::read_to_string("/proc/sys/vm/max_map_count").unwrap_or_default();
    let before = maps_lines();
    let mut stacks = Vec::new();
    let mut per = 0.0;
    while let Some(s) = Stack::new(256 * 1024) {
        stacks.push(s);
        if stacks.len() == 1000 {
            per = (maps_lines() - before) as f64 / 1000.0;
        }
        if stacks.len() >= 400_000 {
            break;
        }
    }
    let n = stacks.len();
    drop(stacks);

    // Carved: one reservation of k stacks, a guard page at the bottom of each.
    let k = 1000;
    let page = sys::page_size();
    let len = 256 * 1024;
    let before = maps_lines();
    // SAFETY: a fresh reservation, then mprotect inside it.
    let carved = unsafe {
        let base = sys::mmap(
            std::ptr::null_mut(),
            k * len,
            sys::PROT_READ | sys::PROT_WRITE,
            sys::MAP_PRIVATE | sys::MAP_ANON,
            -1,
            0,
        ) as *mut u8;
        for i in 0..k {
            sys::mprotect(base.add(i * len).cast(), page, sys::PROT_NONE);
        }
        (maps_lines() - before) as f64 / k as f64
    };
    println!(
        "vm.max_map_count {}; separate stacks before mmap failed: {n} ({per:.2} mappings each); carved from one reservation: {carved:.2} mappings per stack",
        limit.trim()
    );
}

/// Starts one idle task per stack until the runtime cannot map another;
/// used with a raised limit to show the count scales with it.
pub fn spawn_until_fail(target: usize) {
    let opts = sched::Options {
        workers: 1,
        ..Default::default()
    };
    let made = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let m = made.clone();
    sched::run(
        opts,
        call_boxed,
        boxed(move || {
            let ch = crate::Ch::new(0);
            for _ in 0..target {
                go(move || {
                    ch.recv();
                });
                m.fetch_add(1, Ordering::Relaxed);
            }
            // Let every task park, then release them.
            rt::rt_yield();
            ch.close();
        }),
    );
    println!("{} idle tasks ran and ended", made.load(Ordering::Relaxed));
}
