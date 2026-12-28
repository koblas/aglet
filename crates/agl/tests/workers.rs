//! How many workers a built program asks the host for, and what it does when
//! the host is slow to give one, or has no thread or stack to give (design 997,
//! choices 4 and 8 and "Errors and recovery"; BK-146, BK-149). None of it can be
//! brought about by a program alone, so each is linked with a `pthread_create`
//! or `mmap` of the test's own: clang is a wrapper (`AGL_CLANG`) that adds it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the other suites share more of it.
#[allow(dead_code)]
mod common;

use common::output_within;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Refuses each thread, as `EAGAIN` does, and says so.
const REFUSE: &str = "#include <errno.h>
#include <unistd.h>
int pthread_create(void *t, const void *a, void *(*f)(void *), void *x) {
  (void)t; (void)a; (void)f; (void)x;
  return write(2, \"asked\\n\", 6) == 6 ? EAGAIN : EINVAL;
}
";

/// Takes 100 ms to make a thread.
const SLOW: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <unistd.h>
typedef int make(void *, const void *, void *(*)(void *), void *);
int pthread_create(void *t, const void *a, void *(*f)(void *), void *x) {
  usleep(100000);
  return ((make *)dlsym(RTLD_NEXT, \"pthread_create\"))(t, a, f, x);
}
";

/// Makes two threads and refuses the third, and says so.
const REFUSE_THIRD: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <unistd.h>
typedef int make(void *, const void *, void *(*)(void *), void *);
int pthread_create(void *t, const void *a, void *(*f)(void *), void *x) {
  static int made;
  if (__atomic_add_fetch(&made, 1, __ATOMIC_RELAXED) > 2)
    return write(2, \"asked\\n\", 6) == 6 ? EAGAIN : EINVAL;
  return ((make *)dlsym(RTLD_NEXT, \"pthread_create\"))(t, a, f, x);
}
";

/// Maps the first 64 stacks of 1 GiB, which the runtime reserves at once with
/// room to align them, and then no more, alone or together. The 64 GiB that it
/// reserves for objects are not refused.
const ONE_SLAB: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <sys/mman.h>
typedef void *map(void *, size_t, int, int, int, off_t);
void *mmap(void *p, size_t n, int prot, int flags, int fd, off_t at) {
  static int slabs;
  size_t gib = n >> 30;
  if (prot == PROT_NONE && gib && gib != 64 && slabs) {
    errno = ENOMEM;
    return MAP_FAILED;
  }
  slabs += gib > 64;
  return ((map *)dlsym(RTLD_NEXT, \"mmap\"))(p, n, prot, flags, fd, at);
}
";

/// Two programs that call for a worker again and again: one with calls of
/// `par_map` that are worth a helper, one of which traps, and one whose tasks
/// each have work for some while.
const CASES: [&str; 2] = [
    "0371-build-par-map-counted-nested",
    "0383-build-locked-contended",
];

/// Calls for as long as they are told, which meet no switch point.
const SPIN: &str = "module app

import std.time

fn spin(io: Io, start: time.Instant, ms: Int; n: Int) -> Int {
  if n < 2 || io.clock.now().since(start) >= time.ms(ms) {
    return 1
  }
  return spin(io, start, ms, n: n - 1) + spin(io, start, ms, n: n - 2)
}
";

fn case(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../conformance/agl-run")
        .join(name)
}

/// Where the test of `name` puts its files.
fn dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("workers")
        .join(name);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    dir
}

/// The package at `from` built with the C of `host` linked to it, in [`dir`] of
/// `name`.
fn linked(name: &str, from: &Path, host: &str) -> PathBuf {
    let dir = dir(name);
    let [exe, cc, shim] = ["program", "cc", "host.c"].map(|f| dir.join(f));
    std::fs::write(&shim, host).unwrap();
    let clang = std::env::var("AGL_CLANG").unwrap_or_else(|_| "clang".into());
    let wrapper = format!(
        "#!/bin/sh\nexec '{clang}' -fno-builtin \"$@\" '{}'\n",
        shim.display()
    );
    std::fs::write(&cc, wrapper).unwrap();
    std::fs::set_permissions(&cc, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut agl = Command::new(env!("CARGO_BIN_EXE_agl"));
    agl.arg("build")
        .arg("-o")
        .arg(&exe)
        .env("AGL_CLANG", &cc)
        .current_dir(from);
    let out = output_within(agl, None).expect("`agl build` ends in time");
    assert!(out.status.success(), "{out:?}");
    exe
}

/// What a program of [`SPIN`] and `text` prints on both streams, built with
/// `host` and run on `workers`, with a standard input that stays open and
/// empty.
fn prints(name: &str, text: &str, host: &str, workers: &str) -> (String, String) {
    let dir = dir(name);
    let package = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";
    std::fs::write(dir.join("agl.toml"), package).unwrap();
    std::fs::write(dir.join("src/main.agl"), format!("{SPIN}{text}")).unwrap();
    std::fs::write(dir.join("stdin-hold"), "").unwrap();
    let mut program = Command::new(linked(name, &dir, host));
    program
        .env_remove("AGL_RT_STATS")
        .env("AGL_WORKERS", workers);
    let out = output_within(program, Some(&dir)).expect("the program ends in time");
    assert!(out.status.success(), "{name}: {out:?}");
    let [stdout, stderr] = [out.stdout, out.stderr].map(|s| String::from_utf8(s).unwrap());
    (stdout, stderr)
}

#[test]
fn a_program_asks_for_workers_as_told_and_goes_on_without() {
    for name in CASES {
        asks(name);
    }
}

fn asks(name: &str) {
    let exe = linked(name, &case(name), REFUSE);
    let printed = std::fs::read_to_string(case(name).join("stdout")).unwrap();
    for (workers, asked) in [
        // Once refused it does not ask again, though it has more calls.
        (Some("4"), 1),
        (Some("256"), 1),
        (Some("1"), 0),
        // Not a number of workers it may have: one.
        (Some("0"), 0),
        (Some("257"), 0),
        (Some("x"), 0),
        (Some(""), 0),
        (None, 0),
    ] {
        let mut program = Command::new(&exe);
        program.env_remove("AGL_RT_STATS").env_remove("AGL_WORKERS");
        if let Some(n) = workers {
            program.env("AGL_WORKERS", n);
        }
        let out = output_within(program, None).expect("the program ends in time");
        assert!(out.status.success(), "AGL_WORKERS={workers:?}: {out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), printed);
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            "asked\n".repeat(asked),
            "{name}, AGL_WORKERS={workers:?}"
        );
    }
}

/// While the third worker is being made for the `par_map`, `busy` spawns a
/// task on the second and goes on in calls. The third goes straight to an item
/// that outlasts those calls, so the fourth has to run the task.
#[test]
fn a_task_made_ready_while_a_worker_is_made_runs_though_that_one_helps() {
    let text = "
fn fib(n: Int) -> Int {
  if n < 2 {
    return n
  }
  return fib(n - 1) + fib(n - 2)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  return io.group(fn(g) -> Result<(), Cancelled> {
    let busy = g.spawn(fn(t) {
      t.group(fn(h) {
        let _ = spin(h.io, h.io.clock.now(), 40, n: 80)
        let begun = h.io.clock.now()
        let late = h.spawn(fn(u) { u.clock.now() })
        let _ = spin(h.io, begun, 500, n: 80)
        let ended = h.io.clock.now()
        return late.join() < ended
      })
    })
    let xs = [27, 43, 43].par_map(fib)
    return g.io.console.print(f\"{xs.len()} items; it ran during the calls: {busy.join()}\")
  })
}
";
    let (out, _) = prints("slow", text, SLOW, "4");
    assert_eq!(out, "3 items; it ran during the calls: true\n");
}

/// Three workers are made at first, for calls that keep each busy. Then one
/// waits for standard input. `main` spawns two tasks and goes on in calls; the worker that watches takes the first, and asks for a
/// fourth worker to look after the second. There is none, so the one that waits
/// has to.
#[test]
fn a_task_left_to_a_worker_that_cannot_be_made_goes_to_one_that_sleeps() {
    let text = "
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  return io.group(fn(g) -> Result<(), Cancelled> {
    let start = g.io.clock.now()
    let one = g.spawn(fn(t) { spin(t, start, 60, n: 80) })
    let two = g.spawn(fn(t) { spin(t, start, 60, n: 80) })
    let _ = spin(g.io, start, 60, n: 80)
    let made = one.join() + two.join()
    g.io.clock.sleep(time.ms(20))?
    let line = g.spawn(fn(t) { t.console.read_line().is_ok() })
    g.io.clock.sleep(time.ms(20))?
    let _ = spin(g.io, g.io.clock.now(), 40, n: 80)
    let begun = g.io.clock.now()
    let first = g.spawn(fn(t) {
      let at = t.clock.now()
      let _ = spin(t, at, 400, n: 80)
      return at
    })
    let second = g.spawn(fn(t) {
      let at = t.clock.now()
      let _ = spin(t, at, 400, n: 80)
      return at
    })
    let _ = spin(g.io, begun, 400, n: 80)
    let ended = g.io.clock.now()
    let both = first.join() < ended && second.join() < ended
    line.cancel()
    assert made > 0, \"each made a call\"
    return g.io.console.print(f\"both ran during the calls: {both}\")
  })
}
";
    let (out, err) = prints("third", text, REFUSE_THIRD, "4");
    assert_eq!(out, "both ran during the calls: true\n");
    assert_eq!(err, "asked\n");
}

/// Tasks take every stack that the host maps, and the next is refused. The group
/// can still wait for them, though all sleep: the worker has the stack that it
/// does that on.
#[test]
fn a_program_whose_tasks_took_every_stack_can_wait() {
    let text = "
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let ended = io.isolate(fn(inner) {
    inner.group(fn(g) {
      for _ in 0..<70 {
        g.spawn(fn(t) {
          t.shielded(time.seconds(5), fn(s) { s.clock.sleep(time.ms(50)).is_ok() }) == TimedOut
        })
          .cancel()
      }
    })
  })
  return match ended {
    Ok(_) => io.console.print(\"no task was refused\"),
    Err(trap) => io.console.print(trap.message),
  }
}
";
    let (out, _) = prints("stacks", text, ONE_SLAB, "1");
    assert_eq!(out, "could not start a task\n");
}
