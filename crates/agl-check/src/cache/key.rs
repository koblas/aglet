//! What a kept result is found by (design 927): digests of text, and the
//! digest of everything outside the ordinary bodies that the type pass
//! reads; and [`Places`], which names a declaration by what a body edit
//! does not move.

use crate::Unit;
use crate::syntax::Ast;
use crate::types::Env;
use agl_syntax::{Span, SyntaxKind};
use std::collections::HashSet;
use std::hash::{DefaultHasher, Hasher};

/// A 128-bit digest, of two hashes that each start from their own prefix.
/// `DefaultHasher` is the same function in every run of one build, and the
/// build id keeps other builds' digests out.
pub(super) struct Digest([DefaultHasher; 2]);

impl Digest {
    /// A digest for one `purpose`, so no two kinds of key meet.
    pub(super) fn new(purpose: u8) -> Self {
        let mut d = Digest([DefaultHasher::new(), DefaultHasher::new()]);
        for (h, prefix) in d.0.iter_mut().zip([0x5au8, 0xc3]) {
            h.write(&[prefix, purpose]);
        }
        d
    }

    pub(super) fn num(&mut self, n: u64) {
        for h in &mut self.0 {
            h.write_u64(n);
        }
    }

    /// Adds `bytes` and their count, so two runs of bytes never read as
    /// two others.
    pub(super) fn bytes(&mut self, bytes: &[u8]) {
        for h in &mut self.0 {
            h.write_u64(bytes.len() as u64);
            h.write(bytes);
        }
    }

    pub(super) fn finish(&self) -> u128 {
        let [a, b] = &self.0;
        (u128::from(a.finish()) << 64) | u128::from(b.finish())
    }
}

/// The purposes a [`Digest`] serves.
pub(super) const TEXT: u8 = 0;
pub(super) const CHECKSUM: u8 = 1;
const HEADER: u8 = 2;
const TYPES: u8 = 3;

/// The digest of a file's text.
pub(super) fn text(text: &str) -> u128 {
    let mut d = Digest::new(TEXT);
    d.bytes(text.as_bytes());
    d.finish()
}

/// The key of the type pass's result for unit `unit`, of text `text`, in a
/// program whose [`header`] is `header`.
pub(super) fn types(header: u128, unit: usize, text: u128) -> u128 {
    let mut d = Digest::new(TYPES);
    d.bytes(&header.to_le_bytes());
    d.num(unit as u64);
    d.bytes(&text.to_le_bytes());
    d.finish()
}

/// One unit's ordinary function bodies: the `Block` of each `FnDecl` that
/// is not `@deprecated`. No other file's type pass reads inside one.
struct Bodies<'a> {
    ast: Ast<'a>,
    /// Each body's nodes, first to past the last, and how many body nodes
    /// come before it. Nodes are numbered in preorder, so a body is one
    /// run of numbers and the runs are in source order.
    runs: Vec<(u32, u32, u32)>,
    spans: Vec<Span>,
}

impl<'a> Bodies<'a> {
    fn of(ast: Ast<'a>) -> Self {
        let mut b = Bodies {
            ast,
            runs: Vec::new(),
            spans: Vec::new(),
        };
        let mut removed = 0;
        let end = u32::try_from(ast.tree().len()).unwrap_or(u32::MAX);
        let mut open: Vec<(u32, u32)> = ast.tree().root().map(|r| (r, end)).into_iter().collect();
        while let Some((n, end)) = open.pop() {
            let kids: Vec<u32> = ast.nodes(n).collect();
            let ends = kids.iter().skip(1).copied().chain([end]);
            let kids: Vec<(u32, u32)> = kids.iter().copied().zip(ends).collect();
            match ast.kind(n) {
                Some(SyntaxKind::FnDecl) if ast.attribute(n, "deprecated").is_none() => {
                    let body = kids
                        .into_iter()
                        .find(|&(k, _)| ast.kind(k) == Some(SyntaxKind::Block));
                    if let Some((from, to)) = body {
                        b.runs.push((from, to, removed));
                        b.spans.push(ast.span(from));
                        removed += to - from;
                    }
                }
                Some(SyntaxKind::File | SyntaxKind::ImplDecl) => {
                    open.extend(kids.into_iter().rev())
                }
                _ => {}
            }
        }
        b
    }

    /// `n`'s place among the nodes outside the bodies; `None` inside one.
    fn rank(&self, n: u32) -> Option<u32> {
        self.ast.kind(n)?;
        let at = self.runs.partition_point(|&(from, ..)| from <= n);
        match at.checked_sub(1).and_then(|i| self.runs.get(i)) {
            Some(&(_, to, _)) if n < to => None,
            Some(&(from, to, before)) => Some(n - before - (to - from)),
            None => Some(n),
        }
    }

    /// The node [`Bodies::rank`] gives `rank` for.
    fn node(&self, rank: u32) -> Option<u32> {
        let at = self
            .runs
            .partition_point(|&(from, _, before)| from - before <= rank);
        let removed = match at.checked_sub(1).and_then(|i| self.runs.get(i)) {
            Some(&(from, to, before)) => before + (to - from),
            None => 0,
        };
        let n = rank.checked_add(removed)?;
        self.ast.kind(n).map(|_| n)
    }

    /// The text before, between and after the bodies.
    fn outside(&self) -> impl Iterator<Item = &'a str> {
        let src = self.ast.src;
        let starts = [0].into_iter().chain(self.spans.iter().map(|s| s.end));
        let ends = self.spans.iter().map(|s| s.start as usize);
        starts
            .zip(ends.chain([src.len()]))
            .map(move |(from, to)| src.get(from as usize..to).unwrap_or_default())
    }
}

/// The program's declarations by unit and place among the unit's nodes
/// outside ordinary bodies: equal [`header`]s mean equal places, whatever
/// the bodies between them hold.
pub(crate) struct Places<'a> {
    units: Vec<Option<Bodies<'a>>>,
}

impl<'a> Places<'a> {
    pub(super) fn new(units: &'a [Unit]) -> Self {
        Places {
            units: units.iter().map(|u| u.ast().map(Bodies::of)).collect(),
        }
    }

    /// How many units the program has: a greater unit number is one of the
    /// std and prelude signatures', not a file's.
    pub(super) fn len(&self) -> usize {
        self.units.len()
    }

    pub(super) fn rank(&self, unit: usize, node: u32) -> Option<u32> {
        self.units.get(unit)?.as_ref()?.rank(node)
    }

    pub(super) fn node(&self, unit: usize, rank: u32) -> Option<u32> {
        self.units.get(unit)?.as_ref()?.node(rank)
    }

    /// Where `node` starts in its file.
    pub(super) fn start(&self, unit: usize, node: u32) -> Option<u32> {
        Some(self.units.get(unit)?.as_ref()?.ast.span(node).start)
    }
}

/// The digest of all the type pass of a file reads beside that file's own
/// text: the manifest, the packages and their handles, each file outside
/// its ordinary bodies, and what the declaration passes found. Those
/// findings are here because a body can change one: scope reports an
/// unknown name once a file, so its use in a body hides the one in a bound.
pub(super) fn header(manifest: &str, env: &Env<'_>, places: &Places<'_>) -> u128 {
    let mut d = Digest::new(HEADER);
    d.bytes(manifest.as_bytes());
    d.num(env.pkg.members.len() as u64);
    for m in &env.pkg.members {
        d.bytes(m.name.as_bytes());
        d.bytes(m.dir.as_bytes());
        let mut handles: Vec<_> = m.handles.iter().collect();
        handles.sort();
        d.num(handles.len() as u64);
        for (handle, package) in handles {
            d.bytes(handle.as_bytes());
            d.num(package.map_or(u64::MAX, |p| p as u64));
        }
    }
    d.num(env.units.len() as u64);
    for (u, bodies) in env.units.iter().zip(&places.units) {
        d.num(u.package as u64);
        d.bytes(u.file.name().as_bytes());
        d.num(u.kind() as u64);
        let Some(bodies) = bodies else {
            d.num(u64::MAX);
            continue;
        };
        d.num(bodies.runs.len() as u64);
        for part in bodies.outside() {
            if u.synthetic.is_some() {
                // An empty line stands for one of the original's, which a
                // body edit there adds and removes.
                for line in part.split('\n').filter(|l| !l.is_empty()) {
                    d.bytes(line.as_bytes());
                }
                d.num(u64::MAX);
            } else {
                d.bytes(part.as_bytes());
            }
        }
    }
    let deep_uses = env.deep_uses.borrow();
    let found: [&HashSet<(usize, u32)>; 6] = [
        &env.bad_bounds,
        &env.cyclic,
        &env.endless,
        &env.too_large,
        &deep_uses,
        &env.mismatched,
    ];
    for set in found {
        // A deep use inside a body has no rank, and its error keeps its
        // own file's result from being kept.
        let mut at: Vec<(usize, Option<u32>)> =
            set.iter().map(|&(u, n)| (u, places.rank(u, n))).collect();
        at.sort_unstable();
        d.num(at.len() as u64);
        for (unit, rank) in at {
            d.num(unit as u64);
            d.num(rank.map_or(u64::MAX, u64::from));
        }
    }
    d.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_syntax::{SourceFile, parse_file};

    const TEXT: &str = "module m\n\nfn a() -> Int {\n  1 + 2\n}\n\n@deprecated(\"b\")\nfn b() -> Int {\n  a()\n}\n\ntype T = { x: Int }\n\nimpl T {\n  fn c(self) -> Int {\n    self.x\n  }\n\n  fn d(self) -> Int {\n    2\n  }\n}\n\nlet e: Int = 3\n";

    fn bodies<R>(text: &str, f: impl FnOnce(Bodies<'_>) -> R) -> R {
        let file = SourceFile::new("m.agl", text);
        let parsed = parse_file(file.text());
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        f(Bodies::of(Ast {
            src: file.text(),
            parsed: &parsed,
        }))
    }

    #[test]
    fn the_text_outside_bodies_keeps_a_deprecated_one() {
        bodies(TEXT, |b| {
            let parts: Vec<&str> = b.outside().collect();
            assert_eq!(parts.len(), 4);
            let all = parts.concat();
            assert!(!all.contains("1 + 2") && !all.contains("self.x"), "{all}");
            assert!(all.contains("a()\n}") && all.contains("let e: Int = 3"));
        });
    }

    #[test]
    fn a_node_outside_the_bodies_and_its_rank_name_each_other() {
        let ranked = |text: &str| {
            bodies(text, |b| {
                let mut kinds = Vec::new();
                for n in 0..b.ast.tree().len() as u32 {
                    let Some(rank) = b.rank(n) else {
                        assert!(b.runs.iter().any(|&(from, to, _)| from <= n && n < to));
                        continue;
                    };
                    assert_eq!(rank as usize, kinds.len(), "ranks count up");
                    assert_eq!(b.node(rank), Some(n));
                    kinds.push(b.ast.kind(n));
                }
                assert_eq!(b.node(kinds.len() as u32), None, "no such rank");
                kinds
            })
        };
        let grown = TEXT.replace("  1 + 2\n", "  let k = 1 + 2 * 3\n  return k\n");
        assert_eq!(ranked(TEXT), ranked(&grown));
    }
}
