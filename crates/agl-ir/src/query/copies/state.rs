//! What `agl query copies` knows where a path stands: for each place it
//! keeps, the owners its buffer is proved to have besides that place.
//!
//! A set of owners is `known`, and while it is `open` every other owner
//! that has not `ended` too: that is what a pass starts with before any
//! pass has been walked. Where paths meet, the owners on both are left, so
//! a set only gets smaller.

use super::flow::{Event, Path};
use std::collections::{BTreeMap, BTreeSet};

/// How many owners are known for one place, and how many ends are noted for
/// all. What is past them is left out, which can only miss a copy.
const HELD: usize = 16;
const ENDED: usize = 256;

/// A second owner of a buffer.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Owner<'p> {
    /// The place holds the buffer itself.
    Is(Path<'p>),
    /// Something in the place does: an item, a part or a capture.
    In(Path<'p>),
}

impl<'p> Owner<'p> {
    pub(super) fn path(&self) -> &Path<'p> {
        let (Owner::Is(p) | Owner::In(p)) = self;
        p
    }
}

/// What ends owners.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum End<'p> {
    /// The place holds another buffer: so does what it is in or holds.
    Is(Path<'p>),
    /// Any item or part of the place may be gone.
    In(Path<'p>),
    /// A part of what the place is in is another one now.
    Around(Path<'p>),
}

impl<'p> End<'p> {
    fn ends(&self, o: &Owner<'p>) -> bool {
        match (self, o) {
            (End::Is(a), Owner::Is(b)) | (End::In(a), Owner::In(b)) => a.meets(b),
            (End::Around(a), Owner::In(b)) => a.inside(b).is_some_and(|rest| !rest.is_empty()),
            _ => false,
        }
    }
}

/// Owners, each with what has to be present for it to be one: `None` is
/// the stronger claim, and the smaller one.
pub(super) type Known<'p> = BTreeMap<Owner<'p>, Option<&'static str>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Owners<'p> {
    known: Known<'p>,
    open: bool,
}

impl<'p> Owners<'p> {
    fn add(&mut self, o: Owner<'p>, when: Option<&'static str>) {
        if let Some(w) = self.known.get_mut(&o) {
            *w = (*w).min(when);
        } else if self.known.len() < HELD {
            self.known.insert(o, when);
        }
    }

    fn may_have(&self, o: &Owner<'p>, ended: &BTreeSet<End<'p>>) -> bool {
        self.known.contains_key(o) || (self.open && !ended.iter().any(|e| e.ends(o)))
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct State<'p> {
    /// The owners of each kept place.
    owners: Vec<Owners<'p>>,
    /// What has ended since the pass started, noted while any are open.
    ended: BTreeSet<End<'p>>,
}

impl<'p> State<'p> {
    /// Before any pass has been walked, for `n` places.
    pub(super) fn open(n: usize) -> Self {
        let open = Owners {
            known: Known::new(),
            open: true,
        };
        State {
            owners: vec![open; n],
            ended: BTreeSet::new(),
        }
    }

    /// Leaves only the owners that are known.
    pub(super) fn close(&mut self) {
        for o in &mut self.owners {
            o.open = false;
        }
        self.ended.clear();
    }

    pub(super) fn into_known(self, kept: usize) -> Option<Known<'p>> {
        self.owners.into_iter().nth(kept).map(|o| o.known)
    }

    /// What a step over it costs.
    pub(super) fn size(&self) -> usize {
        let known: usize = self.owners.iter().map(|o| 1 + o.known.len()).sum();
        1 + known + self.ended.len()
    }

    fn is_open(&self) -> bool {
        self.owners.iter().any(|o| o.open)
    }

    /// What [`State::meet`] costs: an owner known on one side is held
    /// against every end on the other while its set is open there.
    pub(super) fn meet_cost(&self, other: &State<'p>) -> usize {
        let held = |a: &State<'p>, b: &State<'p>| -> usize {
            (a.owners.iter().zip(&b.owners))
                .filter(|(_, b)| b.open)
                .map(|(a, _)| a.known.len() * b.ended.len())
                .sum()
        };
        other.size() + held(self, other) + held(other, self)
    }

    /// Where two paths meet: the owners on both.
    pub(super) fn meet(&mut self, other: &State<'p>) {
        let mut met = Vec::with_capacity(self.owners.len());
        for (mine, theirs) in self.owners.iter().zip(&other.owners) {
            let mut known = Known::new();
            for (a, b, ended) in [(mine, theirs, &other.ended), (theirs, mine, &self.ended)] {
                for (o, when) in &a.known {
                    if b.may_have(o, ended) {
                        let there = b.known.get(o).copied().flatten();
                        known.insert(o.clone(), (*when).max(there));
                    }
                }
            }
            met.push(Owners {
                known,
                open: mine.open && theirs.open,
            });
        }
        self.owners = met;
        self.ended.extend(other.ended.iter().cloned());
        if self.ended.len() > ENDED || !self.is_open() {
            self.close();
        }
    }

    fn end(&mut self, e: End<'p>) {
        for o in &mut self.owners {
            o.known.retain(|o, _| !e.ends(o));
        }
        if self.is_open() {
            self.ended.insert(e);
        }
        if self.ended.len() > ENDED {
            self.close();
        }
    }

    /// `to` has a value with one owner now, and holds nothing it did.
    fn renew(&mut self, kept: &[Path<'p>], to: &Path<'p>) {
        for (p, owners) in kept.iter().zip(&mut self.owners) {
            if p.meets(to) {
                *owners = Owners::default();
            }
        }
        self.end(End::Is(to.clone()));
        self.end(End::In(to.clone()));
    }

    /// What `e` does to the owners of the places `kept`.
    pub(super) fn apply(&mut self, kept: &[Path<'p>], e: &Event<'p>) {
        match e {
            Event::New { to } => self.renew(kept, to),
            Event::Copy { to, from } => self.copy(kept, to, from),
            Event::Item { to, of, when } => {
                self.renew(kept, to);
                if !of.meets(to) {
                    for (p, owners) in kept.iter().zip(&mut self.owners) {
                        if p.inside(to).is_some() {
                            owners.add(Owner::In(of.clone()), *when);
                        }
                    }
                }
            }
            Event::Store { into, item } => {
                for (p, owners) in kept.iter().zip(&mut self.owners) {
                    let when = if p.inside(item).is_some() {
                        Some(None)
                    } else {
                        (owners.known.iter())
                            .filter(|(o, _)| o.path().inside(item).is_some())
                            .map(|(_, when)| *when)
                            .min()
                    };
                    if let Some(when) = when {
                        owners.add(Owner::In(into.clone()), when);
                    }
                }
            }
            // The place has a buffer of its own now, with the items it had.
            Event::Write { place, .. } => {
                for (p, owners) in kept.iter().zip(&mut self.owners) {
                    if p.meets(place) {
                        *owners = Owners::default();
                    }
                }
                self.end(End::Is(place.clone()));
                self.end(End::Around(place.clone()));
            }
            Event::Drain { of } => self.end(End::In(of.clone())),
        }
    }

    /// `to` holds each buffer that `from` does.
    fn copy(&mut self, kept: &[Path<'p>], to: &Path<'p>, from: &Path<'p>) {
        // What each kept place in `to` gets, and what the others gain.
        let mut got: Vec<(usize, Owners<'p>)> = Vec::new();
        let mut gained: Vec<(usize, Owner<'p>, Option<&'static str>)> = Vec::new();
        let gone = [End::Is(to.clone()), End::In(to.clone())];
        for (i, p) in kept.iter().enumerate() {
            if let Some(rest) = p.inside(to) {
                let source = from.join(rest);
                let mut owners = (kept.iter().position(|q| *q == source))
                    .and_then(|i| self.owners.get(i))
                    .cloned()
                    .unwrap_or_default();
                owners.add(Owner::Is(source), None);
                (owners.known).retain(|o, _| !gone.iter().any(|e| e.ends(o)));
                got.push((i, owners));
                continue;
            }
            if let Some(rest) = p.inside(from) {
                gained.push((i, Owner::Is(to.join(rest)), None));
            }
            for (o, when) in self.owners.get(i).iter().flat_map(|o| &o.known) {
                let Some(rest) = o.path().inside(from) else {
                    continue;
                };
                let too = to.join(rest);
                let too = match o {
                    Owner::Is(_) => Owner::Is(too),
                    Owner::In(_) => Owner::In(too),
                };
                gained.push((i, too, *when));
            }
        }
        self.renew(kept, to);
        // Once none is open, what has ended is no longer noted.
        let open = self.is_open();
        for (i, mut owners) in got {
            owners.open &= open;
            if let Some(o) = self.owners.get_mut(i) {
                *o = owners;
            }
        }
        for (i, o, when) in gained {
            if let Some(owners) = self.owners.get_mut(i) {
                owners.add(o, when);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A meet holds each known owner against each end of the other side, and
    /// costs as much, whichever side has which.
    #[test]
    fn a_meet_costs_its_comparisons() {
        let kept = [Path::slot(0)];
        let mut held = State::open(1);
        for s in 1..=10 {
            let (into, item) = (Path::slot(s), Path::slot(0));
            held.apply(&kept, &Event::Store { into, item });
        }
        let mut ended = State::open(1);
        for s in 20..60 {
            ended.apply(&kept, &Event::New { to: Path::slot(s) });
        }
        let ends = ended.ended.len();
        assert!(ends >= 40);
        assert!(held.meet_cost(&ended) >= 10 * ends);
        assert!(ended.meet_cost(&held) >= 10 * ends);
        // Once no set is open, no end is noted.
        ended.close();
        assert!(held.meet_cost(&ended) < 10);
    }
}
