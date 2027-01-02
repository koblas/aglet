//! The contract rows of DOC-SPEC 3, "Loosened safeguards" (design 1092): a
//! clause that is gone or another one, and one backed by less.

use super::diff::{Change, Names, Pair, Row, Side, parts, told};
use super::{Clause, ClauseKind, Place};

/// An `ensures` clause removed or changed, on a function or a record.
pub(super) fn ensures(pair: &Pair<'_>, out: &mut Vec<Change>) {
    of_kind(pair, ClauseKind::Ensures, out);
}

/// A `requires` clause added, removed or changed.
pub(super) fn requires(pair: &Pair<'_>, out: &mut Vec<Change>) {
    of_kind(pair, ClauseKind::Requires, out);
}

/// An `ensures` clause that stays and is backed by less.
pub(super) fn status(pair: &Pair<'_>, out: &mut Vec<Change>) {
    for (old, new) in &pair.funcs {
        let Some(new) = new else { continue };
        let same = |a: &Clause, b: &Clause| same(a, b, &pair.names);
        for (was, now) in parts(&old.clauses, &new.clauses, same, |_, _| true).same {
            if let (Some(a), Some(b)) = (was.status, now.status)
                && b < a
            {
                out.push(Change {
                    row: Row::Status,
                    item: new.key.clone(),
                    what: "ensures backed by less".to_string(),
                    at: now.at.clone(),
                    side: Side::New,
                    before: Some(format!("{}: {}", was.said.text, a.as_str())),
                    after: Some(format!("{}: {}", now.said.text, b.as_str())),
                    taken_by: None,
                });
            }
        }
    }
}

/// Whether two clauses say the same.
fn same(a: &Clause, b: &Clause, names: &Names<'_>) -> bool {
    a.kind == b.kind && a.said.same(&b.said, names)
}

/// An item with clauses: its name, where it is, and the clauses.
type Holder<'a> = (&'a str, &'a Place, &'a [Clause]);

fn of_kind(pair: &Pair<'_>, kind: ClauseKind, out: &mut Vec<Change>) {
    for (old, new) in &pair.funcs {
        let now = new.map(|n| (n.key.as_str(), &n.at, n.clauses.as_slice()));
        compare(
            (&old.key, &old.at, &old.clauses),
            now,
            kind,
            &pair.names,
            out,
        );
    }
    for (old, new) in &pair.types {
        let now = new.map(|n| (n.key.as_str(), &n.at, n.ensures.as_slice()));
        compare(
            (&old.key, &old.at, &old.ensures),
            now,
            kind,
            &pair.names,
            out,
        );
    }
}

/// The clauses of `kind` that item `old` lost to `new`, which is `None`
/// when the item is gone.
fn compare(
    old: Holder<'_>,
    new: Option<Holder<'_>>,
    kind: ClauseKind,
    names: &Names<'_>,
    out: &mut Vec<Change>,
) {
    let (row, word) = match kind {
        ClauseKind::Requires => (Row::Requires, "requires"),
        ClauseKind::Ensures => (Row::Ensures, "ensures"),
    };
    let item = new.map_or(old.0, |n| n.0);
    let was = old.2.iter().filter(|c| c.kind == kind);
    let now = (new.map_or(&[][..], |n| n.2).iter()).filter(|c| c.kind == kind);
    let found = parts(was, now, |a, b| same(a, b, names), |_, _| true);
    let mut push = |what: &str, at: &Place, side, before, after| {
        out.push(Change {
            row,
            item: item.to_string(),
            what: format!("{word} {what}"),
            at: at.clone(),
            side,
            before,
            after,
            taken_by: None,
        });
    };
    for (a, b) in found.changed {
        let (before, after) = told(&a.said, &b.said, names);
        push("changed", &b.at, Side::New, Some(before), Some(after));
    }
    for c in found.removed {
        let text = Some(c.said.text.clone());
        match new {
            Some((_, at, _)) => push("removed", at, Side::New, text, None),
            None => push("removed", &c.at, Side::Old, text, None),
        }
    }
    // A clause more promises more; an input less answers for less.
    if kind == ClauseKind::Requires && new.is_some() {
        for c in found.added {
            push("added", &c.at, Side::New, None, Some(c.said.text.clone()));
        }
    }
}
