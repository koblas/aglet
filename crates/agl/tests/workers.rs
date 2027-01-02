//! How many workers a built program has and asks the host for, and what it does when
//! the host is slow to give one, or has no thread or stack to give (design 997,
//! choices 4 and 8 and "Errors and recovery"; BK-146, BK-149). None of it can be
//! brought about by a program alone, so each is linked with a `pthread_create`,
//! `mmap` or `mprotect` of the test's own: clang is a wrapper (`AGL_CLANG`)
//! that adds it.

// reason: a test harness; a failed setup step should stop the test.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

// reason: the other suites share more of it.
#[allow(dead_code)]
mod common;

use common::output_within;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A host of `TEST_CORES` cores, that says so when it is asked how many it has.
/// On Linux only the first question that the runtime asks says so, and the host
/// has the quota that the file at `TEST_QUOTA` holds, or none.
const CORES: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <stdarg.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
static int cores(void) {
  if (write(2, \"counted\\n\", 8) != 8)
    _exit(3);
  return atoi(getenv(\"TEST_CORES\"));
}
#ifdef __APPLE__
long sysconf(int name) {
  if (name == _SC_NPROCESSORS_ONLN)
    return cores();
  return ((long (*)(int))dlsym(RTLD_NEXT, \"sysconf\"))(name);
}
#else
long sysconf(int name) {
  if (name == _SC_NPROCESSORS_ONLN)
    return atoi(getenv(\"TEST_CORES\"));
  return ((long (*)(int))dlsym(RTLD_NEXT, \"sysconf\"))(name);
}
int sched_getaffinity(int pid, size_t size, void *mask) {
  (void)pid;
  memset(mask, 0, size);
  for (int i = 0, n = cores(); i < n; i++)
    ((unsigned long *)mask)[i / 64] |= 1ul << i % 64;
  return 0;
}
int openat(int dir, const char *at, int flags, ...) {
  va_list more;
  va_start(more, flags);
  int mode = va_arg(more, int);
  va_end(more);
  if (strncmp(at, \"/sys/fs/cgroup\", 14) == 0) {
    const char *quota = getenv(\"TEST_QUOTA\");
    if (!quota || strcmp(at, \"/sys/fs/cgroup/cpu.max\")) {
      errno = ENOENT;
      return -1;
    }
    at = quota;
  }
  return ((int (*)(int, const char *, int, ...))dlsym(RTLD_NEXT, \"openat\"))(dir, at, flags, mode);
}
#endif
";

/// Makes each thread, and says so.
const SAY: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <unistd.h>
typedef int make(void *, const void *, void *(*)(void *), void *);
int pthread_create(void *t, const void *a, void *(*f)(void *), void *x) {
  if (write(2, \"made\\n\", 5) != 5)
    _exit(3);
  return ((make *)dlsym(RTLD_NEXT, \"pthread_create\"))(t, a, f, x);
}
";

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

/// Refuses to open the third stack of the first 64, which the runtime reserves
/// at once, and says so. The first of them is for a worker with nothing to run,
/// and the next are tasks'.
const SHUT_ONCE: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <sys/mman.h>
#include <unistd.h>
typedef void *map(void *, size_t, int, int, int, off_t);
typedef int protect(void *, size_t, int);
static char *slab;
static size_t len;
void *mmap(void *p, size_t n, int prot, int flags, int fd, off_t at) {
  char *got = ((map *)dlsym(RTLD_NEXT, \"mmap\"))(p, n, prot, flags, fd, at);
  if (prot == PROT_NONE && n >> 30 > 64 && !slab) {
    slab = got;
    len = n;
  }
  return got;
}
int mprotect(void *p, size_t n, int prot) {
  static int opened;
  if (slab && (char *)p >= slab && (char *)p < slab + len && prot != PROT_NONE
      && __atomic_add_fetch(&opened, 1, __ATOMIC_RELAXED) == 3) {
    if (write(2, \"refused\\n\", 8) != 8)
      _exit(3);
    errno = ENOMEM;
    return -1;
  }
  return ((protect *)dlsym(RTLD_NEXT, \"mprotect\"))(p, n, prot);
}
";

/// Takes 5 ms to open a stack.
const SLOW_STACKS: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <sys/mman.h>
#include <unistd.h>
typedef int protect(void *, size_t, int);
int mprotect(void *p, size_t n, int prot) {
  if (n >> 20 == 1023)
    usleep(5000);
  return ((protect *)dlsym(RTLD_NEXT, \"mprotect\"))(p, n, prot);
}
";

/// A read that finds nothing comes back 50 ms later, so that what other workers
/// do meanwhile falls between that and the task's park. It says when the 50 ms
/// begin and end.
const SLOW_READ: &str = "#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <sys/types.h>
#include <unistd.h>
typedef ssize_t get(int, void *, size_t, int);
ssize_t recv(int fd, void *b, size_t n, int flags) {
  ssize_t got = ((get *)dlsym(RTLD_NEXT, \"recv\"))(fd, b, n, flags);
  if (got < 0 && errno == EAGAIN) {
    if (write(2, \"empty\\n\", 6) != 6 || usleep(50000) || write(2, \"back\\n\", 5) != 5)
      _exit(3);
    errno = EAGAIN;
  }
  return got;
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

/// What a program of [`SPIN`] and `text` [`writes`].
fn prints(name: &str, text: &str, host: &str, workers: &str) -> (String, String) {
    let exe = built(name, &format!("{SPIN}{text}"), host);
    writes(name, &exe, workers)
}

/// `program`, built with `host`.
fn built(name: &str, program: &str, host: &str) -> PathBuf {
    limited(name, "", program, host)
}

/// As [`built`], with `limits` at the end of its `agl.toml`.
fn limited(name: &str, limits: &str, program: &str, host: &str) -> PathBuf {
    let dir = dir(name);
    let package = "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n";
    std::fs::write(dir.join("agl.toml"), format!("{package}{limits}")).unwrap();
    std::fs::write(dir.join("src/main.agl"), program).unwrap();
    std::fs::write(dir.join("stdin-hold"), "").unwrap();
    linked(name, &dir, host)
}

/// What `exe`, which [`built`] made in `name`'s directory, prints on both
/// streams on `workers`, with a standard input that stays open and empty.
fn writes(name: &str, exe: &Path, workers: &str) -> (String, String) {
    let mut program = Command::new(exe);
    program
        .env_remove("AGL_RT_STATS")
        .env("AGL_WORKERS", workers);
    let out = output_within(program, Some(&dir(name))).expect("the program ends in time");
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
    let exe = linked(name, &case(name), &format!("{CORES}{REFUSE}"));
    let printed = std::fs::read_to_string(case(name).join("stdout")).unwrap();
    for (workers, cores, says) in [
        // Once refused it does not ask again, though it has more calls.
        (Some("4"), "1", "asked\n"),
        (Some("256"), "1", "asked\n"),
        (Some("1"), "8", ""),
        // As many as cores: not told, or told what it may not have.
        (None, "8", "counted\nasked\n"),
        (None, "2", "counted\nasked\n"),
        (None, "1", "counted\n"),
        (None, "0", "counted\n"),
        (Some("0"), "8", "counted\nasked\n"),
        (Some("257"), "8", "counted\nasked\n"),
        (Some("x"), "1", "counted\n"),
        (Some(""), "8", "counted\nasked\n"),
    ] {
        let (out, err) = on(&exe, workers, &[("TEST_CORES", cores)]);
        assert_eq!(out, printed);
        assert_eq!(err, says, "{name}, AGL_WORKERS={workers:?}, {cores} cores");
    }
}

/// What `exe` prints on both streams, told of `workers` or not, with `more` in
/// its environment.
fn on(exe: &Path, workers: Option<&str>, more: &[(&str, &str)]) -> (String, String) {
    let mut program = Command::new(exe);
    program.env_remove("AGL_RT_STATS").env_remove("AGL_WORKERS");
    program.envs(workers.map(|n| ("AGL_WORKERS", n)));
    program.envs(more.iter().copied());
    let out = output_within(program, None).expect("the program ends in time");
    assert!(out.status.success(), "AGL_WORKERS={workers:?}: {out:?}");
    let [stdout, stderr] = [out.stdout, out.stderr].map(|s| String::from_utf8(s).unwrap());
    (stdout, stderr)
}

/// Forty items of a few milliseconds are work for each worker there may be. One
/// that the host is slow to run may find none left, so the most of some runs
/// count; none makes more.
#[test]
fn a_program_makes_a_worker_for_each_core_at_most() {
    let text = "
fn fib(n: Int) -> Int {
  if n < 2 {
    return n
  }
  return fib(n - 1) + fib(n - 2)
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let xs = Seq.range(from: 0, to: 40).map(fn(n) { 27 + n % 2 }).to_list().par_map(fib)
  return io.console.print(f\"{xs.len()} items\")
}
";
    let exe = built(
        "cores",
        &format!("module app\n{text}"),
        &format!("{CORES}{SAY}"),
    );
    let quota = dir("cores").join("quota");
    let quota_at = quota.to_str().unwrap();
    let made = |cores: &str, text: &str, want: usize| {
        std::fs::write(&quota, text).unwrap();
        let most = (0..20)
            .map(|_| {
                let more = [("TEST_CORES", cores), ("TEST_QUOTA", quota_at)];
                let (out, err) = on(&exe, None, &more);
                assert_eq!(out, "40 items\n");
                let made = err.matches("made\n").count();
                assert!(made < want, "{made} threads for {cores} cores and {text:?}");
                made + 1
            })
            .find(|n| *n == want);
        assert_eq!(most, Some(want), "{cores} cores and {text:?}");
    };
    made("1", "max 100000\n", 1);
    made("3", "max 100000\n", 3);
    if cfg!(target_os = "linux") {
        made("8", "150000 100000\n", 2);
        made("8", "50000 100000\n", 1);
        made("3", "800000 100000\n", 3);
        made("3", "no quota\n", 3);
    }
}

/// `main` alone, which waits and has nothing to share out, needs one worker. So
/// it does not even ask how many it could have.
#[test]
fn a_program_with_no_task_neither_counts_the_cores_nor_makes_a_thread() {
    let text = "module app

import std.task
import std.time

pub fn main(io: Io, args: List<String>) -> Result<(), task.Closed | Cancelled> {
  let (tx, rx) = task.channel<Int>(io, capacity: 1)
  for i in 0..<20 {
    io.clock.sleep(time.ms(1))?
    tx.send(io, i)?
    let _ = rx.recv(io)?
  }
  let one = [300000].par_map(fn(n) { Seq.range(from: 0, to: n).fold(0, fn(a, b) { a + b % 7 }) })
  return io.console.print(f\"{one.len()} item\")
}
";
    let exe = built("alone", text, &format!("{CORES}{SAY}"));
    let (out, err) = on(&exe, None, &[("TEST_CORES", "8")]);
    assert_eq!((out.as_str(), err.as_str()), ("1 item\n", ""));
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

/// A connection's reader finds nothing to read, and before it parks another
/// task has bytes sent to it, gives the connection up, or cancels the reader.
/// Each is seen as it parks: nothing comes later that would wake it. The task
/// that waits for a line has another worker at the poller all the while. A run
/// in which the reader came late, or the other task did, shows nothing: it is
/// made again.
#[test]
fn what_comes_between_an_empty_read_and_its_park_is_seen() {
    for (name, says) in [
        ("sent", "read 1"),
        ("given-up", "reset"),
        ("cancelled", "stopped\nlater"),
    ] {
        let program = format!(
            "module app

import std.net
import std.stream
import std.time

fn all_of(r: take stream.Reader<net.Incoming>) -> String {{
  let got = match r.read_all(max: 1000) {{
    Ok(b) => f\"read {{b.len()}}\",
    Err(stream.Net(net.Reset)) => \"reset\",
    Err(Cancelled) => \"stopped\",
    Err(e) => f\"failed: {{e}}\",
  }}
  r.close()
  return got
}}

fn ignore(r: Result<(), stream.Error | Cancelled>) {{
  match r {{
    Ok(()) => {{}},
    Err(Cancelled) => {{}},
    Err(stream.File(_)) => {{}},
    Err(stream.Net(_)) => {{}},
    Err(stream.Ended) => {{}},
    Err(stream.Failed(_)) => {{}},
  }}
}}

fn sends(c: take net.Conn) -> stream.Reader<net.Incoming> {{
  let (r, w) = c.split()
  ignore(w.write_string(\"x\"))
  ignore(w.finish())
  return r
}}

fn stop() -> Result<(), Cancelled> {{
  Err(Cancelled)
}}

fn leaves(w: take stream.Writer<net.Outgoing>) -> Result<(), stream.Error | Cancelled> {{
  stop()?
  return w.finish()
}}

fn gives_up(w: take stream.Writer<net.Outgoing>) {{
  ignore(leaves(take w))
}}

pub fn main(io: Io, args: List<String>) -> Result<(), net.Error | Cancelled> {{
  let l = io.net.listen(host: \"127.0.0.1\", port: 0)?
  let c = io.net.connect(host: \"127.0.0.1\", port: l.port())?
  let there = l.accept()?
  let (r, here) = c.split()
  io.group(fn(g) -> Result<(), Cancelled> {{
    let line = g.spawn(fn(t) {{ t.console.read_line().is_ok() }})
    let reader = g.spawn(fn(t) {{
      let got = all_of(take r)
      return t.shielded(time.seconds(5), fn(s) {{ s.console.print(got).is_ok() }}) == TimedOut
    }})
    g.io.clock.sleep(time.ms(20))?
    match \"{name}\" {{
      \"given-up\" => {{
        gives_up(take here)
        g.io.log.info(\"now\")
        let _ = reader.join()
      }},
      \"sent\" => {{
        let rest = sends(take there)
        g.io.log.info(\"now\")
        let _ = reader.join()
        ignore(here.finish())
        rest.close()
      }},
      _ => {{
        reader.cancel()
        g.io.log.info(\"now\")
        g.io.clock.sleep(time.ms(500))?
        g.io.console.print(\"later\")?
        ignore(here.finish())
      }},
    }}
    line.cancel()
    return Ok(())
  }})?
  return Ok(())
}}
"
        );
        let exe = built(name, &program, SLOW_READ);
        let between = (0..20).any(|_| {
            let (out, err) = writes(name, &exe, "4");
            assert_eq!(out, format!("{says}\n"), "{name}");
            let lines: Vec<&str> = err.lines().take(3).collect();
            matches!(lines[..], ["empty", now, "back"] if now.contains("\"now\""))
        });
        assert!(
            between,
            "{name}: never while the reader was on its way to park"
        );
    }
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

/// The host refuses to open a new task's stack, once. The task starts all the
/// same, on that stack.
#[test]
fn a_stack_that_the_host_opens_at_the_second_try_serves() {
    let text = "
pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let n = io.group(fn(g) -> Int {
    let a = g.spawn(fn(t) { 1 })
    let b = g.spawn(fn(t) { 2 })
    let c = g.spawn(fn(t) { 4 })
    return a.join() + b.join() + c.join()
  })
  return io.console.print(f\"{n}\")
}
";
    let (out, err) = prints("shut-once", text, SHUT_ONCE, "4");
    assert_eq!((&*out, &*err), ("7\n", "refused\n"));
}

/// Two tasks start others at once, up to the heap limit, while the host takes
/// its time over each stack. 1 MiB holds 51 charges of 20 KiB, one of which
/// stays free, and the two hold one each. The last to start may have been let by
/// when the other's was not there yet, so it is asked again.
#[test]
fn no_more_tasks_start_than_the_limit_allows_while_stacks_are_opened() {
    let program = "module app

import std.task
import std.time

// Starts tasks that wait, each in a group in the last one's, until one is
// refused: how many started. Both callers are refused before any task ends.
fn climb(io: Io, refused: task.Locked<Int>) -> Int {
  let above = io.isolate(fn(i) {
    i.group(fn(g) -> Int {
      let waits = g.spawn(fn(t) { stay(t, refused) })
      let n = climb(g.io, refused)
      return if waits.join().is_ok() { n + 1 } else { n }
    })
  })
  return match above {
    Ok(n) => n,
    Err(Trap(kind: _, ..)) => match refused.with(io, fn(mut n) { n = n + 1 }) {
      Ok(()) => 0,
      Err(Cancelled) => 0,
    },
  }
}

fn stay(io: Io, refused: task.Locked<Int>) -> Result<(), Cancelled> {
  while refused.read(io)? < 2 {
    io.clock.sleep(time.ms(1))?
  }
  return Ok(())
}

pub fn main(io: Io, args: List<String>) -> Result<(), Cancelled> {
  let refused = task.locked(io, 0)
  let n = io.group(fn(g) -> Int {
    let a = g.spawn(fn(t) { climb(t, refused) })
    let b = g.spawn(fn(t) { climb(t, refused) })
    return a.join() + b.join()
  })
  return io.console.print(f\"{n} started\")
}
";
    let limits = "\n[bootstrap.limits]\nheap_mib = 1\n";
    let exe = limited("heap-limit", limits, program, SLOW_STACKS);
    let (out, _) = writes("heap-limit", &exe, "4");
    assert_eq!(out, "48 started\n");
}
