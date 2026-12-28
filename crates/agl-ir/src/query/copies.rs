//! `agl query copies` with no function (DOC-SPEC 10, "Copies in loops",
//! and 14; design 1000): the writes that copy a whole collection whenever a
//! loop reaches them, since the collection has a second owner there.
//!
//! Each loop of a function is judged by itself, on the blocks and events of
//! [`flow`]. What is kept for a place is the owners that its buffer is
//! proved to have besides it, on every path ([`state`]). A pass starts with
//! what the passes before it left, never with what came in from above the
//! loop: a copy that is owed to that is made once. So the paths that lead
//! back to the start of the loop are the only ones there, and until one has
//! been walked it says nothing about any owner.
//!
//! A write in an inner loop is judged for that loop, and then for each loop
//! around it: there it has to copy the first time a pass of the outer loop
//! reaches it, before its own copy leaves the place with one owner.
//!
//! Only a proved copy is reported, so a wrong line would be a bug and a
//! missing one is not. The work on a function is bounded by its size.

mod flow;
mod state;

use crate::{Func, FuncTypes, Loc, Program, Slot};
use flow::{Event, Flow, Path};
use state::{Known, State};
use std::collections::{BTreeMap, HashMap, HashSet};

/// A write that copies the whole of a collection whenever the loop reaches
/// it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopCopy {
    /// The file, relative to the package root, that holds all of it.
    pub path: String,
    pub line: u32,
    pub col: u32,
    /// The method that writes.
    pub op: String,
    /// The collection, as the source names it: `out`, `self.items`.
    pub place: String,
    /// Where the loop starts.
    pub loop_line: u32,
    pub loop_col: u32,
    /// The other owners, by position; at least one.
    pub held_by: Vec<HeldBy>,
}

/// What else holds a collection that is written.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct HeldBy {
    /// Where its variable is bound.
    pub line: u32,
    pub col: u32,
    /// As the source names it: `old`, or `history` for a list that holds
    /// the collection as an item.
    pub name: String,
    /// Whether the variable is a parameter.
    pub param: bool,
    /// `key` or `item`: it holds the collection only when the one read is
    /// present, since `or` gives another value when it is not.
    pub when: Option<&'static str>,
}

impl std::fmt::Display for LoopCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{} {} copies `{}` each time the loop at {}:{} reaches it",
            self.path, self.line, self.col, self.op, self.place, self.loop_line, self.loop_col
        )?;
        for h in &self.held_by {
            let bound = if h.param { "the parameter" } else { "bound" };
            write!(
                f,
                "\n  also held by: `{}`, {bound} at {}:{}",
                h.name, h.line, h.col
            )?;
            if let Some(what) = h.when {
                write!(f, ", when the {what} is present")?;
            }
        }
        Ok(())
    }
}

/// The writes that are found to copy a whole collection in a loop, by
/// position. `lists` says whether a function is read and a write in it
/// listed, by where each starts. The instances of one generic function are
/// united; one with no instance is not read, nor is the body of a function
/// literal.
pub fn copies_in_loops(prog: &Program, lists: impl Fn(Loc) -> bool) -> Vec<LoopCopy> {
    let mut out: BTreeMap<(&str, u32, u32), LoopCopy> = BTreeMap::new();
    for f in &prog.funcs {
        let Some(path) = prog.files.get(f.loc.file as usize) else {
            continue;
        };
        let Some(types) = f.types.as_ref().filter(|_| f.loc.line != 0 && lists(f.loc)) else {
            continue;
        };
        let flow = flow::read(prog, &f.body, types);
        for hit in Judge::new(&flow, types).hits() {
            if (flow.sites.get(hit.site)).is_some_and(|s| lists(s.loc))
                && let Some(c) = described(&flow, f, types, path, &hit)
            {
                out.entry((path, c.line, c.col)).or_insert(c);
            }
        }
    }
    out.into_values().collect()
}

/// A site found to copy, the loop it copies in, and the other owners.
struct Hit<'p> {
    site: usize,
    lap: usize,
    owners: Known<'p>,
}

/// `hit` in the words of the source; `None` when it names no owner.
fn described(
    flow: &Flow<'_>,
    f: &Func,
    types: &FuncTypes,
    path: &str,
    hit: &Hit<'_>,
) -> Option<LoopCopy> {
    let site = flow.sites.get(hit.site)?;
    let at = flow.loops.get(hit.lap)?.at;
    let place = shown(types, &site.place)?;
    let mut held: BTreeMap<(u32, u32, String), HeldBy> = BTreeMap::new();
    for (owner, when) in &hit.owners {
        let p = owner.path();
        let Some((name, loc)) = shown(types, p) else {
            continue;
        };
        let by = HeldBy {
            line: loc.line,
            col: loc.col,
            name: name.clone(),
            param: f.params.iter().any(|q| q.slot == p.root),
            when: *when,
        };
        let seen = held.entry((loc.line, loc.col, name)).or_insert(by);
        seen.when = seen.when.min(*when);
    }
    (!held.is_empty()).then(|| LoopCopy {
        path: path.to_string(),
        line: site.loc.line,
        col: site.loc.col,
        op: site.op.to_string(),
        place: place.0,
        loop_line: at.line,
        loop_col: at.col,
        held_by: held.into_values().collect(),
    })
}

/// `p` as the source names it, and where its variable is bound; `None` for
/// what the lowering made.
fn shown(types: &FuncTypes, p: &Path<'_>) -> Option<(String, Loc)> {
    let root = types.names.get(p.root as usize)?.as_ref()?;
    let mut name = root.name.clone();
    for f in &p.fields {
        name.push('.');
        name.push_str(f);
    }
    Some((name, root.loc))
}

/// One loop, cut down to what bears on some of the places it writes.
struct Lap<'f, 'p> {
    /// The places whose owners are kept.
    kept: Vec<Path<'p>>,
    /// The events of each block that bear on them.
    events: Vec<Vec<&'f Event<'p>>>,
}

/// How the blocks of a loop follow each other.
struct Order {
    /// The blocks before each block, inside the loop; for the first, the
    /// ones that go round.
    before: Vec<Vec<usize>>,
    /// Whether the loop can go round again after each block.
    again: Vec<bool>,
}

/// A write to judge in a loop.
#[derive(Clone, Copy)]
struct Ask {
    /// Its place in [`Flow::sites`].
    site: usize,
    /// Its block, counted from the first of the loop.
    block: usize,
    /// Whether it is in no loop inside this one.
    direct: bool,
}

/// How many written places are judged at once, how many are kept for them,
/// and how many fields deep. What is past the last two is left out, which
/// can only miss a copy.
const AT_ONCE: usize = 8;
const KEPT: usize = 32;
const DEEP: usize = 8;

/// How many steps the judging of a function may take, for each event and
/// block of it, so that its time grows with the size of the function. Past
/// that, the loops left are not judged.
const STEPS: usize = 4_000;

/// The steps ran out.
struct Spent;

/// What [`Judge::settle`] knows at the start of the loop, and before each
/// block of it.
type Settled<'p> = (State<'p>, Vec<Option<State<'p>>>);

struct Judge<'f, 'p> {
    flow: &'f Flow<'p>,
    types: &'f FuncTypes,
    /// The steps left.
    left: usize,
}

impl<'f, 'p> Judge<'f, 'p> {
    fn new(flow: &'f Flow<'p>, types: &'f FuncTypes) -> Self {
        let size: usize = flow.blocks.iter().map(|b| 1 + b.events.len()).sum();
        Judge {
            flow,
            types,
            left: size.saturating_mul(STEPS),
        }
    }

    fn spend(&mut self, n: usize) -> Result<(), Spent> {
        self.left = self.left.checked_sub(n).ok_or(Spent)?;
        Ok(())
    }

    /// Every site found to copy, each for the innermost loop it copies in.
    fn hits(mut self) -> Vec<Hit<'p>> {
        let mut out: Vec<Hit<'p>> = Vec::new();
        let mut found: HashSet<usize> = HashSet::new();
        // An inner loop comes after the ones around it.
        for lap in (0..self.flow.loops.len()).rev() {
            let from = out.len();
            let judged = self.judge(lap, &found, &mut out);
            found.extend(out.iter().skip(from).map(|h| h.site));
            if judged.is_err() {
                break;
            }
        }
        out
    }

    /// Adds the sites that copy in loop `lap` and are not `found` yet.
    fn judge(
        &mut self,
        lap: usize,
        found: &HashSet<usize>,
        out: &mut Vec<Hit<'p>>,
    ) -> Result<(), Spent> {
        let flow = self.flow;
        let Some(l) = flow.loops.get(lap) else {
            return Ok(());
        };
        let blocks = flow.blocks.get(l.head..l.end).unwrap_or_default();
        self.spend(blocks.iter().map(|b| 1 + b.events.len()).sum())?;
        let mut places: Vec<&Path<'p>> = Vec::new();
        let mut asks: HashMap<&Path<'p>, Vec<Ask>> = HashMap::new();
        for (block, b) in blocks.iter().enumerate() {
            for e in &b.events {
                if let Event::Write {
                    place,
                    site: Some(site),
                } = e
                    && !found.contains(site)
                {
                    let of = asks.entry(place).or_default();
                    if of.is_empty() {
                        places.push(place);
                    }
                    of.push(Ask {
                        site: *site,
                        block,
                        direct: b.within == Some(lap),
                    });
                }
            }
        }
        if places.is_empty() {
            return Ok(());
        }
        let order = self.order(l.head, blocks)?;
        for some in places.chunks(AT_ONCE) {
            let Some(work) = self.cut_down(blocks, some)? else {
                continue;
            };
            let start = State::open(work.kept.len());
            let Some((mut head, _)) = self.settle(&work, &order, start, true, None)? else {
                return Ok(());
            };
            // What no pass changes was never proved: only what one adds
            // counts.
            head.close();
            let Some((head, before)) = self.settle(&work, &order, head, true, None)? else {
                return Ok(());
            };
            for ask in some.iter().flat_map(|p| asks.get(p)).flatten() {
                if order.again.get(ask.block) != Some(&true) {
                    continue;
                }
                let owners = if ask.direct {
                    self.owners_at(&work, &before, ask)?
                } else {
                    // Where a pass first reaches it.
                    match self.settle(&work, &order, head.clone(), false, Some(ask.site))? {
                        Some((_, first)) => self.owners_at(&work, &first, ask)?,
                        None => None,
                    }
                };
                let Some(mut owners) = owners else { continue };
                owners.retain(|o, _| shown(self.types, o.path()).is_some());
                if !owners.is_empty() {
                    out.push(Hit {
                        site: ask.site,
                        lap,
                        owners,
                    });
                }
            }
        }
        Ok(())
    }

    /// How `blocks`, those of a loop whose first is block `head`, follow
    /// each other.
    fn order(&mut self, head: usize, blocks: &[flow::Block<'p>]) -> Result<Order, Spent> {
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); blocks.len()];
        for (b, block) in blocks.iter().enumerate() {
            self.spend(block.next.len())?;
            for n in &block.next {
                if let Some(v) = n.checked_sub(head).and_then(|n| before.get_mut(n)) {
                    v.push(b);
                }
            }
        }
        let mut again = vec![false; blocks.len()];
        let mut todo: Vec<usize> = before.first().cloned().unwrap_or_default();
        while let Some(b) = todo.pop() {
            self.spend(1)?;
            let Some(seen) = again.get_mut(b).filter(|s| !**s) else {
                continue;
            };
            *seen = true;
            // The first block starts the pass: what leads there is a pass
            // before.
            if b != 0 {
                todo.extend(before.get(b).into_iter().flatten());
            }
        }
        Ok(Order { before, again })
    }

    /// The loop of `blocks` cut down to what bears on the places `written`;
    /// nothing when none of them is ever shared in it.
    fn cut_down(
        &mut self,
        blocks: &'f [flow::Block<'p>],
        written: &[&Path<'p>],
    ) -> Result<Option<Lap<'f, 'p>>, Spent> {
        self.spend(blocks.iter().map(|b| 1 + b.events.len()).sum())?;
        // The slots a buffer of each slot can reach, and what is copied to
        // each slot.
        let mut reach: HashMap<Slot, Vec<Slot>> = HashMap::new();
        let mut copied: HashMap<Slot, Vec<(&Path<'p>, &Path<'p>)>> = HashMap::new();
        for e in blocks.iter().flat_map(|b| &b.events) {
            match e {
                Event::Copy { to, from } => {
                    reach.entry(to.root).or_default().push(from.root);
                    reach.entry(from.root).or_default().push(to.root);
                    copied.entry(to.root).or_default().push((to, from));
                }
                Event::Store { into, item } => {
                    reach.entry(item.root).or_default().push(into.root);
                }
                Event::Item { to, of, .. } => {
                    reach.entry(to.root).or_default().push(of.root);
                }
                Event::New { .. } | Event::Write { .. } | Event::Drain { .. } => {}
            }
        }
        let mut kept: Vec<Path<'p>> = (written.iter())
            .filter(|p| reach.contains_key(&p.root))
            .map(|p| (*p).clone())
            .collect();
        if kept.is_empty() {
            return Ok(None);
        }
        let mut near: HashSet<Slot> = kept.iter().map(|p| p.root).collect();
        let mut todo: Vec<Slot> = near.iter().copied().collect();
        while let Some(s) = todo.pop() {
            for &t in reach.get(&s).map(Vec::as_slice).unwrap_or_default() {
                self.spend(1)?;
                if near.insert(t) {
                    todo.push(t);
                }
            }
        }
        // What a kept place got its buffer from is kept too: it may hand
        // over owners of its own and end.
        let mut at = 0;
        while let Some(p) = kept.get(at).cloned() {
            at += 1;
            for (to, from) in copied.get(&p.root).map(Vec::as_slice).unwrap_or_default() {
                self.spend(kept.len())?;
                if let Some(rest) = p.inside(to) {
                    let more = from.join(rest);
                    if more.fields.len() <= DEEP && kept.len() < KEPT && !kept.contains(&more) {
                        kept.push(more);
                    }
                }
            }
        }
        let bears = |e: &&'f Event<'p>| match e {
            Event::New { to } | Event::Copy { to, .. } | Event::Item { to, .. } => {
                near.contains(&to.root)
            }
            Event::Store { item, .. } => near.contains(&item.root),
            Event::Write { place: p, .. } | Event::Drain { of: p } => near.contains(&p.root),
        };
        let events = (blocks.iter())
            .map(|b| b.events.iter().filter(bears).collect())
            .collect();
        Ok(Some(Lap { kept, events }))
    }

    /// Walks the loop from `head` until nothing changes, and gives what is
    /// known before each block. With `round`, `head` is met with what each
    /// pass leaves, and the result is nothing when no pass goes round.
    /// With `stop`, a path ends at that site.
    fn settle(
        &mut self,
        work: &Lap<'f, 'p>,
        order: &Order,
        head: State<'p>,
        round: bool,
        stop: Option<usize>,
    ) -> Result<Option<Settled<'p>>, Spent> {
        let n = work.events.len();
        let mut head = head;
        let mut before: Vec<Option<State<'p>>> = vec![None; n];
        let mut after: Vec<Option<State<'p>>> = vec![None; n];
        loop {
            let mut changed = false;
            for b in 0..n {
                let new = if b == 0 {
                    Some(head.clone())
                } else {
                    // Met with what it was: each step only takes owners
                    // away, so the walk ends.
                    let was = before.get(b).cloned().flatten();
                    self.meet_all(was, order.before.get(b), &after)?
                };
                self.spend(new.as_ref().map_or(1, State::size))?;
                let Some(slot) = before.get_mut(b).filter(|s| **s != new) else {
                    continue;
                };
                slot.clone_from(&new);
                changed = true;
                let end = match new {
                    Some(s) => self.walk(work, b, s, stop)?.0,
                    None => None,
                };
                if let Some(slot) = after.get_mut(b) {
                    *slot = end;
                }
            }
            if round {
                let Some(left) = self.meet_all(None, order.before.first(), &after)? else {
                    return Ok(None);
                };
                let next = self.meet(Some(left), Some(&head))?.unwrap_or_default();
                if next != head {
                    head = next;
                    changed = true;
                }
            }
            if !changed {
                return Ok(Some((head, before)));
            }
        }
    }

    /// `state` met with what is known after each of the blocks `from`.
    fn meet_all(
        &mut self,
        mut state: Option<State<'p>>,
        from: Option<&Vec<usize>>,
        after: &[Option<State<'p>>],
    ) -> Result<Option<State<'p>>, Spent> {
        for &p in from.into_iter().flatten() {
            state = self.meet(state, after.get(p).and_then(Option::as_ref))?;
        }
        Ok(state)
    }

    fn meet(
        &mut self,
        a: Option<State<'p>>,
        b: Option<&State<'p>>,
    ) -> Result<Option<State<'p>>, Spent> {
        self.spend(match (&a, b) {
            (Some(a), Some(b)) => a.meet_cost(b),
            (_, b) => b.map_or(1, State::size),
        })?;
        Ok(match (a, b) {
            (Some(mut a), Some(b)) => {
                a.meet(b);
                Some(a)
            }
            (None, b) => b.cloned(),
            (a, None) => a,
        })
    }

    /// Walks block `b` from `state`. The path ends before the write at site
    /// `stop`, if the block has it: then the second state is what is known
    /// there, and the first, what is known after the block, is nothing.
    fn walk(
        &mut self,
        work: &Lap<'f, 'p>,
        b: usize,
        mut state: State<'p>,
        stop: Option<usize>,
    ) -> Result<(Option<State<'p>>, Option<State<'p>>), Spent> {
        for e in work.events.get(b).into_iter().flatten() {
            if let Event::Write { site, .. } = e
                && stop.is_some()
                && *site == stop
            {
                return Ok((None, Some(state)));
            }
            self.spend(state.size())?;
            state.apply(&work.kept, e);
        }
        Ok((Some(state), None))
    }

    /// The owners of what `ask` writes, just before it.
    fn owners_at(
        &mut self,
        work: &Lap<'f, 'p>,
        before: &[Option<State<'p>>],
        ask: &Ask,
    ) -> Result<Option<Known<'p>>, Spent> {
        let Some(state) = before.get(ask.block).cloned().flatten() else {
            return Ok(None);
        };
        let at = self.walk(work, ask.block, state, Some(ask.site))?.1;
        let place = self.flow.sites.get(ask.site).map(|s| &s.place);
        let kept = work.kept.iter().position(|p| Some(p) == place);
        Ok(at.zip(kept).and_then(|(s, i)| s.into_known(i)))
    }
}
