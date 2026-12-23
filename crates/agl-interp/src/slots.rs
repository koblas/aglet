//! [`Slots`]: the scheduler's and the world's records by id (design 926,
//! Part D). A record goes as soon as nothing can reach it, so a run holds
//! what is live, not what it ever made; its id is never given again, so
//! a trace or a report names one thing by it.

use std::collections::BTreeMap;

/// Records by id. Ids count up from 0 in the order the records are made.
#[derive(Debug)]
pub(crate) struct Slots<T> {
    held: BTreeMap<usize, T>,
    next: usize,
    peak: usize,
}

impl<T> Slots<T> {
    /// It allocates nothing until a record is made.
    pub(crate) const fn new() -> Self {
        Slots {
            held: BTreeMap::new(),
            next: 0,
            peak: 0,
        }
    }

    /// The id the next record gets; `None` once ids ran out.
    pub(crate) fn next_id(&self) -> Option<u32> {
        u32::try_from(self.next).ok()
    }

    /// Makes `v` the record of [`Slots::next_id`].
    pub(crate) fn push(&mut self, v: T) {
        self.held.insert(self.next, v);
        self.next += 1;
        self.peak = self.peak.max(self.held.len());
    }

    pub(crate) fn get(&self, id: usize) -> Option<&T> {
        self.held.get(&id)
    }

    pub(crate) fn get_mut(&mut self, id: usize) -> Option<&mut T> {
        self.held.get_mut(&id)
    }

    /// The records held, in id order.
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.held.values_mut()
    }

    /// Takes record `id` out. Only [`Slots::restore`] can bring it back.
    pub(crate) fn remove(&mut self, id: u32) -> Option<T> {
        self.held.remove(&(id as usize))
    }

    /// Puts a record back as `id`, one taken out before.
    pub(crate) fn restore(&mut self, id: u32, v: T) {
        self.held.insert(id as usize, v);
    }

    /// Takes out each record `gone` picks, in id order.
    pub(crate) fn take_where(&mut self, mut gone: impl FnMut(&T) -> bool) -> Vec<T> {
        self.held
            .extract_if(.., |_, v| gone(v))
            .map(|(_, v)| v)
            .collect()
    }

    /// The records held, with their ids, in id order.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (u32, &T)> {
        self.held
            .iter()
            .filter_map(|(i, v)| Some((u32::try_from(*i).ok()?, v)))
    }

    /// How many records are held.
    pub(crate) fn held(&self) -> usize {
        self.held.len()
    }

    /// The most records held at once.
    pub(crate) fn peak(&self) -> usize {
        self.peak
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_is_never_given_again() {
        let mut s = Slots::new();
        for v in ["a", "b", "c"] {
            s.push(v);
        }
        assert_eq!(s.remove(2), Some("c"));
        assert_eq!((s.remove(2), s.get(2)), (None, None));
        assert_eq!(s.next_id(), Some(3));
        s.push("d");
        assert_eq!(s.take_where(|v| *v == "a" || *v == "d"), ["a", "d"]);
        assert_eq!(s.iter().collect::<Vec<_>>(), [(1, &"b")]);
        assert_eq!(s.next_id(), Some(4));
        s.restore(2, "c");
        assert_eq!((s.held(), s.next_id()), (2, Some(4)));
        assert_eq!(s.peak(), 3);
    }
}
