//! Counts of interpreter work that a test can pin where a timing would
//! flake (#370): copies of a collection buffer a `mut self` member made
//! because the buffer was shared, and pulls of a sequence cursor. Each is
//! one relaxed add, process-wide, so a test that reads them runs alone in
//! its own test binary (`crates/agl/tests/work.rs`).

use std::sync::atomic::{AtomicUsize, Ordering};

static COPIES: AtomicUsize = AtomicUsize::new(0);
static PULLS: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn copied() {
    COPIES.fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn pulled() {
    PULLS.fetch_add(1, Ordering::Relaxed);
}

/// The copies and the pulls counted so far.
pub(crate) fn counts() -> (usize, usize) {
    (
        COPIES.load(Ordering::Relaxed),
        PULLS.load(Ordering::Relaxed),
    )
}
