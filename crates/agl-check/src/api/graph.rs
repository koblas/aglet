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
//! own but where its signature has a contract. Every `ensures`
//! is taken to trap but one the interval rules prove (design 1092); a
//! function's `requires` traps in it, and in a caller whose
//! call does not prove every clause (designs 436, 458). A dependency is
//! not checked here, so using one, or dispatching on a value that may be of
//! a dependency's type (a type parameter or an untyped value), can raise
//! anything, and reaches foreign code when the manifest grants any
//! package but the root. A constant is a node too: a function
//! that names it reaches what its initializer names. So is a record type
//! with an invariant (design 937): a site that does not prove its clause can
//! raise `Contract` and what the clause can; a decode, the latter. A decode
//! of a type parameter reaches every such clause. A function marked
//! `@notrap` raises nothing, by its own check (design 938), unless it uses
//! code that check could not see, or calls one that does.

use crate::Unit;
use crate::types::invariant::clause_of;
use crate::types::{self, Def, Env, How, Reach};
use agl_syntax::{Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// A function, a constant or a record type with an invariant: its unit and
/// its `FnDecl`, `ForeignDecl`, `ConstDecl` or `TypeDecl` node.
pub(crate) type FnId = (usize, u32);

/// One node stands for every function taken as a value and every function
/// holding a lambda: what a call through a function value may run.
const VALUE_HUB: FnId = (usize::MAX, 1);

/// One node stands for the clause of every record type with an invariant:
/// what a decode of a type parameter may run.
const DECODE_HUB: FnId = (usize::MAX, 2);

/// The trap kinds a function can raise (spec section 9), as listed.
/// `contract` is an `ensures` not proved, a std contract, or what callees pass on;
/// `requires`, that the function's own signature has a `requires`
/// clause, which a caller gets only where its call does not prove it
/// ([`solve`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) assertion: bool,
    pub(crate) contract: bool,
    pub(crate) requires: bool,
    pub(crate) todo: bool,
    pub(crate) foreign: bool,
}

/// Each function's callees.
type Edges = HashMap<FnId, HashSet<FnId>>;

impl Facts {
    /// Joins what a callee passes on; never `requires`, which is the
    /// function's own.
    fn join(&mut self, o: &Facts) -> bool {
        let before = *self;
        self.assertion |= o.assertion;
        self.contract |= o.contract;
        self.todo |= o.todo;
        self.foreign |= o.foreign;
        *self != before
    }

    /// What a `@notrap` function keeps of these (NT-8).
    fn foreign_only(self) -> Facts {
        Facts {
            foreign: self.foreign,
            ..Facts::default()
        }
    }

    /// The `traps` line's kinds, sorted.
    pub(crate) fn traps(&self) -> Vec<&'static str> {
        [
            (self.assertion, "Assertion"),
            (self.contract || self.requires, "Contract"),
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
    types: &[types::Facts],
    deps: bool,
    dep_foreign: bool,
) -> Graph {
    // What running unchecked dependency code may do.
    let dependency = Facts {
        assertion: true,
        contract: true,
        requires: false,
        todo: true,
        foreign: dep_foreign,
    };
    let mut own: HashMap<FnId, Facts> = HashMap::new();
    // The functions owning a value that may be a foreign resource.
    let mut maybe: Vec<FnId> = Vec::new();
    let mut edges: Edges = HashMap::new();
    // Calls that prove every `requires` clause of their callee.
    let mut proved: Edges = HashMap::new();
    let mut taken: HashSet<FnId> = HashSet::new();
    // The record types with an invariant.
    let mut clauses: Vec<FnId> = Vec::new();
    // The functions marked `@notrap`: the check accepted each, so none can
    // raise what the edges over-approximate (NT-8). `unsure` are those it
    // could not judge whole: a dependency they use is not loaded here.
    let unsure: Vec<FnId> = (types.iter().enumerate())
        .flat_map(|(u, f)| f.notrap.iter().map(move |x| (u, x.f)))
        .collect();
    let mut notrap: HashSet<FnId> = HashSet::new();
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
                if kind == Some(SyntaxKind::FnDecl) && ast.attribute(n, "notrap").is_some() {
                    notrap.insert(id);
                }
                let facts = own.entry(id).or_default();
                facts.foreign |= kind == Some(SyntaxKind::ForeignDecl);
                maybe_foreign |=
                    kind == Some(SyntaxKind::ForeignDecl) && ast.has_keyword(n, Keyword::Resource);
                continue;
            }
            // Its clause raises `Contract` as a `requires` does: at a site
            // that does not prove it, and not in a decode.
            if current.is_none() && clause_of(&ast, n).is_some() {
                let id = (u, n);
                fns.push((ast.span(n), id));
                current = Some((n, id));
                clauses.push(id);
                own.entry(id).or_default().requires = true;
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
                Some(SyntaxKind::Clause) if ast.has_keyword(n, Keyword::Requires) => {
                    facts.requires = true;
                }
                Some(SyntaxKind::Clause)
                    if ast.has_keyword(n, Keyword::Ensures)
                        && clauses.last() != Some(&id)
                        && !types.get(u).is_some_and(|f| f.ensures_proved.contains(&n)) =>
                {
                    facts.contract = true;
                }
                _ => {}
            }
        }
        fns.sort_by_key(|(s, _)| s.start);
        // The calls that prove every `requires` of their callee, by the
        // callee's span and function, `None` for a std one.
        let proved_at: HashSet<((u32, u32), Option<FnId>)> = sites
            .iter()
            .filter_map(|(s, r)| match r {
                Reach::Proved(it) => Some(((s.start, s.end), it.map(|it| (it.unit, it.node)))),
                _ => None,
            })
            .collect();
        for (span, r) in sites {
            let Some(from) = holder(&fns, *span) else {
                continue;
            };
            let at = (span.start, span.end);
            let to: Vec<FnId> = match r {
                Reach::Item(it) if proved_at.contains(&(at, Some((it.unit, it.node)))) => {
                    proved.entry(from).or_default().insert((it.unit, it.node));
                    continue;
                }
                Reach::Item(it) => vec![(it.unit, it.node)],
                Reach::Method { iface, member, .. } => methods_of(env, iface, member),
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
                Reach::ValueCall | Reach::EscapeCall { .. } => vec![VALUE_HUB],
                Reach::TakenDependency => {
                    own.entry(VALUE_HUB).or_default().join(&dependency);
                    continue;
                }
                Reach::Record {
                    unit,
                    decl,
                    how: How::Decoded,
                } => {
                    proved.entry(from).or_default().insert((*unit, *decl));
                    continue;
                }
                Reach::Record { unit, decl, how } => {
                    if *how == How::Taken {
                        taken.insert((*unit, *decl));
                    }
                    vec![(*unit, *decl)]
                }
                // Each instance decodes its own type argument: any type of
                // the package, or of a dependency.
                Reach::DecodeParam(_) => {
                    if deps {
                        own.entry(from).or_default().join(&dependency);
                    }
                    vec![DECODE_HUB]
                }
                Reach::Open => {
                    if deps {
                        own.entry(from).or_default().join(&dependency);
                    }
                    continue;
                }
                Reach::StdContract => {
                    if !proved_at.contains(&(at, None)) {
                        own.entry(from).or_default().contract = true;
                    }
                    continue;
                }
                // `R.of` runs no package code; an instance's
                // call is its `Item` site, and a proof qualifies one.
                // The escaped set is the constant pass's (decision TL-11p).
                Reach::Escaped { .. }
                | Reach::EscapedAll { .. }
                | Reach::Refine { .. }
                | Reach::Instance { .. }
                | Reach::BoundDispatch { .. }
                | Reach::Proved(_) => continue,
            };
            edges.entry(from).or_default().extend(to);
        }
    }
    edges.entry(VALUE_HUB).or_default().extend(taken);
    proved.entry(DECODE_HUB).or_default().extend(clauses);
    for (i, iface) in hubs.iter().enumerate() {
        let targets: Vec<FnId> = env
            .live_impls()
            .filter(|e| e.iface.as_ref() == Some(iface))
            .flat_map(|e| env.items_of(e))
            .map(|it| (it.unit, it.node))
            .collect();
        edges.entry(hub(i)).or_default().extend(targets);
    }
    if maybe_foreign {
        for f in maybe {
            own.entry(f).or_default().foreign = true;
        }
    }
    solve(own, &edges, &proved, sure(notrap, unsure, &edges))
}

/// The functions of `notrap` but those in `unsure` and those that reach one
/// through marked functions alone; any other callee's facts are its own.
fn sure(mut notrap: HashSet<FnId>, unsure: Vec<FnId>, edges: &Edges) -> HashSet<FnId> {
    let mut callers: HashMap<FnId, Vec<FnId>> = HashMap::new();
    if !unsure.is_empty() {
        for (from, tos) in edges {
            for to in tos {
                callers.entry(*to).or_default().push(*from);
            }
        }
    }
    let mut work = unsure;
    while let Some(f) = work.pop() {
        if notrap.remove(&f) {
            work.extend(callers.get(&f).into_iter().flatten());
        }
    }
    notrap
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

/// The package function that serves `member` of `iface`, for each `impl`.
pub(crate) fn methods_of(env: &Env<'_>, iface: &Def, member: &str) -> Vec<FnId> {
    env.live_impls()
        .filter(|e| e.iface.as_ref() == Some(iface))
        .filter_map(|e| env.serving(e, &e.target, member)?.item())
        .map(|it| (it.unit, it.node))
        .collect()
}

/// Propagates facts from callees to callers until nothing changes. A
/// callee's own `requires` reaches a caller as `Contract` through an
/// ordinary edge, not through one in `proved` alone: any ordinary edge
/// wins (decision API-6). A function in `notrap` raises nothing, whatever
/// it reaches: only `foreign` is its own or joins.
fn solve(
    mut facts: HashMap<FnId, Facts>,
    edges: &Edges,
    proved: &Edges,
    notrap: HashSet<FnId>,
) -> Graph {
    for f in &notrap {
        if let Some(own) = facts.get_mut(f) {
            *own = own.foreign_only();
        }
    }
    let mut callers: HashMap<FnId, Vec<(FnId, bool)>> = HashMap::new();
    for (from, tos) in edges {
        for to in tos {
            callers.entry(*to).or_default().push((*from, false));
        }
    }
    for (from, tos) in proved {
        for to in tos {
            callers.entry(*to).or_default().push((*from, true));
        }
    }
    let mut work: Vec<FnId> = facts.keys().copied().collect();
    while let Some(f) = work.pop() {
        let mine = facts.get(&f).copied().unwrap_or_default();
        for &(c, proved) in callers.get(&f).map(Vec::as_slice).unwrap_or_default() {
            let passed = if notrap.contains(&c) {
                mine.foreign_only()
            } else {
                Facts {
                    contract: mine.contract || (mine.requires && !proved),
                    ..mine
                }
            };
            if facts.entry(c).or_default().join(&passed) {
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
        let g = solve(own, &edges, &HashMap::new(), HashSet::new());
        assert!(g.of(a).todo && g.of(b).todo && g.of(c).todo);
        assert!(!g.of(a).assertion);
    }

    #[test]
    fn a_proved_call_passes_on_no_requires_but_what_its_callee_passes_on() {
        // `a` and `b` call `r` proved, `b` also unproved; `r` calls `e`,
        // which has an `ensures`, so `r` passes that on to `a`.
        let (a, b, r, e) = ((0, 1), (0, 2), (0, 3), (0, 4));
        let mut own = HashMap::new();
        let requires = Facts {
            requires: true,
            ..Facts::default()
        };
        own.insert(r, requires);
        own.insert(a, Facts::default());
        own.insert(b, Facts::default());
        let mut edges: Edges = HashMap::new();
        let mut proved: Edges = HashMap::new();
        proved.entry(a).or_default().insert(r);
        proved.entry(b).or_default().insert(r);
        edges.entry(b).or_default().insert(r);
        let g = solve(own.clone(), &edges, &proved, HashSet::new());
        assert!(g.of(r).traps() == ["Contract"] && !g.of(r).contract);
        assert!(g.of(a).traps().is_empty());
        assert!(g.of(b).contract && !g.of(b).requires);
        own.insert(
            e,
            Facts {
                contract: true,
                ..Facts::default()
            },
        );
        edges.entry(r).or_default().insert(e);
        let g = solve(own, &edges, &proved, HashSet::new());
        assert!(g.of(a).contract);
    }

    #[test]
    fn a_notrap_function_takes_and_passes_on_only_foreign() {
        // `caller` calls `marked`, which has a `requires` of its own and
        // reaches `all`, which can do anything.
        let (caller, marked, all) = ((0, 1), (0, 2), (0, 3));
        let any = Facts {
            assertion: true,
            contract: true,
            requires: true,
            todo: true,
            foreign: true,
        };
        // `marked` gets `foreign` from `all` alone.
        let raises = Facts {
            foreign: false,
            ..any
        };
        let own = HashMap::from([(caller, Facts::default()), (marked, raises), (all, any)]);
        let edges: Edges = HashMap::from([
            (caller, HashSet::from([marked])),
            (marked, HashSet::from([all])),
        ]);
        let notrap = HashSet::from([marked]);
        let g = solve(own, &edges, &HashMap::new(), notrap);
        for f in [marked, caller] {
            assert!(g.of(f).traps().is_empty() && g.of(f).foreign);
        }
        assert_eq!(g.of(all).traps(), ["Assertion", "Contract", "Todo"]);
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
        let g = solve(own, &edges, &HashMap::new(), HashSet::new());
        assert!(g.of((0, 0)).assertion);
    }
}
