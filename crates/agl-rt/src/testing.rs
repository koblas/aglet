//! The compiled test executable's side of DOC-SPEC 12's `Test` (design
//! 866, BK-101): one test a process, picked by `argv[1]`, and the outcome
//! protocol. Each failed check writes its line to stderr and `check` to
//! stdout; the test's end writes `end ok`, `end checks`, `end fail` or
//! `end returned-err`. A trap or a deadlock ends the process with 101 and
//! no `end` line, as `main`'s does.

use core::sync::atomic::{AtomicBool, Ordering};

/// Set by a failed check: the test goes on, and ends `checks`.
static FAILED: AtomicBool = AtomicBool::new(false);

/// `text` as a test index below `count`, or `None`.
fn index(text: &[u8], count: i64) -> Option<i64> {
    if text.is_empty() || text.len() > 18 || !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = text.iter().fold(0i64, |n, d| n * 10 + i64::from(d - b'0'));
    (n < count).then_some(n)
}

/// The test `argv[1]` names, below `count`; else says so and exits 2.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_test_index(count: i64) -> i64 {
    let argv = crate::ARGV.load(Ordering::Relaxed);
    let given = crate::ARGC.load(Ordering::Relaxed) >= 1;
    // SAFETY: with one argument or more, `argv[1]` is a NUL-terminated
    // string alive for the whole run.
    let arg = given.then(|| crate::sys::cstr(unsafe { *argv.add(1) }));
    match arg.and_then(|a| index(a, count)) {
        Some(n) => n,
        None => {
            crate::sys::err(b"agl: the test executable takes the index of one test\n");
            crate::sys::die(2)
        }
    }
}

/// A failed `t.equal`, `t.not_equal` or `t.check` at `site`: `what`
/// (NUL-terminated), then `reason` when it is not null, on stderr, and
/// `check` on stdout. The test goes on.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_test_failed(site: i32, what: *const u8, reason: *const crate::Str) {
    use crate::sys::{bytes, cstr, err, loc};
    err(loc(site));
    err(b": ");
    err(cstr(what));
    if !reason.is_null() {
        err(bytes(reason));
    }
    err(b"\n");
    crate::sys::put(1, b"check\n");
    FAILED.store(true, Ordering::Relaxed);
}

/// `t.fail(reason)` at `site`: its line, `end fail`, status 1.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_test_fail(site: i32, reason: *const crate::Str) -> ! {
    end_fail(site, &[b"t.fail: ", crate::sys::bytes(reason)])
}

/// Ends the test at `site` as `t.fail` does: the line of `parts` on
/// stderr, `end fail`, status 1.
#[cfg(not(test))]
pub(crate) fn end_fail(site: i32, parts: &[&[u8]]) -> ! {
    use crate::sys::{err, loc};
    err(loc(site));
    err(b": ");
    for part in parts {
        err(part);
    }
    err(b"\n");
    crate::sys::put(1, b"end fail\n");
    crate::sys::die(1)
}

/// The test returned, `Err` when `returned_err` is not 0: writes its `end`
/// line and gives the status, 0 only when nothing failed.
#[cfg(not(test))]
#[unsafe(no_mangle)]
pub extern "C" fn agl_rt_test_end(returned_err: i32) -> i32 {
    let (line, status): (&[u8], i32) = if returned_err != 0 {
        crate::sys::err(b"the test returned `Err`\n");
        (b"end returned-err\n", 1)
    } else if FAILED.load(Ordering::Relaxed) {
        (b"end checks\n", 1)
    } else {
        (b"end ok\n", 0)
    };
    crate::sys::put(1, line);
    status
}

#[cfg(test)]
mod tests {
    use super::index;

    #[test]
    fn an_index_is_decimal_digits_below_the_count() {
        assert_eq!(index(b"0", 3), Some(0));
        assert_eq!(index(b"2", 3), Some(2));
        assert_eq!(index(b"3", 3), None);
        assert_eq!(index(b"", 3), None);
        assert_eq!(index(b"-1", 3), None);
        assert_eq!(index(b"1x", 3), None);
        assert_eq!(index(b"9999999999999999999999", 3), None);
    }
}
