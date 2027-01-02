//! The tests row of DOC-SPEC 3, "Loosened safeguards" (design 1092): a
//! test, a law or a documentation example that is gone, and a check inside
//! one that is gone or has other arguments. So is each law test of an `impl`
//! that is gone.

use super::TestKind;
use super::diff::{Change, Pair, Row, Side, parts, told};
use std::collections::HashSet;

pub(super) fn tests(pair: &Pair<'_>, out: &mut Vec<Change>) {
    for (old, new) in &pair.tests {
        let kind = old.kind.as_str();
        let Some(new) = new else {
            // A helper that checks nothing guards nothing.
            if old.kind != TestKind::Helper || !old.checks.is_empty() {
                out.push(Change {
                    row: Row::Tests,
                    item: old.key.clone(),
                    what: format!("{kind} removed"),
                    at: old.at.clone(),
                    side: Side::Old,
                    before: None,
                    after: None,
                    taken_by: None,
                });
            }
            continue;
        };
        let found = parts(
            &old.checks,
            &new.checks,
            |a, b| a.said.same(&b.said, &pair.names),
            |a, b| called(&a.said.text) == called(&b.said.text),
        );
        let changed = (found.changed.iter()).map(|(a, b)| (*a, Some(*b)));
        for (was, now) in changed.chain(found.removed.iter().map(|c| (*c, None))) {
            let (how, before, after) = match now {
                Some(now) => {
                    let (before, after) = told(&was.said, &now.said, &pair.names);
                    ("changed", before, Some(after))
                }
                None => ("removed", was.said.text.clone(), None),
            };
            out.push(Change {
                row: Row::Tests,
                item: new.key.clone(),
                what: format!("{kind} check {how}"),
                at: now.map_or(&new.at, |c| &c.at).clone(),
                side: Side::New,
                before: Some(before),
                after,
                taken_by: None,
            });
        }
    }
}

/// The law tests of each `impl` that is gone. A law that is gone from its
/// interface is one line of [`tests`].
pub(super) fn impls(pair: &Pair<'_>, out: &mut Vec<Change>) {
    let (old, new) = pair.impls;
    // A law of a dependency's interface is in no summary, and still there.
    let gone: HashSet<&str> = (pair.tests.iter())
        .filter(|(t, now)| t.kind == TestKind::Law && now.is_none())
        .map(|(t, _)| t.key.as_str())
        .collect();
    for i in old {
        let names = &pair.names;
        if (new.iter()).any(|n| i.iface.names(&n.iface, names) && i.ty.names(&n.ty, names)) {
            continue;
        }
        for (law, test) in &i.tests {
            if !gone.contains(format!("{}.{law}", i.iface.head).as_str()) {
                out.push(Change {
                    row: Row::Tests,
                    item: test.clone(),
                    what: "law test removed".to_string(),
                    at: i.at.clone(),
                    side: Side::Old,
                    before: None,
                    after: None,
                    taken_by: None,
                });
            }
        }
    }
}

/// What the check with text `text` calls: `t.equal`, a helper's name,
/// `assert`. Only a check of the same one is shown as its new form.
fn called(text: &str) -> &str {
    let end = text.find(['(', '<', ' ']);
    end.and_then(|i| text.get(..i)).unwrap_or(text)
}
