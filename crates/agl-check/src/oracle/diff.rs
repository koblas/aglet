//! The safeguards one summary has and a later one loosens (DOC-SPEC 3,
//! "Loosened safeguards"; design 1092). Each row of the spec's table is one
//! function of [`ROWS`] over the matched items of the two.

use super::{
    Canon, Const, Foreign, Func, Impl, Other, Phrase, Place, Summary, Test, TestKind, Type, access,
    clauses, refine, tests,
};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// One function for each row of the table: what it lists of a [`Pair`].
pub const ROWS: &[fn(&Pair<'_>, &mut Vec<Change>)] = &[
    clauses::ensures,
    clauses::requires,
    clauses::status,
    refine::types,
    refine::parts,
    tests::tests,
    tests::impls,
    access::functions,
    access::types,
    access::narrowing,
    access::trust,
];

/// The row a [`Change`] belongs to, in the order of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Row {
    Ensures,
    Requires,
    Status,
    Refinement,
    Tests,
    Access,
    CapabilityType,
    Narrowing,
    Trust,
}

impl Row {
    pub fn as_str(self) -> &'static str {
        match self {
            Row::Ensures => "ensures",
            Row::Requires => "requires",
            Row::Status => "status",
            Row::Refinement => "refinement",
            Row::Tests => "tests",
            Row::Access => "access",
            Row::CapabilityType => "capability-type",
            Row::Narrowing => "narrowing",
            Row::Trust => "trust",
        }
    }
}

/// The revision a place is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    New,
    /// The item is gone.
    Old,
}

/// One loosened safeguard.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub row: Row,
    /// The qualified name of the item.
    pub item: String,
    /// What happened, as `ensures changed`.
    pub what: String,
    pub at: Place,
    pub side: Side,
    pub before: Option<String>,
    pub after: Option<String>,
    /// For a capability type, the functions that take it, by name.
    pub taken_by: Option<Vec<String>>,
}

/// What the items of the old summary are called in the new one.
#[derive(Default)]
pub(super) struct Names<'a> {
    /// The new name of each that has another one.
    pub(super) new: HashMap<&'a str, &'a str>,
    /// The types of the new summary, each of which has a row of its own.
    pub(super) types: HashSet<&'a str>,
}

impl<'a> Names<'a> {
    pub(super) fn of<'n>(&'n self, name: &'n str) -> &'n str {
        self.new.get(name).copied().unwrap_or(name)
    }

    /// Whether the new summary has a [`Type`] named `name`.
    pub(super) fn has_type(&self, name: &str) -> bool {
        self.types.contains(name)
    }

    fn add<T: Item>(&mut self, pairs: &[(&'a T, Option<&'a T>)]) {
        for (o, n) in pairs {
            if let Some(n) = n.filter(|n| n.key() != o.key()) {
                self.new.insert(o.key(), n.key());
            }
        }
    }
}

/// Each item of the old summary with the one it became, `None` for one
/// that is gone. Matches are one to one: by name, and then an item left
/// over goes with a new one that is the same but for its name.
pub struct Pair<'a> {
    pub funcs: Vec<(&'a Func, Option<&'a Func>)>,
    /// The functions of the new summary that no old one became.
    pub(super) fresh: Vec<&'a Func>,
    pub types: Vec<(&'a Type, Option<&'a Type>)>,
    pub tests: Vec<(&'a Test, Option<&'a Test>)>,
    /// Those of the old summary, and of the new.
    pub(super) impls: (&'a [Impl], &'a [Impl]),
    /// Each foreign function, and then those that no old one became.
    pub(super) foreign: (Vec<(&'a Foreign, Option<&'a Foreign>)>, Vec<&'a Foreign>),
    pub(super) names: Names<'a>,
}

/// An item that has a name and a text.
trait Item {
    fn key(&self) -> &str;
    fn canon(&self) -> &Canon;
    /// Only items of one kind match.
    fn kind(&self) -> Option<TestKind> {
        None
    }
}

macro_rules! item {
    ($($t:ty),*) => {$(
        impl Item for $t {
            fn key(&self) -> &str {
                &self.key
            }
            fn canon(&self) -> &Canon {
                &self.canon
            }
        }
    )*};
}

item!(Func, Type, Other, Foreign);

impl Item for Test {
    fn key(&self) -> &str {
        &self.key
    }
    fn canon(&self) -> &Canon {
        &self.canon
    }
    fn kind(&self) -> Option<TestKind> {
        Some(self.kind)
    }
}

/// The items that only one of the two summaries has the name of, each with
/// a class: two are in one class when they say the same, and each item they
/// name is the same or, where only one summary has it, in one class too. So
/// a rename is told from a swap for another item, however deep.
struct Lone<'a> {
    old: HashMap<&'a str, usize>,
    new: HashMap<&'a str, usize>,
}

/// What a text names: an item both summaries have, or the class of one.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Named<'a> {
    Item(&'a str),
    Class(usize),
}

/// An item's text, with what it names.
type Said<'a> = (Option<TestKind>, &'a str, Vec<Named<'a>>);

fn said<'a>(kind: Option<TestKind>, canon: &'a Canon, lone: &HashMap<&'a str, usize>) -> Said<'a> {
    let (text, items) = canon.with(|k| lone.get(k).map_or(Named::Item(k), |&c| Named::Class(c)));
    (kind, text, items)
}

impl<'a> Lone<'a> {
    fn new(old: &'a Summary, new: &'a Summary) -> Self {
        let (a, b) = (keys(old), keys(new));
        let only = |s: &'a Summary, other: &HashSet<&str>| -> Vec<_> {
            let all = (s.funcs.iter().map(said_by))
                .chain(s.types.iter().map(said_by))
                .chain(s.others.iter().map(said_by))
                .chain(s.tests.iter().map(said_by));
            all.filter(|(k, ..)| !other.contains(k)).collect()
        };
        let (a, b) = (only(old, &b), only(new, &a));
        let start = |items: &[(&'a str, Option<TestKind>, &'a Canon)]| {
            items.iter().map(|(k, ..)| (*k, 0)).collect()
        };
        let mut lone = Lone {
            old: start(&a),
            new: start(&b),
        };
        // Each round splits classes, so the last is the one that splits none.
        let mut count = 1;
        loop {
            let mut classes: HashMap<Said<'a>, usize> = HashMap::new();
            let mut next = |items: &[(&'a str, Option<TestKind>, &'a Canon)], was: &_| {
                (items.iter())
                    .map(|&(k, kind, canon)| {
                        let n = classes.len();
                        (k, *classes.entry(said(kind, canon, was)).or_insert(n))
                    })
                    .collect()
            };
            lone = Lone {
                old: next(&a, &lone.old),
                new: next(&b, &lone.new),
            };
            if classes.len() <= count {
                return lone;
            }
            count = classes.len();
        }
    }
}

fn said_by<T: Item>(t: &T) -> (&str, Option<TestKind>, &Canon) {
    (t.key(), t.kind(), t.canon())
}

fn keys(s: &Summary) -> HashSet<&str> {
    (s.funcs.iter().map(Item::key))
        .chain(s.types.iter().map(Item::key))
        .chain(s.others.iter().map(Item::key))
        .chain(s.tests.iter().map(Item::key))
        .collect()
}

/// The module or type that holds `key`, and the name in it.
fn split(key: &str) -> (&str, &str) {
    key.rsplit_once('.').unwrap_or(("", key))
}

/// Old items and the new ones they are matched with, one to one.
struct Matching<'a, T> {
    old: &'a [T],
    new: &'a [T],
    /// The new item of each old one, by index.
    to: Vec<Option<usize>>,
    taken: Vec<bool>,
}

impl<'a, T> Matching<'a, T> {
    fn new(old: &'a [T], new: &'a [T]) -> Self {
        Matching {
            old,
            new,
            to: vec![None; old.len()],
            taken: vec![false; new.len()],
        }
    }

    /// Matches, in order, the items left over whose keys are equal. An item
    /// with no key is not matched.
    fn by<K: std::hash::Hash + Eq>(
        &mut self,
        old_key: impl Fn(&'a T) -> Option<K>,
        new_key: impl Fn(&'a T) -> Option<K>,
    ) {
        let mut free: HashMap<K, VecDeque<usize>> = HashMap::new();
        for (i, (n, taken)) in self.new.iter().zip(&self.taken).enumerate() {
            if !taken && let Some(k) = new_key(n) {
                free.entry(k).or_default().push_back(i);
            }
        }
        for (o, to) in self.old.iter().zip(&mut self.to) {
            if to.is_none()
                && let Some(i) = old_key(o).and_then(|k| free.get_mut(&k)?.pop_front())
            {
                *to = Some(i);
                if let Some(t) = self.taken.get_mut(i) {
                    *t = true;
                }
            }
        }
    }

    /// The new items left over.
    fn fresh(&self) -> Vec<&'a T> {
        (self.new.iter().zip(&self.taken))
            .filter(|(_, taken)| !**taken)
            .map(|(n, _)| n)
            .collect()
    }

    fn pairs(self) -> Vec<(&'a T, Option<&'a T>)> {
        let new = self.new;
        (self.old.iter().zip(self.to))
            .map(|(o, i)| (o, i.and_then(|i| new.get(i))))
            .collect()
    }
}

impl<'a, T: Item> Matching<'a, T> {
    /// Matches the items left over by name, the one their type has now
    /// included, and then by text: one that was moved goes before one that
    /// was renamed.
    fn items(&mut self, names: &Names<'a>, lone: &Lone<'a>) {
        // An example's name is only its position.
        let named = |t: &T| t.kind() != Some(TestKind::Example);
        self.by(
            |t| {
                let (owner, name) = split(t.key());
                let owner = names.new.get(owner).copied().unwrap_or(owner);
                named(t).then_some((t.kind(), owner, name))
            },
            |t| {
                let (owner, name) = split(t.key());
                named(t).then_some((t.kind(), owner, name))
            },
        );
        let text = |t: &'a T, lone: &HashMap<&'a str, usize>| said(t.kind(), t.canon(), lone);
        self.by(
            |t| Some((split(t.key()).1, text(t, &lone.old))),
            |t| Some((split(t.key()).1, text(t, &lone.new))),
        );
        self.by(|t| Some(text(t, &lone.old)), |t| Some(text(t, &lone.new)));
    }
}

impl<'a> Pair<'a> {
    fn new(old: &'a Summary, new: &'a Summary) -> Pair<'a> {
        let lone = Lone::new(old, new);
        let mut names = Names {
            types: new.types.iter().map(Item::key).collect(),
            ..Names::default()
        };
        let mut types = Matching::new(&old.types, &new.types);
        types.items(&names, &lone);
        let types = types.pairs();
        names.add(&types);
        let mut others = Matching::new(&old.others, &new.others);
        others.items(&names, &lone);
        names.add(&others.pairs());
        let mut funcs = Matching::new(&old.funcs, &new.funcs);
        funcs.items(&names, &lone);
        let fresh = funcs.fresh();
        let funcs = funcs.pairs();
        names.add(&funcs);
        let mut foreign = Matching::new(&old.foreign, &new.foreign);
        foreign.items(&names, &lone);
        let fresh_foreign = foreign.fresh();
        let mut tests = Matching::new(&old.tests, &new.tests);
        // An example's name is its position, so within its item its text
        // says which it is, and then the order of those left.
        let example = |t: &'a Test| t.kind == TestKind::Example;
        let now = |k: &'a str| names.new.get(k).copied().unwrap_or(k);
        tests.by(
            |t| example(t).then(|| (now(&t.item), t.canon.with(now))),
            |t| example(t).then(|| (t.item.as_str(), t.canon.with(|k| k))),
        );
        tests.by(
            |t| example(t).then(|| now(&t.item)),
            |t| example(t).then_some(t.item.as_str()),
        );
        // A test matches only one of its own kind: as a helper it no longer
        // runs on its own.
        tests.items(&names, &lone);
        let tests = tests.pairs();
        names.add(&tests);
        Pair {
            funcs,
            fresh,
            types,
            tests,
            impls: (&old.impls, &new.impls),
            foreign: (foreign.pairs(), fresh_foreign),
            names,
        }
    }
}

/// Each safeguard of `old` that `new` loosens, by file, line and row.
pub fn diff(old: &Summary, new: &Summary) -> Vec<Change> {
    let pair = Pair::new(old, new);
    let mut out = Vec::new();
    for row in ROWS {
        row(&pair, &mut out);
    }
    // The sort is stable, so the changes of one place stay as their row
    // found them.
    out.sort_by(|a, b| {
        let key = |c: &Change| (c.at.line, c.row, c.at.col, c.side);
        (a.at.path.cmp(&b.at.path)).then_with(|| key(a).cmp(&key(b)))
    });
    out
}

/// How the parts of an item, such as its clauses, became those of another.
pub(super) struct Parts<'a, T> {
    pub(super) same: Vec<(&'a T, &'a T)>,
    /// Each old part that is gone with the first new one left that is not
    /// an old one and is `alike`.
    pub(super) changed: Vec<(&'a T, &'a T)>,
    pub(super) removed: Vec<&'a T>,
    pub(super) added: Vec<&'a T>,
}

/// Matches the parts that are `same`, one to one and in order, and then
/// those left that are `alike`.
pub(super) fn parts<'a, T>(
    old: impl IntoIterator<Item = &'a T>,
    new: impl IntoIterator<Item = &'a T>,
    same: impl Fn(&T, &T) -> bool,
    alike: impl Fn(&T, &T) -> bool,
) -> Parts<'a, T> {
    let mut fresh: Vec<&T> = new.into_iter().collect();
    let mut kept = Vec::new();
    let mut gone = Vec::new();
    for o in old {
        match fresh.iter().position(|n| same(o, n)) {
            Some(i) => kept.push((o, fresh.remove(i))),
            None => gone.push(o),
        }
    }
    let (mut changed, mut removed) = (Vec::new(), Vec::new());
    for o in gone {
        match fresh.iter().position(|n| alike(o, n)) {
            Some(i) => changed.push((o, fresh.remove(i))),
            None => removed.push(o),
        }
    }
    Parts {
        same: kept,
        changed,
        removed,
        added: fresh,
    }
}

impl Phrase {
    /// Whether `new`, of the later revision, says the same: a constant that
    /// one reads is a part of what it says.
    pub(super) fn same(&self, new: &Phrase, names: &Names<'_>) -> bool {
        self.canon.same(&new.canon, names)
            && self.consts.len() == new.consts.len()
            && (self.consts.iter()).all(|(k, c)| {
                (new.consts.get(names.of(k))).is_some_and(|n| c.canon.same(&n.canon, names))
            })
    }
}

/// What `old` and `new` say, as written, with what the words stand for
/// where only that sets them apart: a constant in them, or an item that
/// both name with the same words.
pub(super) fn told(old: &Phrase, new: &Phrase, names: &Names<'_>) -> (String, String) {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let words = old.text == new.text;
    if words {
        before = old.canon.apart(&new.canon, |o, n| names.of(o) == n);
        after = new.canon.apart(&old.canon, |n, o| names.of(o) == n);
    }
    if words || old.canon.same(&new.canon, names) {
        let kept = |k: &str, c: &Const| {
            (new.consts.get(names.of(k))).is_some_and(|n| c.canon.same(&n.canon, names))
        };
        // By the name each has now.
        let kept: HashSet<&str> = (old.consts.iter())
            .filter(|(k, c)| kept(k, c))
            .map(|(k, _)| names.of(k))
            .collect();
        before.extend(values(&old.consts, &|k| kept.contains(names.of(k))));
        after.extend(values(&new.consts, &|k| kept.contains(k)));
    }
    (with(&old.text, &before), with(&new.text, &after))
}

/// Each constant that is not `kept`, as `limit = 10`: with its qualified
/// name when another one has the same name.
fn values(consts: &BTreeMap<Rc<str>, Rc<Const>>, kept: &dyn Fn(&str) -> bool) -> Vec<String> {
    (consts.iter())
        .filter(|(k, _)| !kept(k))
        .map(|(k, c)| {
            let alone = consts.values().filter(|o| o.name == c.name).count() == 1;
            let name = if alone { c.name.as_str() } else { k };
            format!("{name} = {}", c.text)
        })
        .collect()
}

/// `text`, and what its words stand for.
pub(super) fn with(text: &str, words: &[String]) -> String {
    if words.is_empty() {
        return text.to_string();
    }
    format!("{text}, where {}", words.join(", "))
}
