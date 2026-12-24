//! Counts of interpreter work that a test can pin where a timing would
//! flake (#370): copies of a collection buffer a `mut self` member made
//! because the buffer was shared, pulls of a sequence cursor, and the
//! sequences a chain cursor copied into a queue of its own (IN-G3), and the
//! items an insert into or a remove from a table or a sorted buffer moved
//! (#377). Each is
//! one relaxed add, process-wide, so a test that reads them runs alone in
//! its own test binary (`crates/agl/tests/work.rs`).

use std::sync::atomic::{AtomicUsize, Ordering};

static COPIES: AtomicUsize = AtomicUsize::new(0);
static PULLS: AtomicUsize = AtomicUsize::new(0);
static QUEUED: AtomicUsize = AtomicUsize::new(0);
static SHIFTED: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn copied() {
    COPIES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn pulled() {
    PULLS.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn queued(n: usize) {
    QUEUED.fetch_add(n, Ordering::Relaxed);
}

/// Counts `n` items or chunk headers an `Ordered` change moved: the items
/// after the one inserted or removed in its chunk, the items a split or
/// merge carries, and the chunk headers shifted by a chunk added or
/// dropped. Recomputing the chunks' start indices moves nothing and is not
/// counted.
pub(crate) fn shifted(n: usize) {
    SHIFTED.fetch_add(n, Ordering::Relaxed);
}

/// The items and chunk headers `Map` and `Set` changes moved, counted so
/// far.
pub(crate) fn shifts() -> usize {
    SHIFTED.load(Ordering::Relaxed)
}

/// The sequences chain cursors copied into queues, counted so far.
pub(crate) fn queue_copies() -> usize {
    QUEUED.load(Ordering::Relaxed)
}

#[cfg(test)]
thread_local! {
    static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Counts a call of `value::equal`, in this crate's unit tests alone.
#[cfg(test)]
pub(crate) fn compare() {
    COMPARED.set(COMPARED.get() + 1);
}

/// The calls of `value::equal` on this thread, counted so far.
#[cfg(test)]
pub(crate) fn compared() -> usize {
    COMPARED.get()
}

/// The copies and the pulls counted so far.
pub(crate) fn counts() -> (usize, usize) {
    (
        COPIES.load(Ordering::Relaxed),
        PULLS.load(Ordering::Relaxed),
    )
}
