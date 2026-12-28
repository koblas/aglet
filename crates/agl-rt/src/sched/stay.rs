//! Whether a worker with nothing to run waits on the poller, or leaves it to
//! the one that came from it last (design 997, "As PR 6 built it").

/// The watcher's first sleep, in nanoseconds: how long a task is ready before
/// another worker takes it, and the poller has nobody before another waits
/// there. A thread wake takes a few thousand.
pub(crate) const NAP: i64 = 100_000;
/// While the mean turn takes less, in nanoseconds, host events stay with one
/// worker: moving a task costs more than running it.
const SHORT: i64 = 7_000;

/// What the workers do as one of them lies down, under the scheduler's lock.
pub(crate) struct Crew<W> {
    /// The mean turn, in nanoseconds.
    pub(crate) turn: i64,
    /// Null for none.
    pub(crate) watcher: *const W,
    pub(crate) awake: usize,
    /// When a worker last came from the poller, and which.
    pub(crate) polled: i64,
    pub(crate) by: *const W,
}

impl<W> Crew<W> {
    /// Whether `me`, awake with nothing to run at `now`, leaves the poller with
    /// nobody. The one that came from it a moment ago runs short tasks, and will
    /// be back soon. If one runs for long after all, whoever watches finds, at a
    /// later look, that nobody came from the poller for a while.
    pub(crate) fn leaves(&self, me: *const W, now: i64) -> bool {
        self.turn < SHORT
            && !self.watcher.is_null()
            && self.awake > 1
            && !core::ptr::eq(self.by, me)
            && now.saturating_sub(self.polled) < NAP
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Change = fn(&mut Crew<u8>);

    #[test]
    fn a_worker_leaves_the_poller_only_to_another_that_is_back_soon() {
        let (me, other) = (&1u8, &2u8);
        let now = 5_000_000;
        let crew = |change: Change| {
            let mut c = Crew {
                turn: SHORT - 1,
                watcher: other,
                awake: 2,
                polled: now - NAP + 1,
                by: other,
            };
            change(&mut c);
            c
        };
        assert!(crew(|_| {}).leaves(me, now));
        let itself = Crew {
            watcher: me,
            ..crew(|_| {})
        };
        assert!(itself.leaves(me, now), "it watches itself");
        let kept: [(&str, Change); 4] = [
            ("tasks run for long", |c| c.turn = SHORT),
            ("nobody would look again", |c| c.watcher = core::ptr::null()),
            ("the others sleep", |c| c.awake = 1),
            ("nobody looked for a while", |c| c.polled -= 1),
        ];
        for (why, change) in kept {
            assert!(!crew(change).leaves(me, now), "{why}");
        }
        let came = Crew {
            by: me,
            ..crew(|_| {})
        };
        assert!(!came.leaves(me, now), "it came from there itself");
    }
}
