//! What a function may act on, and the access rows of DOC-SPEC 3,
//! "Loosened safeguards" (design 1101): a function or a capability type
//! that reaches more, a narrowing call that is gone or has other
//! arguments, and new trust in C.

use super::diff::{Change, Names, Pair, Row, Side, parts, told, with};
use super::refine::key;
use super::{Func, Phrase, Place};
use crate::std_lib::{self, Grant};
use crate::types::{Def, Env, Ty};
use std::collections::{BTreeSet, HashMap};

/// A parameter that is a capability.
#[derive(Clone, Debug)]
pub struct Access {
    /// Its type as the file writes it.
    pub text: String,
    pub at: Place,
    /// What it allows, a capability type opened.
    pub grants: BTreeSet<Grant>,
    /// The capability type of a package that it is, or is a `Group` of.
    pub named: Option<Named>,
}

/// A capability type of a package, a dependency's included.
#[derive(Clone, Debug)]
pub struct Named {
    /// Its qualified name.
    pub key: String,
    /// Its name as the file writes it.
    pub name: String,
    /// `{ files: FsRead, log: Log }`.
    pub parts: String,
    pub held: Vec<Held>,
}

/// A part of a capability type, and what it allows.
#[derive(Clone, Debug)]
pub struct Held {
    pub name: String,
    pub grants: BTreeSet<Grant>,
}

/// A call of section 8's narrowing table.
#[derive(Clone, Debug)]
pub struct Narrowing {
    /// The wide capability and the call, as `("Fs", "dir")`.
    pub call: (&'static str, &'static str),
    /// The call without its receiver, `dir("data")`.
    pub said: Phrase,
    pub at: Place,
}

/// A parameter of type `t` in `unit`; `None` when it is no capability.
pub(super) fn access(env: &Env<'_>, unit: usize, t: &Ty, at: &Place) -> Option<Access> {
    let held = match t {
        Ty::Named(Def::Prelude("Group"), args) => args.first()?,
        t => t,
    };
    let named = parts_of(env, held).map(|parts| Named {
        key: key(env, held),
        name: env.show_ty(unit, held),
        parts: braced(
            (env.fields(held).iter().flatten())
                .map(|(name, t)| format!("{name}: {}", env.show_ty(unit, t))),
        ),
        held: parts,
    });
    let grants = match (held, &named) {
        (_, Some(n)) => union(&n.held),
        (Ty::Named(Def::Prelude(n), _), _) => of_prelude(n)?,
        (Ty::Named(Def::Std(m, n), _), _) => of_prelude(std_lib::holds_capability(m, n)?)?,
        _ => return None,
    };
    Some(Access {
        text: env.show_ty(unit, t),
        at: at.clone(),
        grants,
        named,
    })
}

fn of_prelude(name: &str) -> Option<BTreeSet<Grant>> {
    std_lib::grants(name).map(|g| g.iter().copied().collect())
}

/// The parts of capability type `t`; `None` for any other type.
pub(super) fn parts_of(env: &Env<'_>, t: &Ty) -> Option<Vec<Held>> {
    env.capability_type(t).then(|| {
        (env.fields(t).into_iter().flatten())
            .map(|(name, part)| Held {
                name,
                grants: match part {
                    Ty::Named(Def::Prelude(n), _) => of_prelude(n).unwrap_or_default(),
                    _ => BTreeSet::new(),
                },
            })
            .collect()
    })
}

/// What all of `parts` allow.
fn union(parts: &[Held]) -> BTreeSet<Grant> {
    parts.iter().flat_map(|p| &p.grants).copied().collect()
}

/// Whether the parts of a capability type gained one, or one of them allows
/// what it did not. Each is judged alone, since each has limits of its own.
/// Parts go by name, and one left over on each side that allow the same are
/// one that was renamed.
fn gained(old: &[Held], new: &[Held]) -> bool {
    let mut left: Vec<&Held> = old.iter().collect();
    let mut fresh = Vec::new();
    for n in new {
        match left.iter().position(|o| o.name == n.name) {
            Some(i) if n.grants.is_subset(&left.remove(i).grants) => {}
            Some(_) => return true,
            None => fresh.push(n),
        }
    }
    fresh.into_iter().any(|n| {
        let renamed = left.iter().position(|o| o.grants == n.grants);
        renamed.map(|i| left.remove(i)).is_none()
    })
}

/// The parts of a capability type, as its declaration writes them.
fn braced(parts: impl Iterator<Item = String>) -> String {
    format!("{{ {} }}", parts.collect::<Vec<_>>().join(", "))
}

/// A function whose parameters reach what they did not. A capability type
/// of the package that both revisions have counts as what both allow: its
/// growth is one line of [`types`].
pub(super) fn functions(pair: &Pair<'_>, out: &mut Vec<Change>) {
    let kept: HashMap<&str, BTreeSet<Grant>> = (pair.types.iter())
        .filter_map(|(old, new)| {
            let new = (*new)?;
            let (was, now) = (union(old.held.as_ref()?), union(new.held.as_ref()?));
            Some((new.key.as_str(), &was & &now))
        })
        .collect();
    for (old, new) in &pair.funcs {
        let Some(new) = new else { continue };
        let was: BTreeSet<Grant> = (old.access.iter())
            .flat_map(|a| &a.grants)
            .copied()
            .collect();
        let gains = |a: &&Access| {
            if let Some(n) = &a.named {
                if let Some(both) = kept.get(n.key.as_str()) {
                    return !both.is_subset(&was);
                }
                // A dependency's type that the function took before.
                let mut before = old.access.iter().filter_map(|a| a.named.as_ref());
                if before.any(|o| o.key == n.key && gained(&o.held, &n.held)) {
                    return true;
                }
            }
            !a.grants.is_subset(&was)
        };
        if let Some(first) = new.access.iter().find(gains) {
            let (before, after) = reached(old, new, &pair.names, &|key| kept.contains_key(key));
            out.push(Change {
                row: Row::Access,
                item: new.key.clone(),
                what: "access widened".to_string(),
                at: first.at.clone(),
                side: Side::New,
                before: Some(before),
                after: Some(after),
                taken_by: None,
            });
        }
    }
}

/// The types of the capability parameters of each, `none` for none. When
/// both name capability types, one that the other does not have is shown
/// with its parts, and so is one that has other parts there, unless it is
/// `kept` and so has a line of its own.
fn reached(
    old: &Func,
    new: &Func,
    names: &Names<'_>,
    kept: &dyn Fn(&str) -> bool,
) -> (String, String) {
    let same = |o: &Named, n: &Named| {
        let parts = o.parts == n.parts;
        let item = names.of(&o.key) == n.key;
        (item && kept(&n.key)) || (parts && (item || o.name == n.name))
    };
    let types =
        |f: &Func| -> Vec<Named> { (f.access.iter().filter_map(|a| a.named.clone())).collect() };
    let (was, now) = (types(old), types(new));
    let words =
        |f: &Func, own: &[Named], other: &[Named], same: &dyn Fn(&Named, &Named) -> bool| {
            if f.access.is_empty() {
                return "none".to_string();
            }
            let mut words: Vec<String> = Vec::new();
            for n in own {
                let word = format!("{} = {}", n.name, n.parts);
                if !other.is_empty() && !other.iter().any(|o| same(n, o)) && !words.contains(&word)
                {
                    words.push(word);
                }
            }
            let types: Vec<&str> = f.access.iter().map(|a| a.text.as_str()).collect();
            with(&types.join(", "), &words)
        };
    (
        words(old, &was, &now, &same),
        words(new, &now, &was, &|n, o| same(o, n)),
    )
}

/// A capability type that gained a part, or has one that allows what it did
/// not, with the functions that take it.
pub(super) fn types(pair: &Pair<'_>, out: &mut Vec<Change>) {
    for (old, new) in &pair.types {
        let Some(new) = new else { continue };
        let (Some(was), Some(now)) = (&old.held, &new.held) else {
            continue;
        };
        if !gained(was, now) {
            continue;
        }
        let takes = |f: &&Func| {
            let mut named = f.access.iter().filter_map(|a| a.named.as_ref());
            named.any(|n| n.key == new.key)
        };
        let mut taken_by: Vec<String> = (pair.funcs.iter().filter_map(|(_, n)| *n))
            .chain(pair.fresh.iter().copied())
            .filter(takes)
            .map(|f| f.key.clone())
            .collect();
        taken_by.sort_unstable();
        out.push(Change {
            row: Row::CapabilityType,
            item: new.key.clone(),
            what: "gains access".to_string(),
            at: new.at.clone(),
            side: Side::New,
            before: Some(braced(old.parts.iter().map(|p| p.text.clone()))),
            after: Some(braced(new.parts.iter().map(|p| p.text.clone()))),
            taken_by: Some(taken_by),
        });
    }
}

/// A narrowing call that is gone or has other arguments. One in an item
/// that is gone is not listed when another item has it new.
pub(super) fn narrowing(pair: &Pair<'_>, out: &mut Vec<Change>) {
    let same = |a: &Narrowing, b: &Narrowing| a.call == b.call && a.said.same(&b.said, &pair.names);
    let mut push = |item: &str, how: &str, at: &Place, side, before, after| {
        out.push(Change {
            row: Row::Narrowing,
            item: item.to_string(),
            what: format!("narrowing {how}"),
            at: at.clone(),
            side,
            before: Some(before),
            after,
            taken_by: None,
        });
    };
    let mut added: Vec<&Narrowing> = pair.fresh.iter().flat_map(|f| &f.narrowing).collect();
    for (old, new) in &pair.funcs {
        let Some(new) = new else { continue };
        let found = parts(&old.narrowing, &new.narrowing, same, |a, b| {
            a.call == b.call
        });
        for (a, b) in found.changed {
            let (before, after) = told(&a.said, &b.said, &pair.names);
            push(&new.key, "changed", &b.at, Side::New, before, Some(after));
        }
        for c in found.removed {
            let before = c.said.text.clone();
            push(&new.key, "removed", &new.at, Side::New, before, None);
        }
        added.extend(found.added);
    }
    for (old, _) in pair.funcs.iter().filter(|(_, new)| new.is_none()) {
        for c in &old.narrowing {
            if let Some(i) = added.iter().position(|n| same(c, n)) {
                added.remove(i);
                continue;
            }
            let before = c.said.text.clone();
            push(&old.key, "removed", &c.at, Side::Old, before, None);
        }
    }
}

/// A `foreign fn` that has `@trusted_pure` and had not, a new one included.
pub(super) fn trust(pair: &Pair<'_>, out: &mut Vec<Change>) {
    let (matched, fresh) = &pair.foreign;
    let gained = (matched.iter())
        .filter(|(old, _)| !old.trusted)
        .filter_map(|(old, new)| Some((Some(*old), (*new)?)));
    for (old, f) in gained.chain(fresh.iter().map(|f| (None, *f))) {
        if f.trusted {
            out.push(Change {
                row: Row::Trust,
                item: f.key.clone(),
                what: "trusted pure".to_string(),
                at: f.at.clone(),
                side: Side::New,
                before: old.map(|o| o.text.clone()),
                after: Some(f.text.clone()),
                taken_by: None,
            });
        }
    }
}
