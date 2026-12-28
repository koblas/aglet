//! Makes a failing program small: deletes operations as long as it fails
//! in the same way.

use crate::ops::{Op, Program};
use crate::rng::Rng;
use std::time::{Duration, Instant};

/// The most programs tried, and the time after which no other is.
const TRIES: usize = 400;
/// Far more than it takes, but for a slow machine: one of GitHub's was stopped by 60 s.
const TIME: Duration = Duration::from_secs(300);

/// The smallest program found that `fails`, starting from `program`. It
/// asks about as many at once as there are `workers`, two or more, and says
/// which asks.
pub fn shrink(
    program: &Program,
    workers: usize,
    fails: impl Fn(usize, &Program) -> bool + Sync,
) -> Program {
    let (began, mut tries) = (Instant::now(), 0);
    let mut best = program.clone();
    let mut size = count(&best.ops);
    while size > 0 {
        let (mut at, mut smaller) = (0, false);
        while at < count(&best.ops) {
            let mut next: Vec<(usize, Program)> = Vec::new();
            // One operation may bring two.
            while next.len() + 1 < workers && at < count(&best.ops) {
                let mut edits = vec![Edit::Delete(size)];
                if size == 1 {
                    edits.push(Edit::Unwrap);
                }
                for edit in edits {
                    let ops = edited(&best.ops, at, &edit, &mut 0);
                    if count(&ops) < count(&best.ops) {
                        next.push((at, Program { ops }));
                    }
                }
                at += size;
            }
            if tries >= TRIES || began.elapsed() > TIME {
                return best;
            }
            tries += next.len();
            let found = std::thread::scope(|s| {
                let fails = &fails;
                let asked: Vec<_> = next
                    .iter()
                    .enumerate()
                    .map(|(worker, (_, p))| s.spawn(move || fails(worker, p)))
                    .collect();
                let mut failed = asked.into_iter().map(|a| a.join().unwrap_or(false));
                failed.position(|failed| failed)
            });
            if let Some(found) = found {
                let (from, program) = next.swap_remove(found);
                // What came after what is gone is now where it was.
                (best, at, smaller) = (program, from, true);
            }
        }
        if size > 1 || !smaller {
            size /= 2;
        }
    }
    best
}

enum Edit {
    /// Leaves out this many operations, with what is inside them.
    Delete(usize),
    /// Puts the operations inside a block in its place.
    Unwrap,
}

pub fn count(ops: &[Op]) -> usize {
    ops.iter().map(|op| 1 + count(&op.body)).sum()
}

/// Some of `ops`, about half at each depth.
pub fn some(ops: &[Op], rng: &mut Rng) -> Vec<Op> {
    let mut left = Vec::new();
    for op in ops {
        if rng.chance(1, 2) {
            let body = some(&op.body, rng);
            left.push(Op { body, ..op.clone() });
        }
    }
    left
}

/// `ops` with `edit` made at operation `at`, counted from the first and
/// into each block; `seen` is how many came before.
fn edited(ops: &[Op], at: usize, edit: &Edit, seen: &mut usize) -> Vec<Op> {
    let mut left = Vec::new();
    for op in ops {
        let here = *seen;
        match edit {
            Edit::Delete(many) if (at..at + many).contains(&here) => {
                *seen += count(std::slice::from_ref(op));
            }
            Edit::Unwrap if here == at && !op.kind.top => {
                *seen += count(std::slice::from_ref(op));
                left.extend(op.body.iter().cloned());
            }
            _ => {
                *seen += 1;
                let mut op = op.clone();
                op.body = edited(&op.body, at, edit, seen);
                left.push(op);
            }
        }
    }
    left
}
