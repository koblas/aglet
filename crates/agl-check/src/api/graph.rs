//! The derived `traps` and `foreign` lines of `api.agli` (spec sections 3
//! and 14; design 026): what each package function can raise or reach,
//! in itself or in anything it reaches.
//!
//! The answer over-approximates. A function reaches every package function
//! its body names or calls; a call that dispatches through an interface
//! reaches that method of every package impl; an operator, an `f` literal
//! placeholder, or a call's bound reaches the impl of that interface for
//! the types it is given, or, on a type parameter or an undecided type,
//! every package impl of it (design 069). A function that owns a foreign
//! resource may abandon it, which runs its C symbol. The std adds no trap of its
//! own but where its signature has a contract. Every `requires` and
//! `ensures` is taken to trap, though a call may drop a `requires` it
//! proves (design 436; precision is #458). A dependency is
//! not checked here, so using one, or dispatching on a value that may be of
//! a dependency's type (a type parameter or an untyped value), can raise
//! anything, and reaches foreign code when the manifest grants any
//! package but the root. A constant is a node too: a function
//! that names it reaches what its initializer names.

use crate::Unit;
use crate::types::{Def, Env, Reach};
use agl_syntax::{Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// A function or constant: its unit and its `FnDecl`, `ForeignDecl` or
/// `ConstDecl` node.
pub(crate) type FnId = (usize, u32);

/// One node stands for every function taken as a value and every function
/// holding a lambda: what a call through a function value may run.
const VALUE_HUB: FnId = (usize::MAX, 1);

/// The trap kinds a function can raise (spec section 9), as listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) assertion: bool,
    pub(crate) contract: bool,
    pub(crate) todo: bool,
    pub(crate) foreign: bool,
}

impl Facts {
    fn join(&mut self, o: &Facts) -> bool {
        let before = *self;
        self.assertion |= o.assertion;
        self.contract |= o.contract;
        self.todo |= o.todo;
        self.foreign |= o.foreign;
        *self != before
    }

    /// The `traps` line's kinds, sorted.
    pub(crate) fn traps(&self) -> Vec<&'static str> {
        [
            (self.assertion, "Assertion"),
            (self.contract, "Contract"),
            (self.todo, "Todo"),
        ]
        .into_iter()
        .filter_map(|(on, k)| on.then_some(k))
        .collect()
    }
}

/// The solved facts of every package function.
#[derive(Default)]
pub(crate) struct Graph {
    pub(crate) facts: HashMap<FnId, Facts>,
}

impl Graph {
    pub(crate) fn of(&self, f: FnId) -> Facts {
        self.facts.get(&f).copied().unwrap_or_default()
    }
}

/// Builds and solves the graph. `reach[u]` is what the type pass recorded
/// for unit `u`.
/// `deps` says whether the package has dependencies, and
/// `dep_foreign` whether `[grants] foreign` names any package but the
/// root: a dependency may reach a granted package through manifests this
/// package cannot see, so any use of one may run foreign code.
pub(crate) fn build(
    env: &Env<'_>,
    units: &[Unit],
    reach: &[Vec<(Span, Reach)>],
    deps: bool,
    dep_foreign: bool,
) -> Graph {
    // What running unchecked dependency code may do.
    let dependency = Facts {
        assertion: true,
        contract: true,
        todo: true,
        foreign: dep_foreign,
    };
    let mut own: HashMap<FnId, Facts> = HashMap::new();
    // The functions owning a value that may be a foreign resource.
    let mut maybe: Vec<FnId> = Vec::new();
    let mut edges: HashMap<FnId, HashSet<FnId>> = HashMap::new();
    let mut taken: HashSet<FnId> = HashSet::new();
    // One node per interface stands for every package impl of it that
    // dispatch on an unknown type can run, so each site adds one edge,
    // not one per impl.
    let mut hubs: Vec<Def> = Vec::new();
    // A value that may be a foreign resource is one only if the package
    // declares a foreign resource type, or a dependency may.
    let mut maybe_foreign = dep_foreign;
    for (u, unit) in units.iter().enumerate() {
        let Some(ast) = unit.ast() else { continue };
        let empty = Vec::new();
        let sites = reach.get(u).unwrap_or(&empty);
        // Every function of the file with its span, and its own facts.
        let mut fns: Vec<(Span, FnId)> = Vec::new();
        let mut current: Option<(u32, FnId)> = None;
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else {
                if let WalkEvent::Leave(n) = ev
                    && current.is_some_and(|(c, _)| c == n)
                {
                    current = None;
                }
                continue;
            };
            let kind = ast.kind(n);
            if matches!(
                kind,
                Some(SyntaxKind::FnDecl | SyntaxKind::ForeignDecl | SyntaxKind::ConstDecl)
            ) && current.is_none()
            {
                let id = (u, n);
                fns.push((ast.span(n), id));
                current = Some((n, id));
                let facts = own.entry(id).or_default();
                facts.foreign |= kind == Some(SyntaxKind::ForeignDecl);
                maybe_foreign |=
                    kind == Some(SyntaxKind::ForeignDecl) && ast.has_keyword(n, Keyword::Resource);
                continue;
            }
            let Some((_, id)) = current else { continue };
            let facts = own.entry(id).or_default();
            match kind {
                Some(SyntaxKind::AssertStmt) => facts.assertion = true,
                Some(SyntaxKind::TodoExpr) => facts.todo = true,
                // A lambda's body counts for its holder, which a call
                // through the lambda's value may therefore run.
                Some(SyntaxKind::Lambda) => {
                    taken.insert(id);
                }
                Some(SyntaxKind::Clause)
                    if ast.has_keyword(n, Keyword::Requires)
                        || ast.has_keyword(n, Keyword::Ensures) =>
                {
                    facts.contract = true;
                }
                _ => {}
            }
        }
        fns.sort_by_key(|(s, _)| s.start);
        for (span, r) in sites {
            let Some(from) = holder(&fns, *span) else {
                continue;
            };
            let to: Vec<FnId> = match r {
                Reach::Item(it) => vec![(it.unit, it.node)],
                Reach::Method(iface, m) => methods_of(env, iface, m),
                Reach::Dependency => {
                    own.entry(from).or_default().join(&dependency);
                    continue;
                }
                Reach::Dispatch(it) => vec![(it.unit, it.node)],
                Reach::Hub(iface) => {
                    let i = match hubs.iter().position(|h| h == iface) {
                        Some(i) => i,
                        None => {
                            hubs.push(iface.clone());
                            hubs.len() - 1
                        }
                    };
                    vec![hub(i)]
                }
                Reach::Foreign => {
                    own.entry(from).or_default().foreign = true;
                    continue;
                }
                Reach::MaybeForeign => {
                    maybe.push(from);
                    continue;
                }
                Reach::Taken(it) => {
                    // Naming a function as a value also reaches it: the
                    // holder may call it through the value.
                    taken.insert((it.unit, it.node));
                    vec![(it.unit, it.node)]
                }
                Reach::ValueCall => vec![VALUE_HUB],
                Reach::TakenDependency => {
                    own.entry(VALUE_HUB).or_default().join(&dependency);
                    continue;
                }
                Reach::Open => {
                    if deps {
                        own.entry(from).or_default().join(&dependency);
                    }
                    continue;
                }
                Reach::StdContract => {
                    own.entry(from).or_default().contract = true;
                    continue;
                }
                // `R.of` and a decode run no package code; an instance's
                // call is its `Item` site.
                Reach::Refine { .. }
                | Reach::DecodeParam(_)
                | Reach::Instance { .. }
                | Reach::BoundDispatch { .. } => continue,
            };
            edges.entry(from).or_default().extend(to);
        }
    }
    edges.entry(VALUE_HUB).or_default().extend(taken);
    for (i, iface) in hubs.iter().enumerate() {
        let targets: Vec<FnId> = env
            .live_impls()
            .filter(|e| e.iface.as_ref() == Some(iface))
            .flat_map(|e| e.methods.values())
            .map(|it| (it.unit, it.node))
            .collect();
        edges.entry(hub(i)).or_default().extend(targets);
    }
    if maybe_foreign {
        for f in maybe {
            own.entry(f).or_default().foreign = true;
        }
    }
    solve(own, &edges)
}

/// The hub node of the `i`th interface dispatch reached on an unknown type.
fn hub(i: usize) -> FnId {
    (usize::MAX - 1, u32::try_from(i).unwrap_or(u32::MAX))
}

/// The function whose span holds `span`, from `fns` sorted by start.
/// Functions do not nest.
fn holder(fns: &[(Span, FnId)], span: Span) -> Option<FnId> {
    let i = fns.partition_point(|(s, _)| s.start <= span.start);
    let (s, id) = fns.get(i.checked_sub(1)?)?;
    (span.end <= s.end).then_some(*id)
}

/// Method `member` of every package impl of `iface`.
pub(crate) fn methods_of(env: &Env<'_>, iface: &Def, member: &str) -> Vec<FnId> {
    env.live_impls()
        .filter(|e| e.iface.as_ref() == Some(iface))
        .filter_map(|e| e.methods.get(member))
        .map(|it| (it.unit, it.node))
        .collect()
}

/// Propagates facts from callees to callers until nothing changes.
fn solve(mut facts: HashMap<FnId, Facts>, edges: &HashMap<FnId, HashSet<FnId>>) -> Graph {
    let mut callers: HashMap<FnId, Vec<FnId>> = HashMap::new();
    for (from, tos) in edges {
        for to in tos {
            callers.entry(*to).or_default().push(*from);
        }
    }
    let mut work: Vec<FnId> = facts.keys().copied().collect();
    while let Some(f) = work.pop() {
        let mine = facts.get(&f).copied().unwrap_or_default();
        for &c in callers.get(&f).map(Vec::as_slice).unwrap_or_default() {
            if facts.entry(c).or_default().join(&mine) {
                work.push(c);
            }
        }
    }
    Graph { facts }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve_reaches_a_fixpoint_through_cycles() {
        let (a, b, c) = ((0, 1), (0, 2), (0, 3));
        let mut own = HashMap::new();
        own.insert(a, Facts::default());
        own.insert(b, Facts::default());
        own.insert(
            c,
            Facts {
                todo: true,
                ..Facts::default()
            },
        );
        let mut edges: HashMap<FnId, HashSet<FnId>> = HashMap::new();
        edges.entry(a).or_default().insert(b);
        edges.entry(b).or_default().insert(a);
        edges.entry(b).or_default().insert(c);
        let g = solve(own, &edges);
        assert!(g.of(a).todo && g.of(b).todo && g.of(c).todo);
        assert!(!g.of(a).assertion);
    }

    #[test]
    fn a_long_chain_solves_without_recursion() {
        let n = 20_000u32;
        let mut own = HashMap::new();
        let mut edges: HashMap<FnId, HashSet<FnId>> = HashMap::new();
        for i in 0..n {
            own.insert((0, i), Facts::default());
            edges.entry((0, i)).or_default().insert((0, i + 1));
        }
        own.insert(
            (0, n),
            Facts {
                assertion: true,
                ..Facts::default()
            },
        );
        assert!(solve(own, &edges).of((0, 0)).assertion);
    }
}
