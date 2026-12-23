//! An index of the error spans among a walk's diagnostics, so
//! asking whether one is already out does not scan them all (#472).
//!
//! Diagnostics reach the walk's `out` through many pushes, so the index
//! does not see each one: it reads the entries added since it last looked.
//! A removal from `out` must call [`DiagIndex::reset`].

use agl_syntax::diag::Severity;
use agl_syntax::{Diagnostic, Span};
use std::collections::HashSet;

#[derive(Default)]
pub(super) struct DiagIndex {
    /// How many entries of `out` the index has read.
    seen: usize,
    e0200: HashSet<Span>,
    e0197: HashSet<Span>,
    errors: HashSet<Span>,
    /// The E0200 spans that no other E0200 span contains, sorted by start.
    /// No one contains another, so their ends rise with their starts too.
    outer: Vec<Span>,
}

impl DiagIndex {
    /// Forgets everything read, after entries were removed from `out`.
    pub(super) fn reset(&mut self) {
        *self = DiagIndex::default();
    }

    /// Reads the entries of `out` added since the last call.
    fn sync(&mut self, out: &[Diagnostic]) {
        for d in out.get(self.seen..).unwrap_or_default() {
            if d.severity == Severity::Error {
                self.errors.insert(d.span);
            }
            match d.code {
                c if agl_syntax::codes::TYPE_MISMATCH.contains(&c) => {
                    if self.e0200.insert(d.span) {
                        self.add_outer(d.span);
                    }
                }
                c if agl_syntax::codes::NOT_VISIBLE.contains(&c) => {
                    self.e0197.insert(d.span);
                }
                _ => {}
            }
        }
        self.seen = out.len();
    }

    fn add_outer(&mut self, s: Span) {
        if self.contained(s) {
            return;
        }
        // The spans `s` contains are a run: those from its start on whose
        // end is within its own.
        let from = self.outer.partition_point(|o| o.start < s.start);
        let to = from
            + self
                .outer
                .get(from..)
                .unwrap_or_default()
                .partition_point(|o| o.end <= s.end);
        self.outer.splice(from..to, [s]);
    }

    /// Whether an E0200 span contains `s`: the last outer span that starts
    /// at or before `s` ends furthest of those.
    fn contained(&self, s: Span) -> bool {
        let at = self.outer.partition_point(|o| o.start <= s.start);
        at.checked_sub(1)
            .and_then(|i| self.outer.get(i))
            .is_some_and(|o| o.end >= s.end)
    }

    /// Whether `out` has an E0200 at `s`.
    pub(super) fn e0200_at(&mut self, out: &[Diagnostic], s: Span) -> bool {
        self.sync(out);
        self.e0200.contains(&s)
    }

    /// Whether `out` has an E0197 at `s`.
    pub(super) fn e0197_at(&mut self, out: &[Diagnostic], s: Span) -> bool {
        self.sync(out);
        self.e0197.contains(&s)
    }

    /// Whether `out` has an error of any code at `s`.
    pub(super) fn error_at(&mut self, out: &[Diagnostic], s: Span) -> bool {
        self.sync(out);
        self.errors.contains(&s)
    }

    /// Whether `out` has an E0200 whose span contains `s`.
    pub(super) fn e0200_over(&mut self, out: &[Diagnostic], s: Span) -> bool {
        self.sync(out);
        self.contained(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sp(start: u32, end: u32) -> Span {
        Span { start, end }
    }

    fn e(code: &'static str, s: Span) -> Diagnostic {
        Diagnostic::error(code, s, String::new())
    }

    #[test]
    fn containment_matches_a_scan() {
        let spans = [
            sp(10, 20),
            sp(12, 14),
            sp(5, 8),
            sp(30, 40),
            sp(0, 50),
            sp(45, 60),
            sp(44, 46),
        ];
        let mut out = Vec::new();
        let mut ix = DiagIndex::default();
        for s in spans {
            out.push(e("type-value-mismatch", s));
            for a in 0..62 {
                for b in a..62 {
                    let q = sp(a, b);
                    let scan = out
                        .iter()
                        .any(|d| d.span.start <= q.start && d.span.end >= q.end);
                    assert_eq!(ix.e0200_over(&out, q), scan, "{q:?} after {s:?}");
                }
            }
        }
    }

    #[test]
    fn exact_spans_by_code_and_reset() {
        let mut out = vec![
            e("type-value-mismatch", sp(1, 2)),
            e("name-member-private", sp(3, 4)),
        ];
        let mut ix = DiagIndex::default();
        assert!(ix.e0200_at(&out, sp(1, 2)));
        assert!(!ix.e0200_at(&out, sp(3, 4)));
        assert!(ix.e0197_at(&out, sp(3, 4)));
        assert!(ix.error_at(&out, sp(1, 2)) && ix.error_at(&out, sp(3, 4)));
        assert!(!ix.error_at(&out, sp(1, 4)));
        out.remove(0);
        ix.reset();
        assert!(!ix.e0200_at(&out, sp(1, 2)));
        assert!(!ix.e0200_over(&out, sp(1, 2)));
        assert!(ix.e0197_at(&out, sp(3, 4)));
    }
}
