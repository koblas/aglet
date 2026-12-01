//! Group widths (design 003, pipeline step 5).
//!
//! For each `GroupOpen` this computes its flat *width* and its *tail*: the
//! flat width of what follows it up to the next line break outside it. Two
//! accumulators make it linear: prefix sums of flat widths, and a backward
//! pass for the tails. A hard line or a trailing comment inside a group makes
//! it infinitely wide; in a tail a trailing comment counts nothing (F-21).
//! A later group counts only up to its first line break, since it can break
//! on its own; inside a forced-flat region (an interpolation) it counts at
//! its flat width, up to its first hard line. A `Broken` region nested in a
//! flat one counts as not flat. A group ended by `GroupHeadClose` (a trailing
//! lambda's head) has a tail of 0, because the lambda's body starts on a new
//! line or decides its own layout.

use super::Doc;

/// Wider than any line.
pub(crate) const INF: usize = usize::MAX / 4;

/// Width and tail of each doc position; only `GroupOpen` entries are used.
#[derive(Clone, Debug, Default)]
pub(crate) struct Sizes {
    pub(crate) width: Vec<usize>,
    pub(crate) tail: Vec<usize>,
}

fn flat(d: &Doc) -> usize {
    match d {
        Doc::Text(s) => s.chars().count(),
        Doc::Block(b) => b.head.chars().count(),
        Doc::Space | Doc::Line => 1,
        _ => 0,
    }
}

fn hard(d: &Doc) -> bool {
    matches!(d, Doc::HardLine | Doc::BlankLine | Doc::CommentBreak)
}

pub(crate) fn measure(docs: &[Doc]) -> Sizes {
    let n = docs.len();
    // Structural and measured ends of each group, matched forward.
    let mut end = vec![n; n];
    let mut head = vec![false; n];
    let mut meas = vec![n; n];
    let mut stack: Vec<usize> = Vec::new();
    for (k, d) in docs.iter().enumerate() {
        match d {
            Doc::GroupOpen => stack.push(k),
            Doc::GroupHeadClose => {
                if let Some(&o) = stack.last() {
                    if let Some(m) = meas.get_mut(o) {
                        *m = k;
                    }
                    if let Some(h) = head.get_mut(o) {
                        *h = true;
                    }
                }
            }
            Doc::GroupClose => {
                if let Some(o) = stack.pop() {
                    if let Some(e) = end.get_mut(o) {
                        *e = k;
                    }
                    if let Some(m) = meas.get_mut(o)
                        && *m == n
                    {
                        *m = k;
                    }
                }
            }
            _ => {}
        }
    }
    // Whether each position lies in a `ModeOpen(Flat)` region (innermost mode).
    let mut flat_region = vec![false; n];
    let mut modes: Vec<bool> = Vec::new();
    for (k, d) in docs.iter().enumerate() {
        match d {
            Doc::ModeOpen(m) => modes.push(matches!(m, super::Mode::Flat)),
            Doc::ModeClose => {
                modes.pop();
            }
            _ => {}
        }
        if let Some(f) = flat_region.get_mut(k) {
            *f = modes.last().copied().unwrap_or(false);
        }
    }
    // Prefix sums: flat width, infinite elements, hard lines.
    let mut pw = vec![0usize; n + 1];
    let mut pinf = vec![0usize; n + 1];
    let mut phard = vec![0usize; n + 1];
    for (k, d) in docs.iter().enumerate() {
        let w = pw.get(k).copied().unwrap_or(0).saturating_add(flat(d));
        let i = pinf.get(k).copied().unwrap_or(0)
            + usize::from(
                hard(d)
                    || matches!(d, Doc::LineSuffix(_))
                    || matches!(d, Doc::Block(b) if !b.lines.is_empty()),
            );
        let h = phard.get(k).copied().unwrap_or(0) + usize::from(hard(d));
        if let (Some(a), Some(b), Some(c)) =
            (pw.get_mut(k + 1), pinf.get_mut(k + 1), phard.get_mut(k + 1))
        {
            *a = w;
            *b = i;
            *c = h;
        }
    }
    let range = |p: &[usize], a: usize, b: usize| -> usize {
        let hi = p.get(b.min(n)).copied().unwrap_or(0);
        let lo = p.get(a.min(n)).copied().unwrap_or(0);
        hi.saturating_sub(lo)
    };
    // Backward: width to the next hard line, and the tail run.
    let mut to_hard = vec![0usize; n + 1];
    let mut run = vec![0usize; n + 1];
    for k in (0..n).rev() {
        let Some(d) = docs.get(k) else { continue };
        let next_hard = to_hard.get(k + 1).copied().unwrap_or(0);
        let h = if hard(d) {
            0
        } else {
            flat(d).saturating_add(next_hard)
        };
        let r = match d {
            Doc::Line | Doc::SoftLine | Doc::HardLine | Doc::BlankLine | Doc::CommentBreak => 0,
            // A later group outside a forced-flat region may break, so the
            // tail runs into it only up to its first line break.
            Doc::GroupOpen if !flat_region.get(k).copied().unwrap_or(false) => {
                run.get(k + 1).copied().unwrap_or(0)
            }
            Doc::GroupOpen => {
                let c = end.get(k).copied().unwrap_or(n);
                if range(&phard, k + 1, c) > 0 {
                    next_hard
                } else {
                    let after = run.get((c + 1).min(n)).copied().unwrap_or(0);
                    range(&pw, k + 1, c).saturating_add(after)
                }
            }
            Doc::IfBroken(s) => s
                .chars()
                .count()
                .saturating_add(run.get(k + 1).copied().unwrap_or(0)),
            _ => flat(d).saturating_add(run.get(k + 1).copied().unwrap_or(0)),
        };
        if let (Some(a), Some(b)) = (to_hard.get_mut(k), run.get_mut(k)) {
            *a = h;
            *b = r;
        }
    }
    let mut sizes = Sizes {
        width: vec![0; n],
        tail: vec![0; n],
    };
    for (k, d) in docs.iter().enumerate() {
        if !matches!(d, Doc::GroupOpen) {
            continue;
        }
        let m = meas.get(k).copied().unwrap_or(n);
        let w = if range(&pinf, k + 1, m) > 0 {
            INF
        } else {
            range(&pw, k + 1, m)
        };
        let t = if head.get(k).copied().unwrap_or(false) {
            0
        } else {
            let c = end.get(k).copied().unwrap_or(n);
            run.get((c + 1).min(n)).copied().unwrap_or(0)
        };
        if let (Some(a), Some(b)) = (sizes.width.get_mut(k), sizes.tail.get_mut(k)) {
            *a = w;
            *b = t;
        }
    }
    sizes
}
