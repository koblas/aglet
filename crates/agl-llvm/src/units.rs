//! A program's module cut into several, for clang to compile side by side
//! and `agl build` to keep between builds (design 1074).
//!
//! The cut is made in the emitted text. Each function has one home, the unit
//! of the module that declares it, and a small one is also given to every
//! unit that calls it, to inline (`available_externally`). What a unit holds
//! depends on the source of its own functions and those it inlines, and on
//! nothing else of the program: names are digests of what the program calls
//! a thing, or of the thing's text, and a unit numbers its call sites from a
//! base of its own. So an edit leaves the text of most units as it was.
//!
//! Only speed hangs on a digest: names are made unique here, whatever they
//! collide with, and what is kept is found by the whole text of its unit.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::{self, Write as _};
use std::hash::{DefaultHasher, Hash, Hasher};

/// The text from which a module is cut. The programs of the speed bar
/// (BK-125) are below it: at most 190 KB.
pub const SPLIT_FROM: usize = 512 * 1024;

/// About how much text a unit has at most, unless one function has more.
const UNIT_TEXT: usize = 128 * 1024;

/// The longest text of a function that other units get to inline.
const INLINE_TEXT: usize = 2 * 1024;

/// The fewest call sites a unit has numbers for. It has a power of two of
/// them, so that the next unit's seldom move.
const LEAST_SITES: usize = 16;

/// Turns of the digest of a function with no name of its own over the
/// digests of what it refers to.
const TURNS: usize = 8;

/// A return-trace entry is a location index times this plus its kind
/// (`agl-rt` `SITE_KINDS`).
pub(crate) const SITE_KINDS: usize = 41;

const OPEN: char = '\u{1}';
const CLOSE: char = '\u{2}';

/// An `i32` operand that says where in the source: a location's index, or a
/// return-trace entry for it. Emitted text holds a mark in its place until
/// [`whole`] or [`split`] numbers the locations.
#[derive(Clone, Copy, Debug)]
pub(crate) struct At {
    loc: usize,
    kind: Option<usize>,
}

impl At {
    pub(crate) fn new(loc: usize) -> At {
        At { loc, kind: None }
    }

    /// The return-trace entry of kind `kind` here.
    pub(crate) fn trace(self, kind: usize) -> At {
        At {
            kind: Some(kind),
            ..self
        }
    }

    /// The operand, once the location's index is `loc`.
    fn number(self, loc: usize) -> usize {
        match self.kind {
            Some(kind) => loc * SITE_KINDS + kind,
            None => loc,
        }
    }

    /// Reads what [`At`] prints between its two marks.
    fn read(text: &str) -> Option<At> {
        let (loc, kind) = match text.split_once('+') {
            Some((loc, kind)) => (loc, Some(kind.parse().ok()?)),
            None => (text, None),
        };
        let loc = loc.parse().ok()?;
        Some(At { loc, kind })
    }
}

impl fmt::Display for At {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            Some(kind) => write!(f, "{OPEN}{}+{kind}{CLOSE}", self.loc),
            None => write!(f, "{OPEN}{}{CLOSE}", self.loc),
        }
    }
}

/// `text` with each location numbered as the emitter did.
pub(crate) fn whole(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    each_part(text, &|_| None, |part| match part {
        Part::Text(t) => out.push_str(t),
        Part::At(at) => {
            let _ = write!(out, "{}", at.number(at.loc));
        }
        Part::Sym(_) => {}
    });
    out
}

/// The table `@agl_locs` of the locations `locs`, `None` for a number no
/// location has, and their texts.
pub(crate) fn loc_table(locs: &[Option<&str>]) -> String {
    let mut out = String::new();
    let mut table = String::new();
    for (i, text) in locs.iter().enumerate() {
        table.push_str(if i > 0 { ", " } else { "" });
        let Some(text) = text else {
            table.push_str("ptr null");
            continue;
        };
        let _ = writeln!(
            out,
            "@loc{i} = private unnamed_addr constant [{} x i8] c\"{}\\00\"",
            text.len() + 1,
            crate::emit::c_bytes(text.as_bytes())
        );
        let _ = write!(table, "ptr @loc{i}");
    }
    if locs.is_empty() {
        table.push_str("ptr null");
    }
    let _ = writeln!(
        out,
        "@agl_locs = constant [{} x ptr] [{table}]",
        locs.len().max(1)
    );
    out
}

/// A piece of emitted text.
#[derive(Clone, Copy)]
enum Part<'t> {
    Text(&'t str),
    /// A name that `known` gave a number.
    Sym(usize),
    At(At),
}

/// Whether `b` may be in a name after its `@`.
fn in_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'$')
}

/// Cuts `text` at each location, and at each `@name` that `known` numbers.
/// Constant text (`c"…"`) and comments hold neither.
fn each_part<'t>(
    text: &'t str,
    known: &dyn Fn(&str) -> Option<usize>,
    mut f: impl FnMut(Part<'t>),
) {
    let mut rest = text;
    let mut from = 0;
    while let Some(at) = rest
        .get(from..)
        .and_then(|r| r.find(['@', OPEN, '"', ';']))
        .map(|i| i + from)
    {
        let (before, here) = rest.split_at(at);
        let end = match here.as_bytes().first() {
            Some(b'"') => {
                from = at + 1 + here.get(1..).and_then(|r| r.find('"')).map_or(0, |i| i + 1);
                continue;
            }
            Some(b';') => {
                from = at + here.find('\n').unwrap_or(here.len());
                continue;
            }
            Some(b'@') => {
                let len = 1 + here.bytes().skip(1).take_while(|b| in_name(*b)).count();
                let sym = here.get(1..len).and_then(known);
                let Some(sym) = sym else {
                    from = at + len;
                    continue;
                };
                f(Part::Text(before));
                f(Part::Sym(sym));
                len
            }
            _ => {
                let end = here.find(CLOSE).unwrap_or(here.len());
                let Some(mark) = here.get(1..end).and_then(At::read) else {
                    from = at + 1;
                    continue;
                };
                f(Part::Text(before));
                f(Part::At(mark));
                end + 1
            }
        };
        rest = here.get(end..).unwrap_or_default();
        from = 0;
    }
    f(Part::Text(rest));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Function,
    /// A variable or a constant that one unit defines.
    Data,
    /// A constant whose address says nothing: each unit has its own.
    Constant,
}

/// One definition of the module.
struct Item<'t> {
    kind: Kind,
    /// Its name in the whole module.
    name: &'t str,
    /// What the program calls it, or nothing.
    called: &'t str,
    /// Whether the emitter kept it to the module.
    private: bool,
    /// What follows the linkage, first line to last.
    text: &'t str,
    parts: Vec<Part<'t>>,
}

impl Item<'_> {
    /// The definitions it refers to, itself perhaps among them.
    fn refs(&self) -> impl Iterator<Item = usize> + '_ {
        self.parts.iter().filter_map(|p| match p {
            Part::Sym(s) => Some(*s),
            _ => None,
        })
    }

    /// A function's result, name and parameters, or a variable's type with
    /// `global` or `constant` before it.
    fn signature(&self) -> &str {
        let line = self.text.lines().next().unwrap_or_default();
        let (from, open, close) = match self.kind {
            Kind::Function => (line.find('@').unwrap_or(0), ['('; 3], [')'; 3]),
            _ => (
                line.find(' ').map_or(0, |i| i + 1),
                ['{', '[', '<'],
                ['}', ']', '>'],
            ),
        };
        let mut depth = 0usize;
        for (i, c) in line.char_indices().skip_while(|(i, _)| *i < from) {
            if open.contains(&c) {
                depth += 1;
            } else if close.contains(&c) {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return line.get(..=i).unwrap_or(line);
                }
            } else if depth == 0 && c == ' ' && self.kind != Kind::Function {
                return line.get(..i).unwrap_or(line);
            }
        }
        line
    }
}

/// The module's definitions, and the text that every unit has before its own.
fn items(text: &str) -> (String, Vec<Item<'_>>) {
    let mut shared = String::new();
    let mut found = Vec::new();
    let mut called = "";
    let mut rest = text;
    while !rest.is_empty() {
        let line_end = rest.find('\n').map_or(rest.len(), |i| i + 1);
        let function = rest.starts_with("define ");
        let end = if function {
            rest.find("\n}\n").map_or(rest.len(), |i| i + 3)
        } else {
            line_end
        };
        let (this, next) = rest.split_at(end);
        rest = next;
        if let Some(name) = this.strip_prefix("; ") {
            called = name.trim_end();
            continue;
        }
        let called = std::mem::take(&mut called);
        let mut own = None;
        if let Some(def) = this.strip_prefix("define ") {
            let private = def.strip_prefix("private ");
            // Those the emitter calls `internal` are to be inlined everywhere.
            if !def.starts_with("internal ") {
                own = Some((Kind::Function, private.is_some(), private.unwrap_or(def)));
            }
        } else if let Some((_, def)) = this.strip_prefix('@').and_then(|l| l.split_once(" = ")) {
            let bare = ["private ", "internal "]
                .iter()
                .find_map(|l| def.strip_prefix(l));
            if let Some(constant) = bare.and_then(|d| d.strip_prefix("unnamed_addr ")) {
                own = Some((Kind::Constant, true, constant));
            } else if !def.starts_with("external ") {
                own = Some((Kind::Data, bare.is_some(), bare.unwrap_or(def)));
            }
        }
        let name = this.split_once('@').map_or("", |(_, n)| n);
        let len = name.bytes().take_while(|b| in_name(*b)).count();
        match own {
            Some((kind, private, text)) => found.push(Item {
                kind,
                name: name.get(..len).unwrap_or_default(),
                called,
                private,
                text,
                parts: Vec::new(),
            }),
            None if this.trim().is_empty() => {}
            None => shared.push_str(this),
        }
    }
    let numbers: HashMap<&str, usize> =
        found.iter().enumerate().map(|(i, x)| (x.name, i)).collect();
    for item in &mut found {
        let parts = &mut item.parts;
        each_part(item.text, &|n| numbers.get(n).copied(), |p| parts.push(p));
    }
    (shared, found)
}

fn digest(of: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    of.hash(&mut h);
    h.finish()
}

/// What the program calls a lambda without the number it has among all the
/// program's, and that number.
fn unnumbered(called: &str) -> (&str, usize) {
    let lambda = called
        .strip_suffix('>')
        .and_then(|c| c.rsplit_once("<lambda "));
    match lambda {
        Some((of, n)) => (of, n.parse().unwrap_or(0)),
        None => (called, 0),
    }
}

/// A name for each item, that an edit elsewhere leaves as it is.
fn names(items: &[Item]) -> Vec<String> {
    let numbers: HashMap<&str, usize> =
        items.iter().enumerate().map(|(i, x)| (x.name, i)).collect();
    // A constant's variables go by its initializer.
    let initializer = |x: &Item| {
        let id = x.name.strip_prefix("cv").or(x.name.strip_prefix("cd"))?;
        let ci = items.get(*numbers.get(format!("ci{id}").as_str())?)?;
        Some(digest((x.name.get(..2), ci.called)))
    };
    let own: Vec<Option<u64>> = items
        .iter()
        .map(|x| {
            if x.name.starts_with("agl_") {
                Some(digest(x.name))
            } else if !x.called.is_empty() {
                Some(digest(unnumbered(x.called).0))
            } else {
                initializer(x)
            }
        })
        .collect();
    let bare: Vec<u64> = items
        .iter()
        .map(|x| {
            let mut h = DefaultHasher::new();
            for p in &x.parts {
                match p {
                    Part::Text(t) => t.hash(&mut h),
                    Part::At(at) => at.kind.hash(&mut h),
                    Part::Sym(_) => 0u8.hash(&mut h),
                }
            }
            h.finish()
        })
        .collect();
    let mut now: Vec<u64> = own
        .iter()
        .zip(&bare)
        .map(|(o, b)| o.unwrap_or(*b))
        .collect();
    for _ in 0..TURNS {
        now = items
            .iter()
            .zip(own.iter().zip(&bare))
            .map(|(x, (own, bare))| {
                own.unwrap_or_else(|| {
                    let refs: Vec<_> = x.refs().map(|r| now.get(r)).collect();
                    digest((bare, refs))
                })
            })
            .collect();
    }
    let mut order: Vec<(u64, usize, usize)> = items
        .iter()
        .zip(&now)
        .enumerate()
        .map(|(i, (x, d))| (*d, unnumbered(x.called).1, i))
        .collect();
    order.sort_unstable();
    let mut names = vec![String::new(); items.len()];
    let mut last = (0, 0usize);
    for (d, _, i) in order {
        last = (d, if last.0 == d { last.1 + 1 } else { 0 });
        if let (Some(name), Some(x)) = (names.get_mut(i), items.get(i)) {
            *name = if x.name.starts_with("agl_") {
                x.name.to_string()
            } else {
                format!("u{d:016x}.{}", last.1)
            };
        }
    }
    names
}

/// The module that declares what the program calls `called`: the names before
/// the last, up to a type's.
fn module_of(called: &str) -> &str {
    let path = called.split('<').next().unwrap_or_default();
    let path = path.trim_end_matches('.');
    let mut end = 0;
    for (i, _) in path.match_indices('.') {
        let name = path.get(end..i).unwrap_or_default();
        if name.trim_start_matches('.').starts_with(char::is_uppercase) {
            break;
        }
        end = i;
    }
    path.get(..end).unwrap_or_default()
}

/// Where an item without a name of the program's is: with those that refer to
/// it, or, when they are of several modules, apart.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Home<'t> {
    Unknown,
    In(&'t str),
    Shared,
}

/// The module each item goes with.
fn homes<'t>(items: &[Item<'t>]) -> Vec<Home<'t>> {
    let mut homes: Vec<Home> = items
        .iter()
        .map(|x| match x.called {
            _ if x.name.starts_with("agl_") => Home::In(""),
            "" => Home::Unknown,
            called => Home::In(module_of(called)),
        })
        .collect();
    let named: Vec<bool> = homes.iter().map(|h| *h != Home::Unknown).collect();
    let mut todo: Vec<usize> = (0..items.len())
        .filter(|i| named.get(*i) == Some(&true))
        .collect();
    while let Some(i) = todo.pop() {
        let (Some(x), Some(&from)) = (items.get(i), homes.get(i)) else {
            continue;
        };
        for r in x.refs() {
            let (Some(home), Some(false)) = (homes.get_mut(r), named.get(r)) else {
                continue;
            };
            let next = match *home {
                Home::Unknown => from,
                h if h == from => h,
                _ => Home::Shared,
            };
            if next != *home {
                *home = next;
                todo.push(r);
            }
        }
    }
    homes
}

/// The items of a unit, each list in order of name.
#[derive(Default)]
struct Unit {
    own: BTreeSet<usize>,
    /// Functions of other units, to inline.
    inlined: BTreeSet<usize>,
    /// Items of other units that it only refers to.
    outside: BTreeSet<usize>,
    constants: BTreeSet<usize>,
    /// The locations of its own functions, in order, and the number of the
    /// first.
    locs: Vec<usize>,
    base: usize,
}

/// Cuts the module `text`, whose locations read `locs`, into the units it is
/// made of. The first holds what the runtime reads.
pub(crate) fn split(text: &str, locs: &[String]) -> Vec<String> {
    let (shared, mut items) = items(text);
    // By name from here on: an index is a rank.
    let names = {
        let names = names(&items);
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|i| names.get(*i));
        let mut rank = vec![0; items.len()];
        for (new, old) in order.iter().enumerate() {
            if let Some(r) = rank.get_mut(*old) {
                *r = new;
            }
        }
        for x in &mut items {
            for p in &mut x.parts {
                if let Part::Sym(s) = p {
                    *s = rank.get(*s).copied().unwrap_or(*s);
                }
            }
        }
        let mut sorted: Vec<(String, Item)> = names.into_iter().zip(items).collect();
        sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let (names, by_name): (Vec<_>, Vec<_>) = sorted.into_iter().unzip();
        items = by_name;
        names
    };
    let cut = Cut {
        home: units_of(&items, &names),
        shared,
        items,
        names,
    };
    cut.render(locs)
}

/// The unit of each item, by module and part of it.
fn units_of(items: &[Item], names: &[String]) -> Vec<usize> {
    let homes = homes(items);
    // Before every module's name.
    let key = |h: &Home| match h {
        Home::In(m) => (m.is_empty(), (*m).to_string()),
        Home::Shared | Home::Unknown => (false, "~".to_string()),
    };
    let mut sizes: BTreeMap<_, usize> = BTreeMap::new();
    for (x, h) in items.iter().zip(&homes) {
        *sizes.entry(key(h)).or_default() += x.text.len();
    }
    let parts = |k: &(bool, String)| {
        let size = sizes.get(k).copied().unwrap_or(0);
        if k.0 {
            return 1;
        }
        size.div_ceil(UNIT_TEXT).max(1).next_power_of_two() as u64
    };
    let at: Vec<(bool, String, u64)> = items
        .iter()
        .zip(&homes)
        .zip(names)
        .map(|((_, h), name)| {
            let k = key(h);
            let part = digest(name) % parts(&k);
            (!k.0, k.1, part)
        })
        .collect();
    let all: BTreeSet<_> = at.iter().collect();
    let number: HashMap<_, usize> = all.into_iter().enumerate().map(|(i, k)| (k, i)).collect();
    at.iter().filter_map(|k| number.get(k).copied()).collect()
}

struct Cut<'t> {
    shared: String,
    items: Vec<Item<'t>>,
    names: Vec<String>,
    home: Vec<usize>,
}

impl Cut<'_> {
    fn render(&self, locs: &[String]) -> Vec<String> {
        let mut units: Vec<Unit> = Vec::new();
        units.resize_with(self.home.iter().max().map_or(1, |m| m + 1), Unit::default);
        for (i, h) in self.home.iter().enumerate() {
            let constant = self.items.get(i).is_none_or(|x| x.kind == Kind::Constant);
            if let Some(u) = units.get_mut(*h).filter(|_| !constant) {
                u.own.insert(i);
            }
        }
        let mut always = BTreeSet::new();
        let numbers: HashMap<&str, usize> = (self.items.iter().enumerate())
            .map(|(i, x)| (x.name, i))
            .collect();
        each_part(&self.shared, &|n| numbers.get(n).copied(), |p| {
            if let Part::Sym(s) = p {
                always.insert(s);
            }
        });
        // What another unit names has to be seen outside its own.
        let mut seen = vec![false; self.items.len()];
        for (n, u) in units.iter_mut().enumerate() {
            self.fill(n, u, &always);
            for i in u.inlined.iter().chain(&u.outside) {
                if let Some(s) = seen.get_mut(*i) {
                    *s = true;
                }
            }
        }
        // The number of each location, by the unit and the location.
        let mut number = HashMap::new();
        let mut table: Vec<Option<&str>> = Vec::new();
        for (n, u) in units.iter_mut().enumerate() {
            u.base = table.len();
            for (i, l) in u.locs.iter().enumerate() {
                number.insert((n, *l), u.base + i);
                table.push(locs.get(*l).map(String::as_str));
            }
            let room = u.locs.len().max(LEAST_SITES).next_power_of_two();
            table.resize(u.base + room, None);
        }
        let mut out: Vec<String> = units.iter().map(|u| self.unit(u, &seen, &number)).collect();
        if let Some(first) = out.first_mut() {
            first.push_str(&loc_table(&table));
        }
        out
    }

    /// Finds what unit `n`, which has its own items, needs of the others.
    fn fill(&self, n: usize, u: &mut Unit, always: &BTreeSet<usize>) {
        let mut todo: Vec<usize> = always.iter().copied().collect();
        let mut known = BTreeSet::new();
        for i in &u.own {
            let Some(x) = self.items.get(*i) else {
                continue;
            };
            todo.extend(x.refs());
            for p in &x.parts {
                if let Part::At(at) = p
                    && known.insert(at.loc)
                {
                    u.locs.push(at.loc);
                }
            }
        }
        // Only what the unit's own functions call is there to inline: what
        // that calls in turn would be all the short functions of the program.
        let inline = |i: &usize| {
            let x = self.items.get(*i);
            self.home.get(*i) != Some(&n)
                && x.is_some_and(|x| x.kind == Kind::Function && x.text.len() <= INLINE_TEXT)
        };
        u.inlined = todo.iter().copied().filter(inline).collect();
        for x in u.inlined.iter().filter_map(|i| self.items.get(*i)) {
            todo.extend(x.refs());
        }
        while let Some(i) = todo.pop() {
            let Some(x) = self.items.get(i) else {
                continue;
            };
            if x.kind == Kind::Constant {
                if u.constants.insert(i) {
                    todo.extend(x.refs());
                }
            } else if self.home.get(i) != Some(&n) && !u.inlined.contains(&i) {
                u.outside.insert(i);
            }
        }
    }

    fn unit(&self, u: &Unit, seen: &[bool], number: &HashMap<(usize, usize), usize>) -> String {
        let mut out = self.shared.clone();
        out.push('\n');
        // A constant goes by its place in the unit.
        let constants: HashMap<usize, usize> = u
            .constants
            .iter()
            .enumerate()
            .map(|(n, i)| (*i, n))
            .collect();
        let put = |out: &mut String, i: usize, parts: &[Part]| {
            let home = self.home.get(i).copied().unwrap_or(0);
            for p in parts {
                let _ = match p {
                    Part::Text(t) => out.write_str(t),
                    Part::At(at) => {
                        let loc = number.get(&(home, at.loc)).copied().unwrap_or(0);
                        write!(out, "{}", at.number(loc))
                    }
                    Part::Sym(s) => match constants.get(s) {
                        Some(n) => write!(out, "@s{n}"),
                        None => write!(out, "@{}", self.name(*s)),
                    },
                };
            }
        };
        let get = |i: &usize| self.items.get(*i).map(|x| (*i, x));
        for (i, x) in u.constants.iter().filter_map(get) {
            let n = constants.get(&i).copied().unwrap_or(0);
            let _ = write!(out, "@s{n} = private unnamed_addr ");
            put(&mut out, i, &x.parts);
        }
        for (i, x) in u.outside.iter().filter_map(get) {
            let of = x.signature();
            let _ = match x.kind {
                Kind::Function => {
                    let (result, rest) = of.split_once('@').unwrap_or((of, ""));
                    let params = rest.trim_start_matches(|c: char| c != '(');
                    writeln!(out, "declare hidden {result}@{}{params} #0", self.name(i))
                }
                _ => writeln!(out, "@{} = external hidden {of}", self.name(i)),
            };
        }
        for (i, x) in u.own.iter().filter_map(get) {
            // A function that the program names is no more the unit's own than
            // it is the whole module's, so that clang treats it as there.
            let linkage = if !x.private {
                if x.name.starts_with("agl_") {
                    ""
                } else {
                    "hidden "
                }
            } else if seen.get(i) == Some(&true) {
                "hidden "
            } else {
                "internal "
            };
            let _ = match x.kind {
                Kind::Function => write!(out, "\ndefine {linkage}"),
                _ => write!(out, "@{} = {linkage}", self.name(i)),
            };
            put(&mut out, i, &x.parts);
        }
        for (i, x) in u.inlined.iter().filter_map(get) {
            out.push_str("\ndefine available_externally hidden ");
            put(&mut out, i, &x.parts);
        }
        out
    }

    fn name(&self, i: usize) -> &str {
        self.names.get(i).map_or("", String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_is_the_number_of_its_location_or_entry() {
        let text = format!(
            "call void @f(i32 {}, i32 {})",
            At::new(3),
            At::new(2).trace(5)
        );
        assert_eq!(whole(&text), "call void @f(i32 3, i32 87)");
    }

    #[test]
    fn a_module_is_the_names_before_a_type_or_the_last() {
        for (called, module) in [
            ("app.main", "app"),
            ("app.a.b.f", "app.a.b"),
            ("app.a.Book.from", "app.a"),
            ("app.a.Book.from.<lambda 3>", "app.a"),
            ("app.a.f.<lambda 12>", "app.a"),
            ("app.a.read<b.Seats>", "app.a"),
            ("f", ""),
        ] {
            let called = unnumbered(called).0;
            assert_eq!(module_of(called), module, "{called}");
        }
    }

    #[test]
    fn a_name_in_a_text_or_a_comment_is_not_cut() {
        let mut parts = Vec::new();
        let text = "@a = c\"@b\" ; @b\n@b";
        each_part(text, &|n| (n == "b").then_some(7), |p| {
            parts.push(match p {
                Part::Text(t) => t.to_string(),
                Part::Sym(s) => s.to_string(),
                Part::At(_) => unreachable!(),
            });
        });
        assert_eq!(parts, ["@a = c\"@b\" ; @b\n", "7", ""]);
    }

    /// `n` lines that no unit takes to inline.
    fn long(n: usize) -> String {
        "  call void @agl_rt_x()\n".repeat(n)
    }

    /// A module: `app.one` calls `app.b.two` and both a helper, which
    /// releases through another. `more` goes before them, and `extra` in the
    /// body of `app.one`.
    fn module(more: &str, extra: &str, first_id: usize) -> (String, Vec<String>) {
        let (one, two) = (first_id, first_id + 1);
        let (a, b) = (At::new(one), At::new(two));
        let text = format!(
            "%str = type {{ ptr }}\n\
             @s0 = private unnamed_addr constant [2 x i8] c\"hi\"\n\
             @agl_std_env = private global {{ i64, ptr }} {{ i64 1, ptr null }}, align 8\n\
             declare void @agl_rt_x()\n\n\
             define internal void @agl_ask() alwaysinline #0 {{\nentry:\n  ret void\n}}\n\n\
             define i32 @agl_program_main() #0 {{\nentry:\n  call void @f{one}(ptr @s0)\n  ret i32 0\n}}\n\n\
             {more}\
             ; app.one\ndefine void @f{one}(ptr %a0) #0 {{\nentry:\n{extra}  call void @agl_ask()\n  call void @f{two}(ptr @s0, i32 {a})\n  call void @h{one}(ptr @agl_std_env)\n{}  ret void\n}}\n\n\
             ; app.b.two\ndefine void @f{two}(ptr %a0, i32 %a1) #0 personality ptr @agl_rt_personality {{\nentry:\n  call void @h{one}(ptr %a0)\n  call void @agl_trap(i32 {b})\n{}  ret void\n}}\n\n\
             define private void @h{one}(ptr %p) #0 {{\nentry:\n  call void @h{two}(ptr %p)\n  ret void\n}}\n\n\
             define private void @h{two}(ptr %p) #0 {{\nentry:\n{}  ret void\n}}\n\n\
             attributes #0 = {{ uwtable }}\n",
            long(100),
            long(100),
            long(100),
        );
        let locs = (0..=two).map(|i| format!("src/x.agl:{i}:1")).collect();
        (text, locs)
    }

    fn unit_with<'u>(units: &'u [String], def: &str) -> &'u str {
        let mut with = units.iter().filter(|u| u.contains(def));
        let one = with.next().expect("a unit has it");
        assert!(with.next().is_none(), "two units have {def}");
        one
    }

    #[test]
    fn each_function_is_defined_once_and_a_short_one_given_to_its_callers() {
        let (text, locs) = module("", "", 0);
        let units = split(&text, &locs);
        // What the runtime reads, `app`, `app.b`, and the shared helpers.
        assert_eq!(units.len(), 4);
        let of = |def: &str| units.iter().map(|u| u.matches(def).count()).sum::<usize>();
        assert_eq!(of("\ndefine hidden "), 4);
        // `@h0` in `app` and `app.b`; the others are long.
        assert_eq!(of("\ndefine available_externally hidden void "), 2);
        assert_eq!(of("\n@agl_locs = "), 1);
        let main = unit_with(&units, "define i32 @agl_program_main()");
        assert!(main.contains("@agl_std_env = hidden global { i64, ptr } { i64 1, ptr null }"));
    }

    #[test]
    fn an_edit_changes_the_units_that_hold_it() {
        let (text, locs) = module("", "", 0);
        let before = split(&text, &locs);
        let same = |after: &[String]| after.iter().filter(|u| before.contains(u)).count();
        // Every id moves, as when functions are added before these.
        let (text, locs) = module("", "", 5);
        assert_eq!(same(&split(&text, &locs)), 3, "all but the locations");
        // A new call site in `app.one`.
        let (text, locs) = module("", "  call void @agl_trap(i32 \u{1}0\u{2})\n", 5);
        assert_eq!(
            same(&split(&text, &locs)),
            2,
            "all but `app` and the locations"
        );
        // A new function of another module.
        let new = "; app.c.new\ndefine void @f90() #0 {\nentry:\n  ret void\n}\n\n";
        let (text, locs) = module(new, "", 5);
        let after = split(&text, &locs);
        assert_eq!((after.len(), same(&after)), (5, 3));
    }

    /// A chain of short functions, each in a module of its own: a unit gets
    /// the next to inline, and no more of the chain.
    #[test]
    fn a_unit_inlines_what_it_calls_and_not_what_that_calls() {
        let f = |i: usize| {
            let next = i + 1;
            format!(
                "; app.m{i}.f\ndefine void @f{i}() #0 {{\nentry:\n  call void @f{next}()\n  ret void\n}}\n\n"
            )
        };
        let units = split(&(0..20).map(f).collect::<String>(), &[]);
        assert_eq!(units.len(), 20);
        for u in &units {
            assert!(
                u.matches("\ndefine available_externally").count() <= 1,
                "{u}"
            );
            assert!(u.matches("\ndeclare hidden").count() <= 1, "{u}");
        }
    }

    #[test]
    fn functions_with_one_name_and_text_stay_apart() {
        let f =
            |i: usize| format!("; app.f\ndefine void @f{i}() #0 {{\nentry:\n  ret void\n}}\n\n");
        let units = split(&(f(1) + &f(2)), &[]);
        assert_eq!(units.len(), 1);
        let defined: BTreeSet<&str> = units[0]
            .lines()
            .filter(|l| l.starts_with("define"))
            .collect();
        assert_eq!(defined.len(), 2);
    }

    #[test]
    fn each_unit_has_numbers_of_its_own_for_its_locations() {
        let (text, locs) = module("", "", 0);
        let units = split(&text, &locs);
        let table = unit_with(&units, "@agl_locs = ");
        let entries = table.split("@agl_locs = ").nth(1).expect("the table");
        let entries: Vec<&str> = entries
            .split_once('[')
            .expect("its size")
            .1
            .split_once('[')
            .expect("its items")
            .1
            .trim_end()
            .trim_end_matches(']')
            .split(", ")
            .collect();
        assert_eq!(entries.len(), 4 * LEAST_SITES);
        let unit = units
            .iter()
            .find(|u| u.contains("%a0, i32 %a1) #0 personality"));
        let at = (unit.expect("the unit").split("@agl_trap(i32 ").nth(1))
            .and_then(|r| r.split(')').next());
        let at: usize = at.expect("a site").parse().expect("a number");
        let name = entries[at].strip_prefix("ptr ").expect("a location");
        let text = "private unnamed_addr constant [14 x i8] c\"src/x.agl:1:1\\00\"";
        assert!(table.contains(&format!("{name} = {text}")));
    }
}
