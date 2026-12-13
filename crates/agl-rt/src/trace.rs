//! The trace of a run under the simulated `Io` (design 715, "The
//! trace"): one JSON record per draw of the scheduler's stream, in order,
//! kept in a buffer and written to `@agl_trace_path` when the process
//! exits, through `die` or the native stack's fault handler. The text is
//! `agl-interp`'s `Sched::trace_file`.

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicUsize, Ordering};

/// The records so far, joined by `,` and a newline: `LEN` bytes of a
/// `CAP`-byte block, `COUNT` records.
static BUF: AtomicPtr<u8> = AtomicPtr::new(core::ptr::null_mut());
static LEN: AtomicUsize = AtomicUsize::new(0);
static CAP: AtomicUsize = AtomicUsize::new(0);
static COUNT: AtomicUsize = AtomicUsize::new(0);
/// Set once the file is written, so a `die` during the write is not
/// written again.
static WRITTEN: AtomicBool = AtomicBool::new(false);

/// The trace file of `count` records whose joined text is `body`, through
/// `put`: `[]` and a newline for none, else the records one a line
/// between `[` and `]`.
pub(crate) fn file(body: &[u8], count: usize, put: &mut dyn FnMut(&[u8])) {
    if count == 0 {
        put(b"[]\n");
        return;
    }
    put(b"[\n");
    put(body);
    put(b"\n]\n");
}

/// Appends `b` to the buffer, growing it with the allocator that counts
/// nothing (BK-20).
fn push(b: &[u8]) {
    let (len, cap) = (LEN.load(Ordering::Relaxed), CAP.load(Ordering::Relaxed));
    let mut p = BUF.load(Ordering::Relaxed);
    let need = len + b.len();
    if need > cap {
        let new_cap = need.max(cap * 2).max(256);
        p = crate::sys::grow_raw(p, len, new_cap);
        BUF.store(p, Ordering::Relaxed);
        CAP.store(new_cap, Ordering::Relaxed);
    }
    // SAFETY: `p` holds at least `need` bytes; `b` does not overlap it.
    unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), p.add(len), b.len()) };
    LEN.store(need, Ordering::Relaxed);
}

/// Starts a record: the separator, then `{"kind":"<kind>","at":<at>`.
fn open(kind: &[u8], at: u64) {
    if COUNT.fetch_add(1, Ordering::Relaxed) > 0 {
        push(b",\n");
    }
    push(b"{\"kind\":\"");
    push(kind);
    push(b"\",\"at\":");
    crate::sched::number(at, &mut |b| push(b));
}

/// A decision's draw at `at` nanoseconds after `EPOCH`: the ready tasks'
/// ids in id order, and the id run.
pub(crate) fn task(at: u64, ready: impl Iterator<Item = u64>, ran: u64) {
    open(b"task", at);
    push(b",\"ready\":[");
    for (i, id) in ready.enumerate() {
        if i > 0 {
            push(b",");
        }
        crate::sched::number(id, &mut |b| push(b));
    }
    push(b"],\"ran\":");
    crate::sched::number(ran, &mut |b| push(b));
    push(b"}");
}

/// A `select`'s draw at `at` among `arms` ready arms: the arm taken, by
/// its place among the arms as written.
pub(crate) fn select(at: u64, arms: usize, took: usize) {
    open(b"select", at);
    push(b",\"arms\":");
    crate::sched::number(arms as u64, &mut |b| push(b));
    push(b",\"took\":");
    crate::sched::number(took as u64, &mut |b| push(b));
    push(b"}");
}

/// Writes the trace file to `path`, a NUL-terminated name, once. A file
/// that cannot be made is left unwritten: the run's status stands.
#[cfg(not(test))]
pub(crate) fn write(path: *const u8) {
    if path.is_null() || WRITTEN.swap(true, Ordering::Relaxed) {
        return;
    }
    // SAFETY: libc `creat` with a NUL-terminated name.
    let fd = unsafe { crate::creat(path, 0o644) };
    if fd < 0 {
        return;
    }
    let (p, len) = (BUF.load(Ordering::Relaxed), LEN.load(Ordering::Relaxed));
    let body: &[u8] = if p.is_null() {
        &[]
    } else {
        // SAFETY: `p` holds `len` bytes written by `push`.
        unsafe { core::slice::from_raw_parts(p, len) }
    };
    file(body, COUNT.load(Ordering::Relaxed), &mut |b| {
        crate::sys::put(fd, b);
    });
    // SAFETY: `fd` is the descriptor `creat` returned.
    unsafe { crate::close(fd) };
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(body: &str, count: usize) -> String {
        let mut out = Vec::new();
        file(body.as_bytes(), count, &mut |b| out.extend_from_slice(b));
        String::from_utf8(out).unwrap()
    }

    /// `agl-interp` `sched.rs` `the_trace_file_has_one_record_a_line`
    /// holds the same three texts.
    #[test]
    fn trace_file_has_the_interpreter_s_form() {
        assert_eq!(text("", 0), "[]\n");
        assert_eq!(text("{\"a\":1}", 1), "[\n{\"a\":1}\n]\n");
        assert_eq!(
            text("{\"a\":1},\n{\"b\":2}", 2),
            "[\n{\"a\":1},\n{\"b\":2}\n]\n"
        );
    }

    #[test]
    fn records_are_joined_one_a_line() {
        task(0, [0u64, 2, 3].into_iter(), 3);
        select(10, 2, 1);
        let (p, len) = (BUF.load(Ordering::Relaxed), LEN.load(Ordering::Relaxed));
        // SAFETY: as in `write`.
        let body = unsafe { core::slice::from_raw_parts(p, len) };
        assert_eq!(
            text(
                core::str::from_utf8(body).unwrap(),
                COUNT.load(Ordering::Relaxed)
            ),
            "[\n{\"kind\":\"task\",\"at\":0,\"ready\":[0,2,3],\"ran\":3},\n{\"kind\":\"select\",\"at\":10,\"arms\":2,\"took\":1}\n]\n"
        );
    }
}
