//! What the counts of a built program's run must be (BK-20; design 940):
//! the check `sim_suite` and `build_suite` share.

use std::collections::HashMap;
use std::path::Path;
use std::process::Output;

/// The `key value` lines of the `AGL_RT_STATS` file at `path`.
fn read_stats(path: &Path) -> HashMap<String, i64> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            Some((k.to_string(), v.trim().parse().ok()?))
        })
        .collect()
}

/// What is wrong with the counts of a built program's run, if anything: a
/// count error (status 3), told in the program's own words, or, on a
/// normal exit (status 0 or 1) or a trap (101, unwound; design 712), no
/// stats file, a `live` or `fs-live` count other than zero, or a counter
/// other than the case's `build-stats` file names (`want`, `key value`
/// lines). Out of memory and a native stack overflow end the process at
/// once and are not checked (BK-24).
pub fn count_failure(ran: &Output, stats: &Path, want: &str) -> Option<String> {
    let status = ran.status.code().unwrap_or(-1);
    let stderr = String::from_utf8_lossy(&ran.stderr);
    let line = stderr.lines().find(|l| l.starts_with("agl: count error"));
    if status == 3 || line.is_some() {
        return Some(line.unwrap_or("status 3 without a count error").into());
    }
    // The runtime's direct exits (out of memory, native stack overflow, a
    // deadlock: BK-37) write no stats file; an unwound trap does. Both
    // signals are needed: a trap that exited without unwinding must still
    // fail the check.
    let direct_exit = status == 101
        && !stats.exists()
        && (stderr.contains("agl: out of memory")
            || stderr.contains("agl: stack overflow")
            || stderr.contains(": deadlock: no task can run\n"));
    if !matches!(status, 0 | 1 | 101) || direct_exit {
        return None;
    }
    let got = read_stats(stats);
    for (key, what) in [
        ("live", "allocations"),
        ("fs-live", "file system blocks (#813)"),
    ] {
        match got.get(key) {
            None => return Some(format!("no `{key}` line in {}", stats.display())),
            Some(0) => {}
            Some(n) => return Some(format!("{n} {what} live at exit, want 0")),
        }
    }
    let wrong: Vec<String> = want
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(' ')?;
            let v: i64 = v.trim().parse().ok()?;
            let g = got.get(k).copied();
            (g != Some(v)).then(|| format!("`{k}` is {g:?}, want {v}"))
        })
        .collect();
    (!wrong.is_empty()).then(|| format!("build-stats differ: {}", wrong.join(", ")))
}
