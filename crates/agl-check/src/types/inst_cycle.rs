//! E0251: a generic function whose copies never end (DOC-SPEC 6,
//! "Checked at the definition"; ruling #139, decision DI-3).
//!
//! Each set of type arguments gets its own copy, so the set of copies
//! must be finite. One graph node per type parameter of the package; for
//! each use of a generic item at node `n` that gives parameter `Q` the
//! type `A`, an edge from every parameter `P` that `A` holds to `Q`. The
//! edge grows when `A` is more than `P` itself. A growing edge inside a
//! strongly connected set of parameters is a cycle whose type arguments
//! grow on each round: one E0251 per set, at the first growing use in
//! unit and source order (decision DI-3).
//!
//! The uses are what the type pass recorded: a call or a value of a
//! generic item (`Facts::targs`), and a call through an interface, an
//! operator, an `f` placeholder or a std member's bound (`List.sort`'s
//! `T: Ord`) at a type that is not a bare parameter, through the package
//! `impl` that covers it. The clause of a generic record type is a body too
//! (design 937): each site that runs it uses it.
//!
//! A call through a bound on a bare parameter adds no edge: which impl
//! runs is not known until the parameter is, and its arguments are parts
//! of that type. Such cycles are found by [`Graph::symbolic`], which
//! follows the type a parameter is given through the graph and the impls
//! its bound calls reach (design 068, decision DI-3).

use super::consts::components;
use super::env::PRELUDE_IFACE_METHODS;
use super::infer::decode_refines;
use super::invariant::{Proof, clause_of, site_span};
use super::std_sigs::is_std_param;
use super::ty::{any_sub, subst};
use super::{Def, Env, Facts, MAX_DEPTH, ParamId, Served, Ty};
use crate::Unit;
use crate::items::Item;
use agl_syntax::{Diagnostic, Span, SyntaxKind};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// A type parameter: its unit, owner and index.
type Key = (usize, u32, usize);

/// A function or method body: its unit and `FnDecl`.
type Body = (usize, u32);

/// Where a use sits and what it runs: the body it is in, and the method
/// whose copy it asks for when it gives an `impl`'s parameter a type. An
/// `impl`'s parameter is shared by its methods, but a copy of one method
/// runs only that method's uses (design 068).
#[derive(Clone, Copy, Default)]
struct Ctx {
    body: Option<Body>,
    into: Option<Body>,
}

/// Where a use is reported, and its context.
#[derive(Clone, Copy)]
struct Site {
    unit: usize,
    at: Span,
    ctx: Ctx,
}

/// A call through a bound on a bare parameter.
struct BoundCall {
    iface: Def,
    member: String,
    body: Option<Body>,
}

/// One use that gives a type parameter a type.
struct Edge {
    to: usize,
    grows: bool,
    /// The type given, with the parameter it comes from free.
    ty: Ty,
    unit: usize,
    at: Span,
    /// The type given, as the message shows it.
    given: String,
    /// The parameter it is given for.
    param: String,
    ctx: Ctx,
}

#[derive(Default)]
struct Graph {
    ids: HashMap<Key, usize>,
    keys: Vec<Key>,
    edges: Vec<Vec<Edge>>,
    /// Each node's calls through a bound on it, bare.
    bound: Vec<Vec<BoundCall>>,
}

impl Graph {
    fn node(&mut self, k: Key) -> usize {
        let n = self.ids.len();
        let id = *self.ids.entry(k).or_insert(n);
        if self.edges.len() <= id {
            self.edges.resize_with(id + 1, Vec::new);
            self.bound.resize_with(id + 1, Vec::new);
            self.keys.resize(id + 1, k);
        }
        id
    }

    /// The edges of one use: parameter `q` given type `a`.
    fn give(&mut self, env: &Env<'_>, site: Site, q: Key, q_name: &str, a: &Ty) {
        let Site { unit, at, ctx } = site;
        let mut ps = Vec::new();
        params(a, &mut ps, 0);
        if ps.is_empty() {
            return;
        }
        let to = self.node(q);
        for p in ps {
            let grows = !matches!(a, Ty::Param(x) if (x.unit, x.owner, x.index) == p);
            let from = self.node(p);
            if let Some(es) = self.edges.get_mut(from) {
                es.push(Edge {
                    to,
                    grows,
                    ty: a.clone(),
                    unit,
                    at,
                    given: env.show_ty(unit, a),
                    param: q_name.to_string(),
                    ctx,
                });
            }
        }
    }

    /// The edges of a call to `member` through interface `iface` at type
    /// `t`: the package `impl` that covers `t`, its parameters given the
    /// parts of `t` they match. A bare parameter adds no edge; its call is
    /// kept for the symbolic search.
    fn through(&mut self, env: &Env<'_>, site: Site, iface: &Def, member: &str, t: &Ty) {
        let body = site.ctx.body;
        if let Ty::Param(p) = t {
            let id = self.node((p.unit, p.owner, p.index));
            if let Some(b) = self.bound.get_mut(id) {
                b.push(BoundCall {
                    iface: iface.clone(),
                    member: member.to_string(),
                    body,
                });
            }
            return;
        }
        let mut ps = Vec::new();
        params(t, &mut ps, 0);
        if ps.is_empty() {
            return;
        }
        let Some((into, binds)) = target(env, t, iface, member) else {
            return;
        };
        for (p, b) in binds {
            let site = Site {
                ctx: Ctx {
                    body,
                    into: Some(into),
                },
                ..site
            };
            self.give(env, site, (p.unit, p.owner, p.index), &p.name, &b);
        }
    }
}

/// The package method that `iface.member` runs at `t`, and what each
/// parameter of its owner stands for there.
fn target(env: &Env<'_>, t: &Ty, iface: &Def, member: &str) -> Option<(Body, Vec<(ParamId, Ty)>)> {
    match env.served(t, iface, member)? {
        Served::Own(it, level) => Some(((it.unit, it.node), env.owner_binds(&it, &level))),
        _ => None,
    }
}

/// Every package item that some `impl` line gives `iface.member`, those of
/// the bounds a blanket line reads it from included.
fn serving(env: &Env<'_>, iface: &Def, member: &str) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let mut ifaces = vec![iface.clone()];
    let mut at = 0;
    while let Some(i) = ifaces.get(at).cloned() {
        at += 1;
        for e in env.live_impls().filter(|e| e.iface.as_ref() == Some(&i)) {
            match env.serving(e, &e.target, member) {
                Some(Served::Own(it, _)) => out.push(it),
                Some(Served::Bound(b)) if !ifaces.contains(&b.iface) => ifaces.push(b.iface),
                _ => {}
            }
        }
    }
    out
}

impl Graph {
    /// The graph's edges, as [`components`] takes them.
    fn shape(&self) -> Vec<Vec<(usize, ())>> {
        self.edges
            .iter()
            .map(|es| es.iter().map(|e| (e.to, ())).collect())
            .collect()
    }

    /// The first growing edge of each cyclic set of `comp`, the plain
    /// graph's sets, in unit and source order, once per span: two sets
    /// closed by one use or field are one cause.
    fn cycles(&self, comp: &[usize]) -> Vec<(usize, &Edge)> {
        let mut first: HashMap<usize, (usize, &Edge)> = HashMap::new();
        for (from, es) in self.edges.iter().enumerate() {
            for e in es.iter().filter(|e| e.grows) {
                let c = comp.get(from).copied();
                if c.is_none() || c != comp.get(e.to).copied() {
                    continue;
                }
                let Some(c) = c else { continue };
                let slot = first.entry(c).or_insert((from, e));
                if order(e) < order(slot.1) {
                    *slot = (from, e);
                }
            }
        }
        let mut found: Vec<(usize, &Edge)> = first.into_values().collect();
        found.sort_by(|a, b| order(a.1).cmp(&order(b.1)));
        found.dedup_by_key(|(_, e)| (e.unit, e.at.start, e.at.end));
        found
    }
}

impl Graph {
    /// The nodes of every strongly connected set that holds a growing
    /// edge.
    fn growing_nodes(&self, comp: &[usize]) -> Vec<Key> {
        let mut grown: Vec<usize> = Vec::new();
        for (from, es) in self.edges.iter().enumerate() {
            for e in es.iter().filter(|e| e.grows) {
                if let (Some(&a), Some(&b)) = (comp.get(from), comp.get(e.to))
                    && a == b
                    && !grown.contains(&a)
                {
                    grown.push(a);
                }
            }
        }
        self.ids
            .iter()
            .filter(|(_, id)| comp.get(**id).is_some_and(|c| grown.contains(c)))
            .map(|(k, _)| *k)
            .collect()
    }
}

/// What a symbolic search found.
#[derive(Clone)]
enum Outcome {
    /// A cycle: the `give` edges of its path, as (node, index).
    Found(Vec<(usize, usize)>),
    /// Every state within the limits was visited, and none closes one.
    Exhausted,
    /// A limit cut the search short: it proves nothing either way.
    Truncated,
}

/// A step of the symbolic search: a `give` edge (node, index), or a
/// bound call into an impl (no edge).
type Step = Option<(usize, usize)>;

/// How deep a term of the symbolic search may nest, and how much work the
/// searches of one set may do all together: the parts of the terms of the
/// states they visit. Past either a search gives up, and lowering's
/// instance limits stay the backstop (decision DI-3d).
#[derive(Clone, Copy)]
struct Limits {
    depth: usize,
    work: usize,
}

/// The least limits of any search: 4,096 states at the least depth.
const FLOOR: Limits = Limits {
    depth: 16,
    work: 4096 * 16,
};
/// The deepest term any search follows, under [`put`]'s own cap.
const MAX_TERM_DEPTH: usize = 60;
/// States the searches of a set may visit per node of the set and level
/// of depth, each costing the parts of a term that deep.
const STATES_PER_NODE: usize = 64;
/// The most work the searches of one set do, all together: a term part
/// costs some 100 bytes, so this bounds a set's search near 100 MB.
const MAX_WORK: usize = 1 << 20;

/// What every symbolic search reads: which nodes are an `impl`'s
/// parameters, each node's strongly connected set of the extended graph,
/// and each node's limits, from that set.
struct Search {
    imp: Vec<bool>,
    comp: Vec<usize>,
    limits: Vec<Limits>,
    /// The work each set of the extended graph has left: every search
    /// from its nodes, `judged`'s and `symbolic`'s, draws on one budget.
    left: RefCell<HashMap<usize, usize>>,
    /// Each search's outcome, by start node and method.
    ran: RefCell<HashMap<(usize, Option<Body>), Outcome>>,
}

/// The work one search may still do: its own share, which a state no
/// deeper than [`FLOOR`]'s depth draws on first, so every search may visit
/// the [`OWN_STATES`] the least limits once gave each, and its set's shared
/// budget.
struct Budget<'b> {
    /// States, and the parts of their terms.
    own: &'b mut (usize, usize),
    left: &'b mut usize,
}

/// The states each search may visit within the least depth, whatever its
/// set has left, and the parts of their terms (32 a state).
const OWN_STATES: usize = 4096;
const OWN_PARTS: usize = OWN_STATES * 32;

impl Graph {
    /// Each node's search limits, from its strongly connected set `comp`
    /// of the extended graph (design 348). A bound call binds an impl's
    /// parameters to parts of the term, so only a `give` edge deepens it,
    /// by at most its type's depth: a path that takes each edge of the set
    /// once stays within one more than their sum.
    fn limits(&self, comp: &[usize]) -> Vec<Limits> {
        let mut sets: HashMap<usize, (usize, usize)> = HashMap::new();
        for c in comp {
            sets.entry(*c).or_default().0 += 1;
        }
        for (from, es) in self.edges.iter().enumerate() {
            let Some(c) = comp.get(from) else { continue };
            for e in es.iter().filter(|e| comp.get(e.to) == Some(c)) {
                if let Some((_, depth)) = sets.get_mut(c) {
                    *depth = depth.saturating_add(term_depth(&e.ty, 0));
                }
            }
        }
        comp.iter()
            .map(|c| {
                let (size, sum) = sets.get(c).copied().unwrap_or_default();
                let depth = sum.saturating_add(1).clamp(FLOOR.depth, MAX_TERM_DEPTH);
                let work = STATES_PER_NODE
                    .saturating_mul(size)
                    .saturating_mul(depth)
                    .saturating_mul(depth)
                    .clamp(FLOOR.work, MAX_WORK);
                Limits { depth, work }
            })
            .collect()
    }

    /// The extended graph's edges: the `give` edges, and from each node
    /// with a bound call, one to every parameter of each package `impl`
    /// of that interface (which impl runs is not known here).
    fn extended(&mut self, env: &Env<'_>) -> Vec<Vec<(usize, ())>> {
        let mut extra: Vec<(usize, Key)> = Vec::new();
        for (from, calls) in self.bound.iter().enumerate() {
            for c in calls {
                for it in serving(env, &c.iface, &c.member) {
                    let ps = env.owner_params(&it);
                    extra.extend(ps.iter().map(|p| (from, (p.unit, p.owner, p.index))));
                }
            }
        }
        let extra: Vec<(usize, usize)> = extra
            .into_iter()
            .map(|(from, k)| (from, self.node(k)))
            .collect();
        let mut shape = self.shape();
        for (from, to) in extra {
            if let Some(v) = shape.get_mut(from) {
                v.push((to, ()));
            }
        }
        shape
    }

    /// Cycles that close through a bound call on a bare parameter (#145):
    /// for each strongly connected set of the extended graph that holds a
    /// bound call, a symbolic search from each of its nodes outside
    /// `done`, the sets already reported. Each cycle found gives one
    /// E0251, at its first growing edge; cycles that share it are one
    /// cause. A search a limit cuts short reports nothing (DI-3d).
    fn symbolic(&self, env: &Env<'_>, s: &Search, done: &HashSet<usize>) -> Vec<&Edge> {
        let mut sets: Vec<Vec<usize>> = Vec::new();
        let mut index: HashMap<usize, usize> = HashMap::new();
        for (n, c) in s.comp.iter().enumerate() {
            let i = *index.entry(*c).or_insert_with(|| {
                sets.push(Vec::new());
                sets.len() - 1
            });
            if let Some(v) = sets.get_mut(i) {
                v.push(n);
            }
        }
        let mut found: Vec<(usize, usize)> = Vec::new();
        for set in sets {
            if !set
                .iter()
                .any(|n| self.bound.get(*n).is_some_and(|b| !b.is_empty()))
            {
                continue;
            }
            // A node of a set already reported starts no search; a path
            // may still pass through it.
            let mut starts: Vec<usize> = set.into_iter().filter(|n| !done.contains(n)).collect();
            starts.sort_by_key(|n| self.keys.get(*n).copied());
            let mut paths = Vec::new();
            for &n in &starts {
                for c in self.starts(&s.imp, n) {
                    if let Outcome::Found(p) = self.search(env, s, n, c) {
                        paths.push(p);
                    }
                }
            }
            found.extend(paths.iter().filter_map(|p| self.first_growing(p)));
        }
        let mut out: Vec<&Edge> = found
            .into_iter()
            .filter_map(|(f, i)| self.edges.get(f)?.get(i))
            .collect();
        out.sort_by(|a, b| order(a).cmp(&order(b)));
        out.dedup_by_key(|e| (e.unit, e.at.start, e.at.end));
        out
    }

    /// Follows the type node `start` is given, as a term over a root `X`,
    /// through `give` edges and bound calls whose type's head is known.
    /// An `impl`'s parameter follows only the uses of the method whose
    /// copy is asked for, `ctx`; `None` where that is not known. Returns
    /// the `give` edges of a path back to `start`, in the same method, at
    /// a term that holds `X` and is not `X`: every step depends only on
    /// the term's structure, so the path repeats at a larger type each
    /// round. Its limits are those of `start`'s set, whose state budget
    /// it draws on; each search runs once.
    fn search(&self, env: &Env<'_>, s: &Search, start: usize, ctx: Option<Body>) -> Outcome {
        if let Some(o) = s.ran.borrow().get(&(start, ctx)) {
            return o.clone();
        }
        let limits = s.limits.get(start).copied().unwrap_or(FLOOR);
        let set = s.comp.get(start).copied();
        let mut left = set
            .and_then(|c| s.left.borrow().get(&c).copied())
            .unwrap_or(limits.work);
        let mut own = (OWN_STATES, OWN_PARTS);
        let budget = Budget {
            own: &mut own,
            left: &mut left,
        };
        let out = self.walk(env, &s.imp, start, ctx, limits.depth, budget);
        if let Some(c) = set {
            s.left.borrow_mut().insert(c, left);
        }
        s.ran.borrow_mut().insert((start, ctx), out.clone());
        out
    }

    /// [`Graph::search`] at term depth `depth`, within `budget`.
    fn walk(
        &self,
        env: &Env<'_>,
        imp: &[bool],
        start: usize,
        ctx: Option<Body>,
        depth: usize,
        budget: Budget<'_>,
    ) -> Outcome {
        let root = root_ty();
        let mut seen: HashSet<(usize, Ty, Option<Body>)> = HashSet::new();
        // Each state: node, term, method, and the state it came from with
        // its step.
        type State = (usize, Ty, Option<Body>, Option<(usize, Step)>);
        let mut states: Vec<State> = vec![(start, root.clone(), ctx, None)];
        seen.insert((start, root.clone(), ctx));
        let mut next = 0;
        let mut cut = false;
        while let Some((node, term, here_ctx, _)) = states.get(next) {
            let here = next;
            next += 1;
            let out = self.moves(env, imp, *node, term, *here_ctx);
            for (to, t, to_ctx, step) in out {
                if to == start && to_ctx == ctx && t != root && any_sub(&t, 0, &|s, _| *s == root) {
                    let mut path: Vec<(usize, usize)> = step.into_iter().collect();
                    let mut at = Some(here);
                    while let Some(i) = at {
                        let Some((_, _, _, from)) = states.get(i) else {
                            break;
                        };
                        if let Some((_, Some(edge))) = from {
                            path.push(*edge);
                        }
                        at = from.map(|(j, _)| j);
                    }
                    return Outcome::Found(path);
                }
                if any_sub(&t, 0, &|_, d| d > depth) {
                    cut = true;
                    continue;
                }
                let (own_states, own_parts) = *budget.own;
                let shallow = own_states > 0 && !any_sub(&t, 0, &|_, d| d > FLOOR.depth);
                let pay = if shallow {
                    own_parts.max(*budget.left)
                } else {
                    *budget.left
                };
                let cost = term_size(&t, pay);
                if cost > pay {
                    cut = true;
                    continue;
                }
                if seen.insert((to, t.clone(), to_ctx)) {
                    if shallow && cost <= own_parts {
                        *budget.own = (own_states - 1, own_parts - cost);
                    } else {
                        *budget.left = budget.left.saturating_sub(cost);
                    }
                    states.push((to, t, to_ctx, Some((here, step))));
                }
            }
        }
        if cut {
            Outcome::Truncated
        } else {
            Outcome::Exhausted
        }
    }

    /// The states one step of the search reaches from `node` at `term`,
    /// in method `ctx`: each with its node, term, method and step.
    fn moves(
        &self,
        env: &Env<'_>,
        imp: &[bool],
        node: usize,
        term: &Ty,
        ctx: Option<Body>,
    ) -> Vec<(usize, Ty, Option<Body>, Step)> {
        let in_ctx = |body: Option<Body>| ctx.is_none() || body == ctx;
        let mut out: Vec<(usize, Ty, Option<Body>, Step)> = Vec::new();
        for (i, e) in self.edges.get(node).into_iter().flatten().enumerate() {
            if !in_ctx(e.ctx.body) {
                continue;
            }
            let key = self.keys.get(node).copied();
            let t = key.map_or(Ty::Unknown, |k| put(&e.ty, k, term, 0));
            let to_ctx = e
                .ctx
                .into
                .filter(|_| imp.get(e.to).copied().unwrap_or(false));
            out.push((e.to, t, to_ctx, Some((node, i))));
        }
        if matches!(term, Ty::Param(_) | Ty::Unknown | Ty::Var(_)) {
            return out;
        }
        let calls = self.bound.get(node).into_iter().flatten();
        for c in calls.filter(|c| in_ctx(c.body)) {
            let Some((into, binds)) = target(env, term, &c.iface, &c.member) else {
                continue;
            };
            for (p, b) in binds {
                if let Some(&to) = self.ids.get(&(p.unit, p.owner, p.index)) {
                    out.push((to, b, Some(into), None));
                }
            }
        }
        out
    }

    /// Which nodes are an owner's parameters.
    fn impl_nodes(&self, env: &Env<'_>) -> Vec<bool> {
        self.keys
            .iter()
            .map(|&(u, owner, _)| {
                env.ast(u)
                    .is_some_and(|a| a.kind(owner) == Some(SyntaxKind::Owner))
            })
            .collect()
    }

    /// The plain graph's set of node `from`, judged one method at a time.
    /// The plain graph joins an `impl`'s methods at its parameters, so a
    /// set that holds one is checked by the search (design 068: `b` at
    /// `Wrap<T>` calling `a` at `Wrap<Wrap<T>>`, which calls nothing, is no
    /// cycle). `None`: no cycle found, every state visited or a limit cut
    /// the search short. `Some(Some(edge))`: a cycle, reported at `edge`.
    /// `Some(None)`: kept at the plain graph's edge, a set with no `impl`
    /// parameter.
    ///
    /// A cycle the search finds is reported at the first growing use on
    /// its path. When a limit cuts the search short, a set that closes only
    /// through an `impl`'s parameters is not reported, being one the checker
    /// could not finish judging (DOC-SPEC 6, ruling #399); a growing cycle
    /// that stays one with those parameters left out is reported as the
    /// plain graph reports it ([`Graph::direct`]).
    fn judged(&self, env: &Env<'_>, s: &Search, set: &[usize]) -> Option<Option<(usize, usize)>> {
        if !set.iter().any(|&n| s.imp.get(n).copied().unwrap_or(false)) {
            return Some(None);
        }
        let mut cut = false;
        for &n in set {
            for ctx in self.starts(&s.imp, n) {
                match self.search(env, s, n, ctx) {
                    Outcome::Found(path) => return Some(self.first_growing(&path)),
                    Outcome::Truncated => cut = true,
                    Outcome::Exhausted => {}
                }
            }
        }
        cut.then(|| self.direct(&s.imp, set)).flatten().map(Some)
    }

    /// The first growing edge, in report order, of a cycle of `set` once
    /// each `impl`'s parameter is split by method, as the search follows
    /// it: a node per method whose uses leave it, and one (`None`) with
    /// every use. Split so, the plain graph's edges are exact (a bound call
    /// on a bare parameter is no edge of it), so a growing cycle there is
    /// one, whatever the depth.
    fn direct(&self, imp: &[bool], set: &[usize]) -> Option<(usize, usize)> {
        let within: HashSet<usize> = set.iter().copied().collect();
        let is_imp = |n: usize| imp.get(n).copied().unwrap_or(false);
        let mut ids: HashMap<(usize, Option<Body>), usize> = HashMap::new();
        let mut id = |k: (usize, Option<Body>)| {
            let n = ids.len();
            *ids.entry(k).or_insert(n)
        };
        // Each edge of the split graph: its ends, and the plain edge.
        let mut split: Vec<(usize, usize, usize, usize)> = Vec::new();
        for &from in set {
            for (i, e) in self.edges.get(from).into_iter().flatten().enumerate() {
                if !within.contains(&e.to) {
                    continue;
                }
                let to = id((e.to, e.ctx.into.filter(|_| is_imp(e.to))));
                split.push((id((from, None)), to, from, i));
                if is_imp(from) && e.ctx.body.is_some() {
                    split.push((id((from, e.ctx.body)), to, from, i));
                }
            }
        }
        let mut shape: Vec<Vec<(usize, ())>> = vec![Vec::new(); ids.len()];
        for &(a, b, _, _) in &split {
            if let Some(v) = shape.get_mut(a) {
                v.push((b, ()));
            }
        }
        let comp = components(&shape);
        split
            .into_iter()
            .filter(|&(a, b, _, _)| comp.get(a) == comp.get(b))
            .filter_map(|(_, _, f, i)| Some((f, i, self.edges.get(f)?.get(i)?)))
            .filter(|(_, _, e)| e.grows)
            .min_by(|a, b| order(a.2).cmp(&order(b.2)))
            .map(|(f, i, _)| (f, i))
    }

    /// The first growing `give` edge of `path`, in report order.
    fn first_growing(&self, path: &[(usize, usize)]) -> Option<(usize, usize)> {
        path.iter()
            .filter_map(|&(f, i)| Some((f, i, self.edges.get(f)?.get(i)?)))
            .filter(|(_, _, e)| e.grows)
            .min_by(|a, b| order(a.2).cmp(&order(b.2)))
            .map(|(f, i, _)| (f, i))
    }

    /// The methods a search from `node` starts in: each body whose uses
    /// leave an `impl`'s parameter, else none.
    fn starts(&self, imp: &[bool], node: usize) -> Vec<Option<Body>> {
        if !imp.get(node).copied().unwrap_or(false) {
            return vec![None];
        }
        let mut out: Vec<Option<Body>> = self
            .edges
            .get(node)
            .into_iter()
            .flatten()
            .map(|e| e.ctx.body)
            .chain(self.bound.get(node).into_iter().flatten().map(|c| c.body))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The root of the symbolic search: a parameter no package declares.
fn root_ty() -> Ty {
    Ty::Param(super::ParamId {
        unit: usize::MAX,
        owner: u32::MAX,
        index: 0,
        name: "X".into(),
    })
}

/// `t` with parameter `k` replaced by `term`, and every other parameter by
/// `Unknown`: a type no impl head is known to match.
fn put(t: &Ty, k: Key, term: &Ty, depth: usize) -> Ty {
    if depth > 64 {
        return Ty::Unknown;
    }
    match t {
        Ty::Param(p) if (p.unit, p.owner, p.index) == k => term.clone(),
        Ty::Param(_) => Ty::Unknown,
        Ty::Named(d, xs) => Ty::Named(
            d.clone(),
            xs.iter().map(|x| put(x, k, term, depth + 1)).collect(),
        ),
        Ty::Tuple(xs) => Ty::Tuple(xs.iter().map(|x| put(x, k, term, depth + 1)).collect()),
        Ty::Union(xs) => Ty::Union(xs.iter().map(|x| put(x, k, term, depth + 1)).collect()),
        Ty::Fn(xs, r) => Ty::Fn(
            xs.iter()
                .map(|(m, x)| (*m, put(x, k, term, depth + 1)))
                .collect(),
            Box::new(put(r, k, term, depth + 1)),
        ),
        Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => t.clone(),
    }
}

/// How deep the deepest part of `t` nests, `t` itself at `depth`; past
/// [`MAX_DEPTH`] it answers the depth reached.
fn term_depth(t: &Ty, depth: usize) -> usize {
    if depth > MAX_DEPTH {
        return depth;
    }
    let deepest = |xs: &mut dyn Iterator<Item = &Ty>| {
        xs.map(|x| term_depth(x, depth + 1)).max().unwrap_or(depth)
    };
    match t {
        Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => deepest(&mut xs.iter()),
        Ty::Fn(xs, r) => deepest(&mut xs.iter().map(|(_, x)| x).chain(std::iter::once(&**r))),
        Ty::Param(_) | Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => depth,
    }
}

/// How many parts `t` has, itself included, counting no further once past
/// `cap`.
fn term_size(t: &Ty, cap: usize) -> usize {
    let mut n = 0;
    let mut work = vec![t];
    while let Some(t) = work.pop() {
        n += 1;
        if n > cap {
            break;
        }
        match t {
            Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => work.extend(xs),
            Ty::Fn(xs, r) => {
                work.extend(xs.iter().map(|(_, x)| x));
                work.push(r);
            }
            Ty::Param(_) | Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => {}
        }
    }
    n
}

/// An edge's place in the report order: unit, span, then parameter, so
/// the output is the same on every run.
fn order(e: &Edge) -> (usize, u32, u32, &str, &str) {
    (e.unit, e.at.start, e.at.end, &e.param, &e.given)
}

/// Pushes the type parameters `t` holds into `out`, once each.
fn params(t: &Ty, out: &mut Vec<Key>, depth: usize) {
    if depth > 64 {
        return;
    }
    match t {
        Ty::Param(p) => {
            let k = (p.unit, p.owner, p.index);
            if !out.contains(&k) {
                out.push(k);
            }
        }
        Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => {
            xs.iter().for_each(|x| params(x, out, depth + 1));
        }
        Ty::Fn(xs, r) => {
            xs.iter().for_each(|(_, x)| params(x, out, depth + 1));
            params(r, out, depth + 1);
        }
        Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => {}
    }
}

/// Pushes every package type `t` names, with its arguments, into `out`.
fn named_pkg<'t>(t: &'t Ty, out: &mut Vec<(usize, &'t str, &'t [Ty])>, depth: usize) {
    if depth > 64 {
        return;
    }
    match t {
        Ty::Named(d, xs) => {
            if let Def::Pkg { module, name } = d {
                out.push((*module, name, xs));
            }
            xs.iter().for_each(|x| named_pkg(x, out, depth + 1));
        }
        Ty::Tuple(xs) | Ty::Union(xs) => xs.iter().for_each(|x| named_pkg(x, out, depth + 1)),
        Ty::Fn(xs, r) => {
            xs.iter().for_each(|(_, x)| named_pkg(x, out, depth + 1));
            named_pkg(r, out, depth + 1);
        }
        Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) | Ty::Param(_) => {}
    }
}

/// The outermost type nodes under `n` (a declaration's field types,
/// variant payloads, newtype or refinement base), each with the node a
/// report goes to: its field, or the type itself.
fn type_nodes(ast: &crate::syntax::Ast<'_>, n: u32, out: &mut Vec<(u32, u32)>, depth: usize) {
    if depth > 64 {
        return;
    }
    let field = ast.kind(n) == Some(SyntaxKind::Field);
    for c in ast.nodes(n) {
        if ast.kind(c).is_some_and(SyntaxKind::is_type) {
            out.push((c, if field { n } else { c }));
        } else {
            type_nodes(ast, c, out, depth + 1);
        }
    }
}

/// E0251 for a generic type whose fields, directly or through other
/// types, use the type itself with type arguments that grow (DOC-SPEC 4,
/// "Checked at the definition"; ruling #251): its copies never end,
/// whether or not it is used. One graph node per type parameter of a
/// package type; a field type that gives parameter `Q` of a package type
/// the type `A` adds an edge from every parameter `A` holds to `Q`,
/// growing when `A` is more than that parameter. One E0251 per cyclic set,
/// at the field that holds its first growing edge. Returns the declarations
/// of the types it reported, as (unit, node).
pub(crate) fn check_types(
    env: &Env<'_>,
    units: &[Unit],
    out: &mut [Vec<Diagnostic>],
) -> Vec<(usize, u32)> {
    let mut decls: Vec<(usize, u32)> = env
        .tables
        .iter()
        .flat_map(|tb| tb.types.values().map(|it| (it.unit, it.node)))
        .collect();
    decls.sort_unstable();
    decls.dedup();
    let mut g = Graph::default();
    for (unit, decl) in decls {
        let Some(ast) = units.get(unit).and_then(Unit::ast) else {
            continue;
        };
        if ast.node_of(decl, SyntaxKind::TypeParams).is_none() {
            continue;
        }
        let sc = env.decl_scope(unit, decl);
        let mut roots = Vec::new();
        match ast.kind(decl) {
            Some(SyntaxKind::TypeDecl) => {}
            // An interface's type holds each of its functions as a value.
            Some(SyntaxKind::InterfaceDecl) => {
                for f in ast.nodes(decl) {
                    if ast.kind(f) == Some(SyntaxKind::FnSig) {
                        type_nodes(&ast, f, &mut roots, 0);
                    }
                }
            }
            _ => continue,
        }
        for def in [
            SyntaxKind::RecordDef,
            SyntaxKind::SumDef,
            SyntaxKind::NewtypeDef,
            SyntaxKind::RefineDef,
        ] {
            // A refinement's base is not a field: a member of a cycle of
            // bases, through a type argument or not, is E0254's alone
            // (design 498). A lead-in, or one too large or too deep, keeps
            // an E0251 of its own.
            if def == SyntaxKind::RefineDef && env.endless.contains(&(unit, decl)) {
                continue;
            }
            if let Some(d) = ast.node_of(decl, def) {
                type_nodes(&ast, d, &mut roots, 0);
            }
        }
        for (tn, at) in roots {
            let t = env.lower(&sc, tn);
            let mut uses = Vec::new();
            named_pkg(&t, &mut uses, 0);
            for (module, name, args) in uses {
                let Some((u2, d2)) = env.part_decl(module, name) else {
                    continue;
                };
                let names = env
                    .ast(u2)
                    .map(|a| Env::tparam_names(&a, d2))
                    .unwrap_or_default();
                for (i, a) in args.iter().enumerate() {
                    let q = names.get(i).map(String::as_str).unwrap_or("T");
                    let q = format!("{q}` of `{name}");
                    let site = Site {
                        unit,
                        at: ast.span(at),
                        ctx: Ctx::default(),
                    };
                    g.give(env, site, (u2, d2, i), &q, a);
                }
            }
        }
    }
    let comp = components(&g.shape());
    for (from, e) in g.cycles(&comp) {
        let iface = g.keys.get(from).is_some_and(|&(unit, decl, _)| {
            let ast = units.get(unit).and_then(Unit::ast);
            ast.is_some_and(|a| a.kind(decl) == Some(SyntaxKind::InterfaceDecl))
        });
        let (gives, parts) = if iface {
            ("function", "functions")
        } else {
            ("field", "fields")
        };
        let message = format!(
            "instantiation cycle: this {gives} gives `{}` the type `{}`, and the type's {parts} lead back to it, so each copy of the type needs a copy for a larger type",
            e.param, e.given
        );
        if let Some(v) = out.get_mut(e.unit) {
            v.push(Diagnostic::error(
                "type-instantiation-unbounded",
                e.at,
                message,
            ));
        }
    }
    let mut grown: Vec<(usize, u32)> = g
        .growing_nodes(&comp)
        .into_iter()
        .map(|(u, d, _)| (u, d))
        .collect();
    grown.sort_unstable();
    grown.dedup();
    grown
}

/// Whether `t` holds parameter `q` other than inside the arguments of a
/// type `grown` picks (a package type that grows). A type nested deeper
/// than [`MAX_DEPTH`] counts as holding it: a missed edge could let
/// instantiation diverge, and a spurious one costs at most an E0251
/// (decision T-28).
fn outside_grown(t: &Ty, q: &super::ParamId, grown: &dyn Fn(&Def) -> bool, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Param(p) => p == q,
        Ty::Named(d, _) if grown(d) => false,
        Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => {
            xs.iter().any(|x| outside_grown(x, q, grown, depth + 1))
        }
        Ty::Fn(xs, r) => {
            xs.iter()
                .any(|(_, x)| outside_grown(x, q, grown, depth + 1))
                || outside_grown(r, q, grown, depth + 1)
        }
        Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => false,
    }
}

/// The one method of prelude interface `iface`; `None` for one with none
/// (`Data`, `Json`) or a package interface.
fn prelude_member(iface: &Def) -> Option<&'static str> {
    let Def::Prelude(name) = iface else {
        return None;
    };
    match PRELUDE_IFACE_METHODS.iter().find(|(i, _)| i == name) {
        Some((_, [m])) => Some(m),
        _ => None,
    }
}

/// The interface and member an operator goes through, by its token.
fn operator(ast: &crate::syntax::Ast<'_>, n: u32) -> Option<(&'static str, &'static str)> {
    use agl_syntax::{Punct, TokenKind};
    let p = ast
        .tokens(n)
        .find_map(|t| match ast.token(t).map(|k| k.kind) {
            Some(TokenKind::Punct(p)) => Some(p),
            _ => None,
        })?;
    match p {
        Punct::Lt | Punct::Le | Punct::Gt | Punct::Ge => Some(("Ord", "cmp")),
        Punct::Plus => Some(("Add", "add")),
        Punct::Minus => Some(("Sub", "sub")),
        Punct::Star => Some(("Mul", "mul")),
        _ => None,
    }
}

/// The record instances whose clause node `n` of `unit` runs, each with
/// where it is reported: what a site makes or changes and does not prove,
/// and what a decode, a generator or a constructor as a value may make
/// (design 937).
fn records(env: &Env<'_>, ast: &crate::syntax::Ast<'_>, f: &Facts) -> Vec<(u32, Span, Ty)> {
    let mut out = Vec::new();
    for (&n, checks) in &f.invariants {
        for r in checks.records.iter().filter(|r| r.proof == Proof::Checked) {
            out.push((n, site_span(ast, n), r.ty.clone()));
        }
    }
    for (&n, owner) in f
        .ctor_values
        .iter()
        .filter_map(|n| f.ctors.get_key_value(n))
    {
        let given = f.targs.get(&n).map(Vec::as_slice).unwrap_or_default();
        let t = subst(
            owner,
            &|p| given.iter().find(|(q, _)| q == p).map(|(_, t)| t.clone()),
            0,
        );
        out.push((n, ast.span(n), t));
    }
    for n in f.makers() {
        for (_, t) in f.targs.get(&n).into_iter().flatten() {
            let held = decode_refines(env, t.clone());
            out.extend(held.records.into_iter().map(|t| (n, ast.span(n), t)));
        }
    }
    out.sort_by_key(|(n, at, _)| (at.start, at.end, *n));
    out
}

/// The innermost function, method or type invariant around each node of
/// `ast`, indexed by node.
fn bodies(ast: &crate::syntax::Ast<'_>) -> Vec<Option<u32>> {
    let mut out = vec![None; ast.tree().len()];
    let mut open: Vec<u32> = Vec::new();
    for ev in ast.tree().preorder() {
        match ev {
            agl_syntax::WalkEvent::Enter(n) => {
                if ast.kind(n) == Some(SyntaxKind::FnDecl) || clause_of(ast, n).is_some() {
                    open.push(n);
                }
                if let Some(slot) = out.get_mut(n as usize) {
                    *slot = open.last().copied();
                }
            }
            agl_syntax::WalkEvent::Leave(n) => {
                if open.last() == Some(&n) {
                    open.pop();
                }
            }
            agl_syntax::WalkEvent::Token(_) => {}
        }
    }
    out
}

/// Finds the cycles and pushes one E0251 per cyclic set into `out[unit]`.
/// A use gives no edge to a parameter that the callee's signature holds
/// only inside a type in `grown`, one that [`check_types`] reported: the
/// type's E0251 is the root cause, and fixing it ends that cycle too
/// (#265).
pub(crate) fn check(
    env: &Env<'_>,
    units: &[Unit],
    facts: &[Facts],
    grown: &[(usize, u32)],
    out: &mut [Vec<Diagnostic>],
) {
    let mut g = Graph::default();
    for (u, (unit, f)) in units.iter().zip(facts).enumerate() {
        let Some(ast) = unit.ast() else { continue };
        let within = bodies(&ast);
        let body = |n: &u32| within.get(*n as usize).copied().flatten().map(|b| (u, b));
        let site = |n: &u32| Site {
            unit: u,
            at: ast.span(*n),
            ctx: Ctx {
                body: body(n),
                into: None,
            },
        };
        let is_grown = |d: &Def| match d {
            Def::Pkg { module, name } => env
                .part_decl(*module, name)
                .is_some_and(|d| grown.binary_search(&d).is_ok()),
            _ => false,
        };
        let mut uses: Vec<&u32> = f.targs.keys().collect();
        uses.sort();
        for n in uses {
            // A std member's bounded parameter calls its bound's member at
            // the type it is given (`List.sort`'s `T: Ord`, decision DI-3c).
            for (q, a) in f.targs.get(n).into_iter().flatten() {
                if !is_std_param(q) {
                    continue;
                }
                for b in env.bounds(q) {
                    if let Some(m) = prelude_member(&b.iface) {
                        g.through(env, site(n), &b.iface, m, a);
                    }
                }
            }
            // Only a package function or method has a body to copy.
            let Some(it) = f.items.get(n) else {
                continue;
            };
            let sig = (!grown.is_empty()).then(|| env.item_sig(it));
            for (q, a) in f.targs.get(n).into_iter().flatten() {
                // A parameter the signature holds only inside a type that
                // grows is given its type through that type's fields.
                if let Some(sig) = &sig {
                    let through = sig
                        .params
                        .iter()
                        .map(|p| &p.ty)
                        .chain(sig.receiver.as_ref().map(|(_, t)| t))
                        .chain(std::iter::once(&sig.result))
                        .all(|t| !outside_grown(t, q, &is_grown, 0));
                    if through {
                        continue;
                    }
                }
                let site = Site {
                    unit: u,
                    at: ast.span(*n),
                    ctx: Ctx {
                        body: body(n),
                        into: Some((it.unit, it.node)),
                    },
                };
                g.give(env, site, (q.unit, q.owner, q.index), &q.name, a);
            }
        }
        // The clause of a record type has a copy for each instance, as a
        // function's body has.
        for (n, at, t) in records(env, &ast, f) {
            let (Some(inv), Ty::Named(def, args)) = (env.invariant(&t), &t) else {
                continue;
            };
            if is_grown(def) {
                continue;
            }
            let params = env.module_of(inv.unit);
            let params = params.map(|m| env.decl_type(m, inv.unit, inv.decl).1);
            for (q, a) in params.into_iter().flatten().zip(args) {
                let site = Site {
                    unit: u,
                    at,
                    ctx: Ctx {
                        body: body(&n),
                        into: Some((inv.unit, inv.decl)),
                    },
                };
                g.give(env, site, (q.unit, q.owner, q.index), &q.name, a);
            }
        }
        let mut calls: Vec<(&u32, &super::Dispatch)> = f.dispatch.iter().collect();
        calls.sort_by_key(|(n, _)| **n);
        for (n, d) in calls {
            g.through(env, site(n), &d.iface, &d.member, &d.self_ty);
        }
        // A value of an interface's type holds a call of each of its
        // functions at the type inside.
        let mut makes: Vec<(&u32, &(Ty, Ty))> = f.iface_makes.iter().collect();
        makes.sort_by_key(|(n, _)| **n);
        for (n, (made, of)) in makes {
            let Ty::Named(iface, _) = made else { continue };
            let ms = match of {
                Ty::Union(ms) => ms.as_slice(),
                t => std::slice::from_ref(t),
            };
            for m in env.iface_fn_names(iface) {
                for t in ms {
                    g.through(env, site(n), iface, &m, t);
                }
            }
        }
        let mut shows: Vec<(&u32, &Ty)> = f.show_tys.iter().collect();
        shows.sort_by_key(|(n, _)| **n);
        for (n, t) in shows {
            g.through(env, site(n), &Def::Prelude("Show"), "show", t);
        }
        let mut ops: Vec<(&u32, &Ty)> = f.ops.iter().collect();
        ops.sort_by_key(|(n, _)| **n);
        for (n, t) in ops {
            if let Some((i, m)) = operator(&ast, *n) {
                g.through(env, site(n), &Def::Prelude(i), m, t);
            }
        }
    }
    // The extended graph adds nodes: it comes first, so every node has its
    // limits.
    let ext = components(&g.extended(env));
    let s = Search {
        imp: g.impl_nodes(env),
        limits: g.limits(&ext),
        comp: ext,
        left: RefCell::default(),
        ran: RefCell::default(),
    };
    let comp = components(&g.shape());
    // Each set the plain graph reports, judged; one it reports is not
    // searched again.
    let mut grown: HashSet<usize> = HashSet::new();
    let mut at: Vec<(usize, usize)> = Vec::new();
    let mut plain: Vec<&Edge> = Vec::new();
    for (from, e) in g.cycles(&comp) {
        let Some(&c) = comp.get(from) else { continue };
        let set: Vec<usize> = (0..comp.len())
            .filter(|n| comp.get(*n) == Some(&c))
            .collect();
        match g.judged(env, &s, &set) {
            None => continue,
            Some(Some(edge)) => at.push(edge),
            Some(None) => plain.push(e),
        }
        grown.extend(set);
    }
    let mut report: Vec<(usize, Span, String, String)> = plain
        .into_iter()
        .chain(at.iter().filter_map(|&(f, i)| g.edges.get(f)?.get(i)))
        .map(|e| (e.unit, e.at, e.param.clone(), e.given.clone()))
        .collect();
    report.extend(
        g.symbolic(env, &s, &grown)
            .into_iter()
            .map(|e| (e.unit, e.at, e.param.clone(), e.given.clone())),
    );
    report.sort_by_key(|(u, at, _, _)| (*u, at.start, at.end));
    report.dedup_by_key(|(u, at, _, _)| (*u, at.start, at.end));
    for (unit, at, param, given) in report {
        let message = format!(
            "instantiation cycle: this call gives `{param}` the type `{given}`, and the generic calls lead back to it, so each round needs a copy for a larger type"
        );
        if let Some(v) = out.get_mut(unit) {
            v.push(Diagnostic::error(
                "type-instantiation-unbounded",
                at,
                message,
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ParamId, Prim};

    fn nested(t: Ty, depth: usize) -> Ty {
        (0..depth).fold(t, |t, _| Ty::Tuple(vec![t]))
    }

    /// Past the depth cap, a type counts as holding the parameter: the
    /// edge is kept, so no instantiation cycle is missed.
    #[test]
    fn depth_cap_answers_edge() {
        let q = ParamId {
            unit: 0,
            owner: 1,
            index: 0,
            name: "T".into(),
        };
        let none = |_: &Def| false;
        let int = Ty::Prim(Prim::Int);
        assert!(!outside_grown(&nested(int.clone(), 8), &q, &none, 0));
        assert!(outside_grown(
            &nested(Ty::Param(q.clone()), 8),
            &q,
            &none,
            0
        ));
        assert!(outside_grown(&nested(int, MAX_DEPTH + 1), &q, &none, 0));
    }
}
