//! One test of a process at a time, for the suites that run the
//! interpreter in the test's own process.

use std::sync::{Mutex, MutexGuard, PoisonError};

/// Keeps this process's other callers waiting until the guard goes. The
/// interpreter counts the whole process's heap against a run's limit, so
/// where `cargo test` runs the tests as threads, one would charge another.
/// nextest gives each test a process, and there nothing waits.
pub fn alone() -> MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    // It guards no data, so a test that failed leaves nothing wrong in it.
    TURN.lock().unwrap_or_else(PoisonError::into_inner)
}
