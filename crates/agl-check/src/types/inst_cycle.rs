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
use agl_syntax::{Diagnostic, Span, SyntaxKind};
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

impl Graph {
    /// The first growing edge of each cyclic set, in unit and source order,
    /// once per span: two sets closed by one use or field are one cause.
    fn cycles(&self) -> Vec<&Edge> {
        let shape: Vec<Vec<(usize, ())>> = self
            .edges
            .iter()
            .map(|es| es.iter().map(|e| (e.to, ())).collect())
            .collect();
        let comp = components(&shape);
        let mut first: HashMap<usize, &Edge> = HashMap::new();
        for (from, es) in self.edges.iter().enumerate() {
            for e in es.iter().filter(|e| e.grows) {
                let c = comp.get(from).copied();
                if c.is_none() || c != comp.get(e.to).copied() {
                    continue;
                }
                let Some(c) = c else { continue };
                let slot = first.entry(c).or_insert(e);
                if order(e) < order(slot) {
                    *slot = e;
                }
            }
        }
        let mut found: Vec<&Edge> = first.into_values().collect();
        found.sort_by(|a, b| order(a).cmp(&order(b)));
        found.dedup_by_key(|e| (e.unit, e.at.start, e.at.end));
        found
    }
}

impl Graph {
    /// The nodes of every strongly connected set that holds a growing
    /// edge.
    fn growing_nodes(&self) -> Vec<Key> {
        let shape: Vec<Vec<(usize, ())>> = self
            .edges
            .iter()
            .map(|es| es.iter().map(|e| (e.to, ())).collect())
            .collect();
        let comp = components(&shape);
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
        if ast.kind(decl) != Some(SyntaxKind::TypeDecl)
            || ast.node_of(decl, SyntaxKind::TypeParams).is_none()
        {
            continue;
        }
        let sc = env.decl_scope(unit, decl);
        let mut roots = Vec::new();
        for def in [
            SyntaxKind::RecordDef,
            SyntaxKind::SumDef,
            SyntaxKind::NewtypeDef,
            SyntaxKind::RefineDef,
        ] {
            if let Some(d) = ast.node_of(decl, def) {
                type_nodes(&ast, d, &mut roots, 0);
            }
        }
        for (tn, at) in roots {
            let t = env.lower(&sc, tn);
            let mut uses = Vec::new();
            named_pkg(&t, &mut uses, 0);
            for (module, name, args) in uses {
                let Some((u2, d2)) = env.type_decl(module, name) else {
                    continue;
                };
                let names = env
                    .ast(u2)
                    .map(|a| Env::tparam_names(&a, d2))
                    .unwrap_or_default();
                for (i, a) in args.iter().enumerate() {
                    let q = names.get(i).map(String::as_str).unwrap_or("T");
                    let q = format!("{q}` of `{name}");
                    g.give(env, unit, ast.span(at), (u2, d2, i), &q, a);
                }
            }
        }
    }
    for e in g.cycles() {
        let message = format!(
            "instantiation cycle: this field gives `{}` the type `{}`, and the type's fields lead back to it, so each copy of the type needs a copy for a larger type",
            e.param, e.given
        );
        if let Some(v) = out.get_mut(e.unit) {
            v.push(Diagnostic::error("E0251", e.at, message));
        }
    }
    let mut grown: Vec<(usize, u32)> = g
        .growing_nodes()
        .into_iter()
        .map(|(u, d, _)| (u, d))
        .collect();
    grown.sort_unstable();
    grown.dedup();
    grown
}

/// Whether `t` holds parameter `q` other than inside the arguments of a
/// package type declared at `grown`.
fn outside_grown(
    env: &Env<'_>,
    t: &Ty,
    q: &super::ParamId,
    grown: &[(usize, u32)],
    depth: usize,
) -> bool {
    if depth > 64 {
        return false;
    }
    match t {
        Ty::Param(p) => p == q,
        Ty::Named(Def::Pkg { module, name }, _)
            if env
                .type_decl(*module, name)
                .is_some_and(|d| grown.binary_search(&d).is_ok()) =>
        {
            false
        }
        Ty::Named(_, xs) | Ty::Tuple(xs) | Ty::Union(xs) => xs
            .iter()
            .any(|x| outside_grown(env, x, q, grown, depth + 1)),
        Ty::Fn(xs, r) => {
            xs.iter()
                .any(|(_, x)| outside_grown(env, x, q, grown, depth + 1))
                || outside_grown(env, r, q, grown, depth + 1)
        }
        Ty::Unknown | Ty::Never | Ty::Unit | Ty::Prim(_) | Ty::Var(_) => false,
    }
}

/// The interfaces an operator may go through.
const OPERATORS: &[&str] = &["Ord", "Add", "Sub", "Mul"];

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
        let mut uses: Vec<&u32> = f.targs.keys().collect();
        uses.sort();
        for n in uses {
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
                        .all(|t| !outside_grown(env, t, q, grown, 0));
                    if through {
                        continue;
                    }
                }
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
    for e in g.cycles() {
        let message = format!(
            "instantiation cycle: this call gives `{}` the type `{}`, and the generic calls lead back to it, so each round needs a copy for a larger type",
            e.param, e.given
        );
        if let Some(v) = out.get_mut(e.unit) {
            v.push(Diagnostic::error("E0251", e.at, message));
        }
    }
}
