//! Splits the backend's one textual module into units that compile alone.
//!
//! `agl_llvm::emit` writes one module in which most symbols are private.
//! Here every function and every mutable global becomes a hidden symbol
//! owned by one unit; every other unit that names it declares it. Private
//! constants are copied into each unit that uses them. A unit of the base
//! build defines its symbols weak, so a later patch unit that defines the
//! changed functions strong replaces them in the link, old callers included.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

/// One top-level symbol of the module.
struct Sym<'a> {
    name: &'a str,
    text: &'a str,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Func,
    /// A global some unit owns: mutable, or read by the runtime by name.
    Owned,
    /// A private constant, copied where used.
    Copied,
    /// A declaration of a runtime or intrinsic symbol.
    Extern,
}

pub struct Module<'a> {
    /// Types and attribute groups, in every unit.
    common: String,
    syms: Vec<Sym<'a>>,
    by_name: HashMap<&'a str, usize>,
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'$'
}

/// Each `@name` in `text`. A string constant that holds an `@` gives a
/// name nothing defines, or an extra declaration: both are harmless.
fn refs(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices('@').map(move |(i, _)| {
        let rest = &text[i + 1..];
        let n = rest.bytes().position(|b| !is_name(b)).unwrap_or(rest.len());
        &rest[..n]
    })
}

impl<'a> Module<'a> {
    pub fn parse(ll: &'a str) -> Module<'a> {
        let mut m = Module {
            common: String::new(),
            syms: Vec::new(),
            by_name: HashMap::new(),
        };
        let mut at = 0;
        while at < ll.len() {
            let end = ll[at..].find('\n').map_or(ll.len(), |n| at + n + 1);
            let line = &ll[at..end];
            let (stop, kind) = if line.starts_with("define ") {
                let close = ll[at..].find("\n}\n").map_or(ll.len(), |n| at + n + 3);
                (close, Some(Kind::Func))
            } else if line.starts_with("declare ")
                || line.contains(" = external ") && line.starts_with('@')
            {
                (end, Some(Kind::Extern))
            } else if line.starts_with('@') {
                let copied = line.contains(" = private ") && line.contains(" constant ");
                (end, Some(if copied { Kind::Copied } else { Kind::Owned }))
            } else {
                (end, None)
            };
            let text = &ll[at..stop];
            match kind {
                Some(kind) => {
                    if let Some(name) = refs(line).next() {
                        m.by_name.insert(name, m.syms.len());
                        m.syms.push(Sym { name, text, kind });
                    }
                }
                None => m.common.push_str(text),
            }
            at = stop;
        }
        m
    }

    /// The length of `@agl_locs`.
    pub fn locs(&self) -> usize {
        let line = self
            .by_name
            .get("agl_locs")
            .map_or("", |&i| self.syms[i].text);
        line.split_once('[')
            .and_then(|(_, r)| r.split(' ').next()?.parse().ok())
            .unwrap_or(0)
    }

    /// A hash of each owned symbol: its text and the constants it uses, so
    /// a constant renumbered but unchanged elsewhere is not missed.
    pub fn hashes(&self) -> BTreeMap<&'a str, u64> {
        let owned = |s: &&Sym| matches!(s.kind, Kind::Func | Kind::Owned);
        self.syms
            .iter()
            .filter(owned)
            .map(|s| {
                let mut h = DefaultHasher::new();
                s.text.hash(&mut h);
                for r in refs(s.text) {
                    if let Some(c) = self.by_name.get(r).map(|&i| &self.syms[i])
                        && c.kind == Kind::Copied
                    {
                        c.text.hash(&mut h);
                    }
                }
                (s.name, h.finish())
            })
            .collect()
    }

    /// The owned symbols dealt into at most `n` units of about equal text.
    pub fn deal(&self, n: usize) -> Vec<Vec<&'a str>> {
        let owned: Vec<&Sym> = self
            .syms
            .iter()
            .filter(|s| matches!(s.kind, Kind::Func | Kind::Owned))
            .collect();
        let total: usize = owned.iter().map(|s| s.text.len()).sum();
        let each = total / n.max(1) + 1;
        let mut units = vec![Vec::new()];
        let mut size = 0;
        for s in owned {
            if size > each {
                units.push(Vec::new());
                size = 0;
            }
            size += s.text.len();
            if let Some(u) = units.last_mut() {
                u.push(s.name);
            }
        }
        units
    }

    /// The text of a unit that defines `names`, weak or strong.
    pub fn unit(&self, names: &[&str], weak: bool) -> String {
        let link = if weak { "weak hidden" } else { "hidden" };
        let mine: HashSet<&str> = names.iter().copied().collect();
        let mut seen: HashSet<&str> = HashSet::new();
        let mut out = self.common.clone();
        for name in names {
            let Some(&i) = self.by_name.get(name) else {
                continue;
            };
            let s = &self.syms[i];
            for r in refs(s.text) {
                if mine.contains(r) || !seen.insert(r) {
                    continue;
                }
                let Some(d) = self.by_name.get(r).map(|&i| &self.syms[i]) else {
                    continue;
                };
                match d.kind {
                    Kind::Func => out.push_str(&format!("declare hidden void @{r}()\n")),
                    Kind::Owned => out.push_str(&format!("@{r} = external hidden global i8\n")),
                    Kind::Copied | Kind::Extern => out.push_str(d.text),
                }
            }
            let (head, body) = match s.kind {
                Kind::Func => ("define ".len(), &s.text["define ".len()..]),
                _ => {
                    let eq = s.text.find(" = ").map_or(0, |n| n + 3);
                    (eq, &s.text[eq..])
                }
            };
            let body = body
                .strip_prefix("private ")
                .or_else(|| body.strip_prefix("internal "))
                .unwrap_or(body);
            out.push_str(&s.text[..head]);
            out.push_str(link);
            out.push(' ');
            out.push_str(body);
        }
        out
    }
}
