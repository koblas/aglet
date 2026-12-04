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
//! operator or an `f` placeholder at a type that is not a bare parameter,
//! through the package `impl` that covers it. A call through a bound on a
//! bare parameter adds no edge: which impl runs is not known until the
//! parameter is, and its arguments are parts of that type (decision
//! DI-3's gap, #145).

use super::consts::components;
use super::{Def, Env, Facts, Ty, fit};
use crate::Unit;
use agl_syntax::{Diagnostic, Span};
use std::collections::HashMap;

/// A type parameter: its unit, owner and index.
type Key = (usize, u32, usize);

/// One use that gives a type parameter a type.
struct Edge {
    to: usize,
    grows: bool,
    unit: usize,
    at: Span,
    /// The type given, as the message shows it.
    given: String,
    /// The parameter it is given for.
    param: String,
}

#[derive(Default)]
struct Graph {
    ids: HashMap<Key, usize>,
    edges: Vec<Vec<Edge>>,
}

impl Graph {
    fn node(&mut self, k: Key) -> usize {
        let n = self.ids.len();
        let id = *self.ids.entry(k).or_insert(n);
        if self.edges.len() <= id {
            self.edges.resize_with(id + 1, Vec::new);
        }
        id
    }

    /// The edges of one use: parameter `q` given type `a`.
    fn give(&mut self, env: &Env<'_>, unit: usize, at: Span, q: Key, q_name: &str, a: &Ty) {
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
                    unit,
                    at,
                    given: env.show_ty(unit, a),
                    param: q_name.to_string(),
                });
            }
        }
    }

    /// The edges of a call through interface `iface` at type `t`: the
    /// package `impl` that covers `t`, its parameters given the parts of
    /// `t` they match. A bare parameter adds none.
    fn through(&mut self, env: &Env<'_>, unit: usize, at: Span, iface: &Def, t: &Ty) {
        if matches!(t, Ty::Param(_)) {
            return;
        }
        let mut ps = Vec::new();
        params(t, &mut ps, 0);
        if ps.is_empty() {
            return;
        }
        for e in &env.impls {
            if e.iface.as_ref() != Some(iface) || e.over_base.is_some() {
                continue;
            }
            let mut binds = Vec::new();
            if !fit(&e.target, e.node, t, 0, &mut binds) {
                continue;
            }
            let mut names = Vec::new();
            impl_params(&e.target, e.node, &mut names, 0);
            for (i, b) in binds {
                let name = names
                    .iter()
                    .find(|(j, _)| *j == i)
                    .map(|(_, n)| n.as_str())
                    .unwrap_or("T");
                self.give(env, unit, at, (e.unit, e.node, i), name, &b);
            }
        }
    }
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

/// The names of `impl` `imp`'s own parameters in its target.
fn impl_params(t: &Ty, imp: u32, out: &mut Vec<(usize, String)>, depth: usize) {
    if depth > 64 {
        return;
    }
    match t {
        Ty::Param(p) if p.owner == imp => {
            if !out.iter().any(|(i, _)| *i == p.index) {
                out.push((p.index, p.name.to_string()));
            }
        }
        Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => {
            xs.iter().for_each(|x| impl_params(x, imp, out, depth + 1));
        }
        Ty::Fn(xs, r) => {
            xs.iter()
                .for_each(|(_, x)| impl_params(x, imp, out, depth + 1));
            impl_params(r, imp, out, depth + 1);
        }
        _ => {}
    }
}

/// The interfaces an operator may go through.
const OPERATORS: &[&str] = &["Ord", "Add", "Sub", "Mul"];

/// Finds the cycles and pushes one E0251 per cyclic set into `out[unit]`.
pub(crate) fn check(env: &Env<'_>, units: &[Unit], facts: &[Facts], out: &mut [Vec<Diagnostic>]) {
    let mut g = Graph::default();
    for (u, (unit, f)) in units.iter().zip(facts).enumerate() {
        let Some(ast) = unit.ast() else { continue };
        let mut uses: Vec<&u32> = f.targs.keys().collect();
        uses.sort();
        for n in uses {
            // Only a package function or method has a body to copy.
            if !f.items.contains_key(n) {
                continue;
            }
            for (q, a) in f.targs.get(n).into_iter().flatten() {
                g.give(env, u, ast.span(*n), (q.unit, q.owner, q.index), &q.name, a);
            }
        }
        let mut calls: Vec<(&u32, &super::Dispatch)> = f.dispatch.iter().collect();
        calls.sort_by_key(|(n, _)| **n);
        for (n, d) in calls {
            g.through(env, u, ast.span(*n), &d.iface, &d.self_ty);
        }
        let mut shows: Vec<(&u32, &Ty)> = f.show_tys.iter().collect();
        shows.sort_by_key(|(n, _)| **n);
        for (n, t) in shows {
            g.through(env, u, ast.span(*n), &Def::Prelude("Show"), t);
        }
        let mut ops: Vec<(&u32, &Ty)> = f.ops.iter().collect();
        ops.sort_by_key(|(n, _)| **n);
        for (n, t) in ops {
            for i in OPERATORS {
                g.through(env, u, ast.span(*n), &Def::Prelude(i), t);
            }
        }
    }
    let shape: Vec<Vec<(usize, ())>> = g
        .edges
        .iter()
        .map(|es| es.iter().map(|e| (e.to, ())).collect())
        .collect();
    let comp = components(&shape);
    // The first growing edge of each cyclic set, in unit and source order.
    let mut first: HashMap<usize, &Edge> = HashMap::new();
    for (from, es) in g.edges.iter().enumerate() {
        for e in es.iter().filter(|e| e.grows) {
            let c = comp.get(from).copied();
            if c.is_none() || c != comp.get(e.to).copied() {
                continue;
            }
            let Some(c) = c else { continue };
            let slot = first.entry(c).or_insert(e);
            if (e.unit, e.at.start) < (slot.unit, slot.at.start) {
                *slot = e;
            }
        }
    }
    let mut found: Vec<&Edge> = first.into_values().collect();
    found.sort_by_key(|e| (e.unit, e.at.start));
    for e in found {
        let message = format!(
            "instantiation cycle: this call gives `{}` the type `{}`, and the generic calls lead back to it, so each round needs a copy for a larger type",
            e.param, e.given
        );
        if let Some(v) = out.get_mut(e.unit) {
            v.push(Diagnostic::error("E0251", e.at, message));
        }
    }
}
