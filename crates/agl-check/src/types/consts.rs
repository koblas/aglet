//! E0260: a constant whose initializer can reach its own value, directly,
//! through other constants, or through the bodies of the functions it
//! calls (spec section 5, "Constants"; designs 029 and 035).
//!
//! One node per constant of the package, module-level and `impl` ones
//! alike, one per function and method, and one per type a value is checked
//! against, a refinement or a record with an invariant; an edge for each
//! such check that runs, for each constant or
//! function a body names, each method a call dispatches to (every package
//! impl's, through an interface), and each function named as a value, as
//! the type pass recorded them. The check is static: a read on a branch
//! evaluation would not take counts (ruling #138). An operator's or an
//! `f` literal's implicit dispatch and a call through a function value
//! are not followed; the compile-time evaluator reports a cycle through
//! one when it meets it (decision TL-6). Each strongly connected set
//! that holds a constant and a cycle gets one E0260, at the constant that
//! closes the first such cycle a search from the constants in unit and
//! source order meets (decision CN-2); pure recursion among functions is
//! no E0260.
//!
//! E0263 uses the same graph: a constant whose initializer can reach a
//! foreign function, through the bodies of the functions it calls (spec
//! section 5, "Constants"; ruling #317). It is static too, and follows
//! interface dispatch, but not a function value: the evaluator reports a
//! foreign call through one when it meets it. The exception is a call the
//! evaluator cannot follow, a dependency's: it may call any function
//! handed to dependency code (the escaped hub). A path may pass a call
//! through a function value into a taken function only if it also passes
//! a dependency's call, before or after it: past that call the static pass
//! owns the path (decisions TL-11o, TL-11p). A path through another constant is that
//! constant's own E0263.

use super::env::fit_params;
use super::infer::{How, decode_refines};
use super::invariant::clause_of;
use super::{Def, Env, ParamId, Reach, Ty};
use crate::items::ItemKind;
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet, VecDeque};

/// At most this many constants and functions are named in the message's
/// path.
const PATH_NAMES: usize = 4;

struct Node {
    unit: usize,
    /// The `ConstDecl` or `FnDecl` node.
    decl: u32,
    /// The whole declaration, to find which node a reference is in.
    whole: Span,
    /// The name token.
    at: Span,
    name: String,
    constant: bool,
    /// A `foreign fn`: no body, so no edges of its own.
    foreign: bool,
    /// A `TypeDecl` a value is checked against: a refinement's, whose `R.of`
    /// reads the constants in its bounds and its base's (decision TL-11),
    /// or a record's with an invariant, whose clause runs at each site not
    /// proved, in the constructor as a value and in a decode (design 937).
    refine: bool,
}

/// An edge: the node reached, and the reference's span in the source's
/// unit.
type Edge = (usize, Span);

/// The calls into the escaped hub that hand a function value by what it
/// is, by unit and span.
type Handing = HashSet<(usize, u32, u32)>;

/// The taken hub and the escaped hub, the last two of `nodes`.
fn hubs(nodes: &[Node]) -> (usize, usize) {
    let escaped = nodes.len().saturating_sub(1);
    (escaped.saturating_sub(1), escaped)
}

/// Finds the cycles and pushes one E0260 per cyclic set into `out[unit]`.
/// `reach[u]` is what the type pass recorded for unit `u`.
pub(crate) fn check(env: &Env<'_>, reach: &[Vec<(Span, Reach)>], out: &mut [Vec<Diagnostic>]) {
    let mut nodes = collect(env);
    if !nodes.iter().any(|n| n.constant) {
        return;
    }
    // Two hubs, last: the taken hub stands for every function named as a
    // value, what a call through a package function value may run; the
    // escaped hub for every function handed to dependency code, what a
    // dependency's call may run (decision TL-11p). They hold no span and
    // are left out of E0260's message.
    for _ in 0..2 {
        nodes.push(Node {
            unit: usize::MAX,
            decl: 0,
            whole: Span::default(),
            at: Span::default(),
            name: String::new(),
            constant: false,
            foreign: false,
            refine: false,
        });
    }
    // A reference whose site already has a diagnostic adds no edge: a call
    // the type pass rejected must not also close a cycle (one diagnostic
    // per root cause).
    let errors: Vec<Vec<Span>> = env
        .units
        .iter()
        .zip(out.iter())
        .map(|(u, extra)| {
            u.diagnostics
                .iter()
                .chain(extra)
                .filter(|d| d.severity == agl_syntax::Severity::Error)
                .map(|d| d.span)
                .collect()
        })
        .collect();
    // An error can leave a callee untyped, so a call through one counts
    // only in a package with no error but one that changes no type: not
    // canonical (E0010; decision TL-11m). Only diagnostics emitted before
    // this pass are read.
    let open = !env
        .units
        .iter()
        .flat_map(|u| &u.diagnostics)
        .chain(out.iter().flatten())
        .any(|d| {
            d.severity == agl_syntax::Severity::Error && !agl_syntax::codes::is_format(d.code)
        });
    let index: HashMap<(usize, u32), usize> = nodes
        .iter()
        .enumerate()
        .map(|(i, c)| ((c.unit, c.decl), i))
        .collect();
    let (edges, handing) = edges(env, &nodes, &index, reach, &errors, open);
    foreign_reach(env, &nodes, &edges, &handing, out);
    let comp = components(&edges);
    // How many nodes each set holds, so a cycle is found without a scan.
    let mut sizes = vec![0usize; nodes.len()];
    for &c in &comp {
        if let Some(n) = sizes.get_mut(c) {
            *n += 1;
        }
    }
    let mut reported = vec![false; nodes.len()];
    // A depth-first search from each constant, with an explicit stack:
    // each frame is a node and the index of its next edge.
    let mut state = vec![State::New; nodes.len()];
    let mut path: Vec<usize> = Vec::new();
    // CN-2 in a build starts, and reports, only at the checked package's
    // constants; a dependency's is a node a cycle passes through (LK-33).
    let own_constant = |i: usize| nodes.get(i).is_some_and(|n| n.constant && own(env, n));
    for root in (0..nodes.len()).filter(|&i| own_constant(i)) {
        if state.get(root) != Some(&State::New) {
            continue;
        }
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        if let Some(s) = state.get_mut(root) {
            *s = State::Open;
        }
        path.push(root);
        while let Some(&(node, next)) = stack.last() {
            let Some(&(to, _)) = edges.get(node).and_then(|es| es.get(next)) else {
                if let Some(s) = state.get_mut(node) {
                    *s = State::Done;
                }
                stack.pop();
                path.pop();
                continue;
            };
            if let Some(top) = stack.last_mut() {
                top.1 += 1;
            }
            match state.get(to) {
                Some(State::New) => {
                    if let Some(s) = state.get_mut(to) {
                        *s = State::Open;
                    }
                    stack.push((to, 0));
                    path.push(to);
                }
                Some(State::Open) => {
                    if comp
                        .get(node)
                        .is_some_and(|&c| reported.get(c) == Some(&true))
                    {
                        continue;
                    }
                    // The cycle runs from `to` along the path to `node`;
                    // the constant innermost on it closes it.
                    let from = path.iter().position(|&p| p == to).unwrap_or(0);
                    let closer = path
                        .get(from..)
                        .unwrap_or_default()
                        .iter()
                        .rev()
                        .find(|&&i| own_constant(i));
                    if let Some(&closer) = closer {
                        report_once(&nodes, &edges, &comp, &mut reported, closer, out);
                    }
                }
                _ => {}
            }
        }
    }
    // A cycle through a constant that the search reached only across an
    // edge into a finished part: at the set's first constant.
    for (i, n) in nodes.iter().enumerate() {
        if n.constant && own(env, n) && cyclic(&edges, &comp, &sizes, i) {
            report_once(&nodes, &edges, &comp, &mut reported, i, out);
        }
    }
}

/// Whether `n` belongs to the package being checked, not to a dependency
/// loaded beside it (design 62).
fn own(env: &Env<'_>, n: &Node) -> bool {
    env.units.get(n.unit).is_some_and(|u| u.package == 0)
}

/// Reports constant `closer`'s cycle unless its set was reported.
fn report_once(
    nodes: &[Node],
    edges: &[Vec<Edge>],
    comp: &[usize],
    reported: &mut [bool],
    closer: usize,
    out: &mut [Vec<Diagnostic>],
) {
    let c = comp.get(closer).copied().unwrap_or(closer);
    if let Some(r) = reported.get_mut(c)
        && !*r
    {
        *r = true;
        report(nodes, edges, comp, closer, out);
    }
}

/// Every constant and function of the package, in unit and source order.
fn collect(env: &Env<'_>) -> Vec<Node> {
    let mut nodes: Vec<Node> = Vec::new();
    for (u, unit) in env.units.iter().enumerate() {
        let Some(ast) = unit.ast() else { continue };
        // The `impl` being walked and its type's name: an `impl` member
        // is named `Grid.side`. Impls do not nest.
        let mut owner: Option<(u32, &str)> = None;
        for ev in ast.tree().preorder() {
            let n = match ev {
                WalkEvent::Enter(n) => n,
                WalkEvent::Leave(n) => {
                    if owner.is_some_and(|(o, _)| o == n) {
                        owner = None;
                    }
                    continue;
                }
                _ => continue,
            };
            let constant = match ast.kind(n) {
                Some(SyntaxKind::ImplDecl) => {
                    // The type is the last one written: `impl I for T`.
                    let ty = ast
                        .nodes(n)
                        .filter(|&c| ast.kind(c) == Some(SyntaxKind::PathType))
                        .last()
                        .and_then(|t| ast.upper(t))
                        .map_or("", |t| ast.text(t));
                    owner = Some((n, ty));
                    continue;
                }
                Some(SyntaxKind::BenchDecl) => {
                    // A `@budget` value is evaluated at compile time, as a
                    // constant's initializer is (DOC-SPEC 5 rule 3): one
                    // constant per labeled argument, named by its label.
                    let args = ast
                        .attribute(n, "budget")
                        .into_iter()
                        .flat_map(|a| ast.nodes(a));
                    for arg in args {
                        let Some(t) = ast.lower(arg) else { continue };
                        nodes.push(Node {
                            unit: u,
                            decl: arg,
                            whole: ast.span(arg),
                            at: ast.token_span(t),
                            name: ast.text(t).to_string(),
                            constant: true,
                            foreign: false,
                            refine: false,
                        });
                    }
                    continue;
                }
                Some(SyntaxKind::ConstDecl) => (true, false),
                Some(SyntaxKind::FnDecl) => (false, false),
                Some(SyntaxKind::ForeignDecl) if ast.has_keyword(n, agl_syntax::Keyword::Fn) => {
                    (false, true)
                }
                Some(SyntaxKind::TypeDecl) => {
                    if (ast.node_of(n, SyntaxKind::RefineDef).is_some()
                        || clause_of(&ast, n).is_some())
                        && let Some(t) = ast.upper(n)
                    {
                        nodes.push(Node {
                            unit: u,
                            decl: n,
                            whole: ast.span(n),
                            at: ast.token_span(t),
                            name: ast.text(t).to_string(),
                            constant: false,
                            foreign: false,
                            refine: true,
                        });
                    }
                    continue;
                }
                _ => continue,
            };
            let (constant, foreign) = constant;
            let Some(t) = ast.lower(n) else { continue };
            let name = match owner {
                Some((_, ty)) if !ty.is_empty() => format!("{ty}.{}", ast.text(t)),
                _ => ast.text(t).to_string(),
            };
            nodes.push(Node {
                unit: u,
                decl: n,
                whole: ast.span(n),
                at: ast.token_span(t),
                name,
                constant,
                foreign,
                refine: false,
            });
        }
    }
    nodes
}

/// Each node's edges, in source order, and the unit and span of each edge
/// into the escaped hub whose call hands a package function value by what
/// it is, for E0263's message. `open`: whether an escaped call that is not
/// `ungated` counts (decision TL-11m).
fn edges(
    env: &Env<'_>,
    nodes: &[Node],
    index: &HashMap<(usize, u32), usize>,
    reach: &[Vec<(Span, Reach)>],
    errors: &[Vec<Span>],
    open: bool,
) -> (Vec<Vec<Edge>>, Handing) {
    let (hub, escaped_hub) = hubs(nodes);
    let mut edges: Vec<Vec<Edge>> = nodes.iter().map(|_| Vec::new()).collect();
    let mut handing: Handing = HashSet::new();
    let mut taken: Vec<usize> = Vec::new();
    // The escaped set, and whether a value of function type escaped: then
    // every function taken as a value is in it (decision TL-11p).
    let mut escaped: Vec<usize> = Vec::new();
    let mut escaped_all = false;
    let mut taken_refines: Vec<usize> = Vec::new();
    // The type parameters each node's own decodes hold, and the generic
    // instances each names (decision TL-11e).
    let mut decodes: Vec<Decodes> = nodes.iter().map(|_| HashMap::new()).collect();
    let mut instances: Vec<Instance> = Vec::new();
    // `D(f)`: the bound calls on its type parameters each node's own body
    // makes (decision TL-11j).
    let mut dispatch: Vec<Vec<Dispatch>> = nodes.iter().map(|_| Vec::new()).collect();
    for (u, sites) in reach.iter().enumerate() {
        let errs = errors.get(u).map(Vec::as_slice).unwrap_or_default();
        // A function named rather than called is recorded as an item and
        // as taken at the same span: only the call counts as running it.
        let taken_at: std::collections::HashSet<(u32, u32)> = sites
            .iter()
            .filter(|(_, r)| matches!(r, Reach::Taken(_)))
            .map(|(s, _)| (s.start, s.end))
            .collect();
        for (span, r) in sites {
            if errs
                .iter()
                .any(|e| span.start <= e.start && e.end <= span.end)
            {
                continue;
            }
            let tos: Vec<usize> = match r {
                Reach::Item(it)
                    if it.kind == ItemKind::Const
                        || (matches!(it.kind, ItemKind::Fn | ItemKind::Foreign)
                            && !taken_at.contains(&(span.start, span.end))) =>
                {
                    index
                        .get(&(it.unit, it.node))
                        .copied()
                        .into_iter()
                        .collect()
                }
                // Naming a function runs nothing; a call through a
                // function value may run it (decision TL-6).
                Reach::Taken(it) => {
                    taken.extend(index.get(&(it.unit, it.node)));
                    continue;
                }
                Reach::ValueCall => vec![hub],
                Reach::EscapeCall { hands, ungated } if open || *ungated => {
                    if *hands {
                        handing.insert((u, span.start, span.end));
                    }
                    vec![escaped_hub]
                }
                Reach::EscapeCall { .. } => continue,
                Reach::Escaped { item, gated } => {
                    if open || !gated {
                        escaped.extend(index.get(&(item.unit, item.node)));
                    }
                    continue;
                }
                Reach::EscapedAll { gated } => {
                    escaped_all |= open || !gated;
                    continue;
                }
                // `R.of` reads `R`'s bounds; taken as a value, a call
                // through a function value may run it (decision TL-6).
                Reach::Refine { unit, decl, taken } => {
                    let to = index.get(&(*unit, *decl)).copied();
                    if *taken {
                        taken_refines.extend(to);
                        continue;
                    }
                    to.into_iter().collect()
                }
                // A call through a function value may run a constructor that
                // is named as one, and so its type's clause.
                Reach::Record { unit, decl, how } => {
                    let to = index.get(&(*unit, *decl)).copied();
                    if *how == How::Taken {
                        taken_refines.extend(to);
                        continue;
                    }
                    to.into_iter().collect()
                }
                // A member named as a value (`H.make`) runs only through a
                // call through a function value (decision TL-11k).
                Reach::Method {
                    iface,
                    member,
                    taken: named,
                } => {
                    let tos = crate::api::graph::methods_of(env, iface, member)
                        .into_iter()
                        .filter_map(|k| index.get(&k).copied());
                    if *named {
                        taken.extend(tos);
                        continue;
                    }
                    tos.collect()
                }
                Reach::DecodeParam(p) => {
                    if let Some(from) = holder(nodes, u, *span)
                        && let Some(ps) = decodes.get_mut(from)
                    {
                        ps.insert(p.clone(), false);
                    }
                    continue;
                }
                Reach::Instance {
                    callee,
                    targs,
                    taken,
                } => {
                    if let Some(from) = holder(nodes, u, *span)
                        && let Some(&callee) = index.get(&(callee.unit, callee.node))
                    {
                        instances.push(Instance {
                            from,
                            callee,
                            span: *span,
                            taken: *taken,
                            args: targs
                                .iter()
                                .map(|(p, t)| InstanceArg::new(env, p.clone(), t.clone()))
                                .collect(),
                        });
                    }
                    continue;
                }
                Reach::BoundDispatch {
                    param,
                    iface,
                    member,
                    taken,
                } => {
                    let site = (param.clone(), iface.clone(), member.clone(), *taken);
                    if let Some(from) = holder(nodes, u, *span)
                        && let Some(ds) = dispatch.get_mut(from)
                        && !ds.contains(&site)
                    {
                        ds.push(site);
                    }
                    continue;
                }
                _ => continue,
            };
            let Some(from) = holder(nodes, u, *span) else {
                continue;
            };
            if let Some(es) = edges.get_mut(from) {
                es.extend(tos.into_iter().map(|to| (to, *span)));
            }
        }
    }
    dispatch_instances(&mut instances, &mut dispatch, |t, iface, member| {
        let (k, binds) = dispatched(env, index, t, iface, member)?;
        let args = binds.into_iter().map(|(q, t)| InstanceArg::new(env, q, t));
        Some((k, args.collect()))
    });
    instance_edges(&instances, decodes, index, &mut edges, &mut taken_refines);
    taken.extend(taken_refines);
    taken.sort_unstable();
    taken.dedup();
    refine_edges(env, nodes, index, &mut edges);
    if escaped_all {
        escaped.extend(&taken);
    }
    escaped.sort_unstable();
    escaped.dedup();
    if let Some(es) = edges.get_mut(escaped_hub) {
        es.extend(escaped.into_iter().map(|to| (to, Span::default())));
    }
    if let Some(es) = edges.get_mut(hub) {
        es.extend(taken.into_iter().map(|to| (to, Span::default())));
    }
    // In source order; of two calls that start together, the outer first.
    for es in &mut edges {
        es.sort_by_key(|(_, s)| (s.start, std::cmp::Reverse(s.end)));
    }
    (edges, handing)
}

/// An instance of a package generic function, named in node `from`'s
/// body at `span`.
struct Instance {
    from: usize,
    /// The function's node.
    callee: usize,
    span: Span,
    /// Named as a value rather than called.
    taken: bool,
    args: Vec<InstanceArg>,
}

/// A type argument of an [`Instance`]: its parameter, and what a decode
/// of it reaches: refinements and records with an invariant, by
/// declaration, and type parameters of the instance's holder.
struct InstanceArg {
    param: ParamId,
    refines: Vec<(usize, u32)>,
    params: Vec<ParamId>,
    /// The argument's settled type.
    ty: Ty,
}

impl InstanceArg {
    fn new(env: &Env<'_>, param: ParamId, ty: Ty) -> Self {
        let mut held = decode_refines(env, ty.clone());
        let records = held.records.iter().filter_map(|t| env.invariant(t));
        held.refines.extend(records.map(|i| (i.unit, i.decl)));
        InstanceArg {
            param,
            refines: held.refines,
            params: held.params,
            ty,
        }
    }
}

/// A call of an interface's member through a bound on a type parameter
/// of the node making it: the parameter, the interface, the member, and
/// whether it is taken: named as a value, by the node or on the way to
/// it, so only a call through a function value may run it (TL-6).
type Dispatch = (ParamId, Def, String, bool);

/// What tells two instances apart: holder, callee, arguments and whether
/// it is taken.
type InstanceKey = (usize, usize, Vec<(ParamId, Ty)>, bool);

fn instance_key(inst: &Instance) -> InstanceKey {
    let args = inst.args.iter().map(|a| (a.param.clone(), a.ty.clone()));
    (inst.from, inst.callee, args.collect(), inst.taken)
}

/// Adds the impl methods a call through a bound runs, as instances
/// (decision TL-11j). `dispatch[f]` starts as `D(f)`, the bound calls
/// `f`'s own body makes. For an instance of `g` in `f` and each
/// `(p, iface, member)` in `D(g)`, with the instance's argument `A` for
/// `p`: a parameter `q` of `f` puts `(q, iface, member)` in `D(f)`, and
/// the instances of `f` are revisited; any other `A` adds an instance in
/// `f` of the method of the impl of `iface` that applies to `A`, at the
/// impl's parameters `A` fixes. Either is taken when the instance or the
/// `D(g)` entry is. Added instances are visited in turn; one equal to an
/// instance already present is dropped. `resolve(A, iface, member)` is
/// the impl method's node and its arguments ([`dispatched`]).
fn dispatch_instances(
    instances: &mut Vec<Instance>,
    dispatch: &mut [Vec<Dispatch>],
    resolve: impl Fn(&Ty, &Def, &str) -> Option<(usize, Vec<InstanceArg>)>,
) {
    if dispatch.iter().all(Vec::is_empty) {
        return;
    }
    let mut by_callee: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut seen: HashSet<InstanceKey> = HashSet::new();
    for (i, inst) in instances.iter().enumerate() {
        by_callee.entry(inst.callee).or_default().push(i);
        seen.insert(instance_key(inst));
    }
    let mut queue: VecDeque<usize> = (0..instances.len()).collect();
    while let Some(i) = queue.pop_front() {
        let Some(inst) = instances.get(i) else {
            continue;
        };
        let (from, span) = (inst.from, inst.span);
        let mut lifted: Vec<Dispatch> = Vec::new();
        let mut added: Vec<Instance> = Vec::new();
        for (p, iface, member, d_taken) in dispatch.get(inst.callee).into_iter().flatten() {
            let Some(arg) = inst.args.iter().find(|a| &a.param == p) else {
                continue;
            };
            // Taken when either the instance or the dispatch is named as a
            // value rather than called (decision TL-6).
            let taken = inst.taken || *d_taken;
            if let Ty::Param(q) = &arg.ty {
                lifted.push((q.clone(), iface.clone(), member.clone(), taken));
                continue;
            }
            let Some((callee, args)) = resolve(&arg.ty, iface, member) else {
                continue;
            };
            added.push(Instance {
                from,
                callee,
                span,
                taken,
                args,
            });
        }
        let mut grown = false;
        if let Some(own) = dispatch.get_mut(from) {
            for d in lifted {
                if !own.contains(&d) {
                    own.push(d);
                    grown = true;
                }
            }
        }
        if grown && let Some(users) = by_callee.get(&from) {
            queue.extend(users.iter().copied());
        }
        for inst in added {
            if seen.insert(instance_key(&inst)) {
                let at = instances.len();
                by_callee.entry(inst.callee).or_default().push(at);
                instances.push(inst);
                queue.push_back(at);
            }
        }
    }
}

/// The node of `member` of the package impl of `iface` that applies to
/// `t`, and the type each of the impl's parameters stands for, matched
/// against `t` or the refinement base the impl was found for.
fn dispatched(
    env: &Env<'_>,
    index: &HashMap<(usize, u32), usize>,
    t: &Ty,
    iface: &Def,
    member: &str,
) -> Option<(usize, Vec<(ParamId, Ty)>)> {
    let e = env.impl_for(t, iface)?;
    let it = e.methods.get(member)?;
    let k = index.get(&(it.unit, it.node)).copied()?;
    env.levels(t).find_map(|level| {
        let mut binds = Vec::new();
        fit_params(&e.target, e.node, &level, &mut binds).then_some((k, binds))
    })
}

/// `P(f)`: each type parameter whose argument a decode in `f`, or in what
/// `f` instantiates, reaches, and whether only through a taken instance
/// on the way: named as a value, so only a call through a function value
/// runs it (decision TL-11k). A direct entry beats a taken one.
type Decodes = HashMap<ParamId, bool>;

/// The edges generic instances add (decision TL-11e). `P(f)` starts at
/// `decodes[f]` and grows to a fixpoint: an instance of `g` in `f` adds,
/// for each `p ↦ t` in `P(g)`, the parameters a decode of `p`'s argument
/// reaches, taken when `t` or the instance is. Then each instance
/// reaches each refinement a decode of such an argument reaches; a taken
/// one through the value-call hub (`taken`), as a call through a
/// function value may run it (TL-6, TL-11k).
fn instance_edges(
    instances: &[Instance],
    mut decodes: Vec<Decodes>,
    index: &HashMap<(usize, u32), usize>,
    edges: &mut [Vec<Edge>],
    taken: &mut Vec<usize>,
) {
    if instances.is_empty() {
        return;
    }
    grow_decodes(instances, &mut decodes);
    for inst in instances {
        let Some(of_callee) = decodes.get(inst.callee) else {
            continue;
        };
        for a in &inst.args {
            let Some(&t) = of_callee.get(&a.param) else {
                continue;
            };
            let tos = a.refines.iter().filter_map(|r| index.get(r).copied());
            if inst.taken || t {
                taken.extend(tos);
            } else if let Some(es) = edges.get_mut(inst.from) {
                es.extend(tos.map(|to| (to, inst.span)));
            }
        }
    }
}

/// Grows each `decodes[f]` to `P(f)` ([`instance_edges`]) with a
/// worklist: an instance is revisited only when its callee's set gains
/// an entry or an entry goes from taken to direct, so the work is linear
/// in the instances times the parameters each set gains, whatever order
/// they come in (#430).
fn grow_decodes(instances: &[Instance], decodes: &mut [Decodes]) {
    let mut by_callee: HashMap<usize, Vec<usize>> = HashMap::new();
    for (i, inst) in instances.iter().enumerate() {
        by_callee.entry(inst.callee).or_default().push(i);
    }
    let mut queue: Vec<usize> = (0..instances.len()).collect();
    while let Some(i) = queue.pop() {
        let Some(inst) = instances.get(i) else {
            continue;
        };
        let adds: Vec<(ParamId, bool)> = match decodes.get(inst.callee) {
            Some(of_callee) => inst
                .args
                .iter()
                .filter_map(|a| Some((a, *of_callee.get(&a.param)?)))
                .flat_map(|(a, t)| {
                    let t = t || inst.taken;
                    a.params.iter().map(move |q| (q.clone(), t))
                })
                .collect(),
            None => continue,
        };
        let mut grown = false;
        if let Some(own) = decodes.get_mut(inst.from) {
            for (q, t) in adds {
                grown |= join_decode(own, q, t);
            }
        }
        if grown && let Some(users) = by_callee.get(&inst.from) {
            queue.extend(users.iter().copied());
        }
    }
}

/// Adds `q ↦ taken` to `own`; whether it changed: `q` is new, or was
/// taken and is now reached directly.
fn join_decode(own: &mut Decodes, q: ParamId, taken: bool) -> bool {
    match own.get_mut(&q) {
        Some(t) if *t && !taken => {
            *t = false;
            true
        }
        Some(_) => false,
        None => {
            own.insert(q, taken);
            true
        }
    }
}

/// E0263 at each constant whose initializer reaches a foreign function
/// through function bodies, or through a call the evaluator cannot follow:
/// a dependency's, into the escaped hub. A way may pass a call through a
/// package function value, into the taken hub, only if it also passes the
/// escaped hub, before or after it: the evaluator follows a value call
/// itself until it stops at dependency code (decision TL-11p). One walk
/// back from the foreign functions ([`Ways`]) marks each function that
/// reaches one and the next step on its way, so the cost is linear in the
/// graph however many constants there are. `handing`:
/// the unit and span of each escaped call that hands a function value by
/// what it is.
fn foreign_reach(
    env: &Env<'_>,
    nodes: &[Node],
    edges: &[Vec<Edge>],
    handing: &Handing,
    out: &mut [Vec<Diagnostic>],
) {
    if !nodes.iter().any(|n| n.foreign) {
        return;
    }
    let ways = Ways::walk(nodes, edges);
    // Only the checked package's constants: a dependency's are judged in
    // its own run (decision LK-33).
    for c in nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.constant && own(env, n))
    {
        let (i, node) = c;
        // The constant's first reference, in source order, that leads to
        // foreign code, and the leg of the way it counts on.
        let Some((first, leg, at)) = edges.get(i).into_iter().flatten().find_map(|&(to, at)| {
            let leg = ways
                .counted(to)
                .filter(|_| nodes.get(to).is_some_and(|n| !n.constant))?;
            Some((to, leg, at))
        }) else {
            continue;
        };
        // Each step, and whether the reference into it, made by node
        // `from`, hands a function value by what it is.
        let hands = |from: usize, s: Span| {
            nodes
                .get(from)
                .is_some_and(|f| handing.contains(&(f.unit, s.start, s.end)))
        };
        // The way follows the leg that counted.
        let mut path = vec![(first, hands(i, at))];
        let mut step = (first, leg);
        while let Some(&Some((to, leg, s))) = ways.next.get(Ways::slot(step.0, step.1)) {
            path.push((to, hands(step.0, s)));
            step = (to, leg);
            if path.len() > ways.next.len() {
                break;
            }
        }
        let ast = env.units.get(node.unit).and_then(|u| u.ast());
        // A `@budget` argument: its value is not a constant (rule 3).
        let budget = ast
            .as_ref()
            .is_some_and(|ast| ast.kind(node.decl) == Some(SyntaxKind::AttrArg));
        let (code, message) = if budget {
            (
                "call-attribute-arguments-mismatch",
                format!(
                    "the `@budget` value `{}:` must be a constant, evaluated at compile time, where no foreign code runs: it {}",
                    node.name,
                    foreign_path(nodes, &path),
                ),
            )
        } else {
            (
                "type-constant-foreign-forbidden",
                format!(
                    "the constant `{}` is evaluated at compile time, where no foreign code runs: its initializer {}",
                    node.name,
                    foreign_path(nodes, &path),
                ),
            )
        };
        let span = ast
            .and_then(|ast| {
                let value = if budget {
                    ast.nodes(node.decl).next()
                } else {
                    crate::lower::const_value(&ast, node.decl)
                };
                value.map(|v| ast.span(v))
            })
            .unwrap_or(node.at);
        let mut d = Diagnostic::error(code, span, message);
        d.related.push(Related {
            span: at,
            message: "the call that leads to foreign code".to_string(),
        });
        if let Some(v) = out.get_mut(node.unit) {
            v.push(d);
        }
    }
}

/// How much of the hubs a way from a node to a foreign function passes,
/// for [`Ways`]: neither (`Direct`), the taken hub but not the escaped one
/// (`Owed`), or the escaped hub (`Seen`). An `Owed` way is the evaluator's
/// to follow, so a constant never counts on one (decision TL-11p).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Leg {
    Direct,
    Owed,
    Seen,
}

/// [`foreign_reach`]'s walk back from the foreign functions, over each
/// node and [`Leg`]. The way never passes through a constant or a foreign
/// function.
struct Ways {
    /// By [`Ways::slot`]: the node and leg after this one on a shortest
    /// way to a foreign function, and the span of the reference that takes
    /// it there.
    next: Vec<Option<(usize, Leg, Span)>>,
    /// By [`Ways::slot`]: how many steps that way takes, once reached.
    dist: Vec<Option<usize>>,
}

impl Ways {
    fn slot(node: usize, leg: Leg) -> usize {
        let leg = match leg {
            Leg::Direct => 0,
            Leg::Owed => 1,
            Leg::Seen => 2,
        };
        node.saturating_mul(3).saturating_add(leg)
    }

    /// Marks every node and leg the foreign functions lead back to,
    /// breadth first.
    fn walk(nodes: &[Node], edges: &[Vec<Edge>]) -> Self {
        let (taken_hub, escaped_hub) = hubs(nodes);
        let mut back: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (from, es) in edges.iter().enumerate() {
            for &(to, _) in es {
                if let Some(b) = back.get_mut(to) {
                    b.push(from);
                }
            }
        }
        let slots = Self::slot(nodes.len(), Leg::Direct);
        let mut ways = Ways {
            next: vec![None; slots],
            dist: vec![None; slots],
        };
        let mut queue: VecDeque<(usize, Leg)> = VecDeque::new();
        for (i, _) in nodes.iter().enumerate().filter(|(_, n)| n.foreign) {
            if let Some(d) = ways.dist.get_mut(Self::slot(i, Leg::Direct)) {
                *d = Some(0);
                queue.push_back((i, Leg::Direct));
            }
        }
        while let Some((n, leg)) = queue.pop_front() {
            let d = ways.dist.get(Self::slot(n, leg)).copied().flatten();
            for &p in back.get(n).map(Vec::as_slice).unwrap_or_default() {
                if !nodes.get(p).is_some_and(|x| !x.constant && !x.foreign) {
                    continue;
                }
                // A dependency's call settles the way; a value call owes
                // one unless the way already passed one.
                let into = match leg {
                    _ if p == escaped_hub => Leg::Seen,
                    Leg::Direct if p == taken_hub => Leg::Owed,
                    other => other,
                };
                let k = Self::slot(p, into);
                if ways.dist.get(k) != Some(&None) {
                    continue;
                }
                let span = (edges.get(p))
                    .and_then(|es| es.iter().find(|&&(to, _)| to == n))
                    .map_or(Span::default(), |&(_, s)| s);
                if let (Some(dp), Some(x)) = (ways.dist.get_mut(k), ways.next.get_mut(k)) {
                    *dp = Some(d.unwrap_or(0).saturating_add(1));
                    *x = Some((n, leg, span));
                }
                queue.push_back((p, into));
            }
        }
        ways
    }

    /// The leg a reference to `node` counts on: the shorter of `Direct`
    /// and `Seen`, `Direct` on a tie; never `Owed`.
    fn counted(&self, node: usize) -> Option<Leg> {
        [Leg::Direct, Leg::Seen]
            .into_iter()
            .filter_map(|l| Some((self.dist.get(Self::slot(node, l)).copied().flatten()?, l)))
            .min_by_key(|&(d, _)| d)
            .map(|(_, l)| l)
    }
}

/// The way from a constant's initializer along `path` to the foreign
/// function it ends at, for E0263's message: each step, and whether the
/// reference into it hands a function value by what it is. The taken hub
/// is a call through a function value, which may be what follows it; the
/// escaped hub a call of a dependency, which may call what follows it
/// (decision TL-11p). At most [`PATH_NAMES`] functions are named before
/// the foreign one.
fn foreign_path(nodes: &[Node], path: &[(usize, bool)]) -> String {
    let (taken_hub, escaped_hub) = hubs(nodes);
    let is_hub = |k: usize| k == taken_hub || k == escaped_hub;
    let name = |k: usize| nodes.get(k).map_or("?", |n| n.name.as_str());
    // How a step after `before` reads: its verb, and what follows its name.
    let lead = |before: Option<&(usize, bool)>| match before {
        Some(&(k, _)) if k == taken_hub => ("may be", ""),
        Some(&(k, false)) if k == escaped_hub => {
            ("may call", ", a function handed to dependency code")
        }
        Some(&(k, true)) if k == escaped_hub => ("may call", ""),
        _ => ("calls", ""),
    };
    let before = |i: usize| i.checked_sub(1).and_then(|j| path.get(j));
    let (&(last, _), via) = match path.split_last() {
        Some(split) => split,
        None => return String::new(),
    };
    let mut text = String::new();
    let mut named = 0;
    let mut more = false;
    // A hub left out of the cut still decides how the last step reads.
    let mut hub_cut = None;
    for (i, step) in via.iter().enumerate() {
        let k = step.0;
        if is_hub(k) {
            let cut = (via.get(i + 1..).unwrap_or_default())
                .iter()
                .any(|&(j, _)| !is_hub(j));
            if named < PATH_NAMES || !(cut || more) {
                text.push_str(match *step {
                    (k, _) if k == taken_hub => "calls a function value, which ",
                    (_, true) => "hands a function value to a dependency, which ",
                    (_, false) => "calls a dependency, which ",
                });
            } else {
                hub_cut = Some(step);
            }
        } else if named < PATH_NAMES {
            named += 1;
            let (verb, then) = match lead(before(i)) {
                ("calls", then) if nodes.get(k).is_some_and(|n| n.refine) => {
                    ("checks a value against", then)
                }
                lead => lead,
            };
            text.push_str(&format!("{verb} `{}`{then}, which ", name(k)));
        } else {
            more = true;
        }
    }
    if more {
        text.push_str("…, which ");
    }
    let (verb, then) = match hub_cut {
        Some(step) => lead(Some(step)),
        None => lead(before(via.len())),
    };
    text.push_str(&format!(
        "{verb} the foreign function `{}`{then}",
        name(last)
    ));
    text
}

/// Each refinement node's edges: to each constant (`cap`, `Gate.most`)
/// and function its bounds name, and to its base's
/// node when the base is a package refinement.
fn refine_edges(
    env: &Env<'_>,
    nodes: &[Node],
    index: &HashMap<(usize, u32), usize>,
    edges: &mut [Vec<Edge>],
) {
    for (i, node) in nodes.iter().enumerate().filter(|(_, n)| n.refine) {
        let Some(ast) = env.ast(node.unit) else {
            continue;
        };
        let Some(rd) = ast.node_of(node.decl, SyntaxKind::RefineDef) else {
            continue;
        };
        let mut tos: Vec<Edge> = Vec::new();
        let mut work: Vec<u32> = ast.nodes(rd).collect();
        while let Some(n) = work.pop() {
            work.extend(ast.nodes(n));
            let found = bound_item(env, &ast, node.unit, n);
            // A constant read, or a function a call in the bound runs; a
            // function named as a value is followed too, as running it.
            if let Some(it) = found.filter(|it| matches!(it.kind, ItemKind::Const | ItemKind::Fn))
                && let Some(&to) = index.get(&(it.unit, it.node))
            {
                tos.push((to, ast.span(n)));
            }
        }
        // The base: `R.of` checks every level below too.
        if let Some(b) = crate::lower::refine_base(&ast, rd) {
            let t = env.lower(&env.decl_scope(node.unit, node.decl), b);
            if let Ty::Named(Def::Pkg { module, name }, _) = &t
                && env.refinement_base(&t).is_some()
                && let Some(key) = env.type_decl(*module, name)
                && let Some(&to) = index.get(&key)
            {
                tos.push((to, ast.span(b)));
            }
        }
        if let Some(es) = edges.get_mut(i) {
            es.extend(tos);
        }
    }
}

/// The item expression `n` of `unit` names in a refinement bound or a
/// constant's initializer: an item of the module (`cap`), an `impl`
/// member through a path `Type.name`, or an item of an imported package
/// module `m.cap` ([`bound_path`]).
pub(crate) fn bound_item<'a>(
    env: &Env<'a>,
    ast: &crate::syntax::Ast<'_>,
    unit: usize,
    n: u32,
) -> Option<&'a crate::items::Item> {
    let module = env.module_of(unit)?;
    match ast.kind(n)? {
        SyntaxKind::NameExpr => ast
            .lower(n)
            .and_then(|t| env.table(module)?.lower.get(ast.text(t))),
        SyntaxKind::FieldExpr => bound_path(env, ast, unit, module, n),
        _ => None,
    }
}

/// The item a path in a bound names: an `impl` member of a type of this
/// module (`Gate.most`), or an item of the package module a qualifier of
/// `unit` imports (`limits.cap`).
fn bound_path<'a>(
    env: &Env<'a>,
    ast: &crate::syntax::Ast<'_>,
    unit: usize,
    module: usize,
    n: u32,
) -> Option<&'a crate::items::Item> {
    let q = ast
        .nodes(n)
        .next()
        .filter(|&q| ast.kind(q) == Some(SyntaxKind::NameExpr))?;
    let name = ast.text(ast.lower(n)?);
    if let Some(ty) = ast.upper(q) {
        return env.table(module)?.methods.get(ast.text(ty))?.get(name);
    }
    let qual = ast.text(ast.lower(q)?);
    if env.table(module)?.lower.contains_key(qual) {
        return None;
    }
    match env.import(unit, qual)? {
        crate::imports::Target::Module(m) => env.table(m)?.lower.get(name),
        _ => None,
    }
}

/// The type of the std constant expression `n` of `unit` names in a
/// bound, through a qualifier that imports a std module (`math.pi`).
pub(crate) fn bound_std_constant<'a>(
    env: &'a Env<'_>,
    ast: &crate::syntax::Ast<'_>,
    unit: usize,
    n: u32,
) -> Option<&'a Ty> {
    if ast.kind(n)? != SyntaxKind::FieldExpr {
        return None;
    }
    let q = ast
        .nodes(n)
        .next()
        .filter(|&q| ast.kind(q) == Some(SyntaxKind::NameExpr))?;
    let qual = ast.text(ast.lower(q)?);
    let module = env.module_of(unit)?;
    if env.table(module)?.lower.contains_key(qual) {
        return None;
    }
    match env.import(unit, qual)? {
        crate::imports::Target::Std(sm) => env.std.constant(sm.name, ast.text(ast.lower(n)?)),
        _ => None,
    }
}

/// The node of unit `u` whose declaration holds `span`. `nodes` is in
/// unit and source order, and declarations do not nest.
fn holder(nodes: &[Node], u: usize, span: Span) -> Option<usize> {
    let i = nodes.partition_point(|c| (c.unit, c.whole.start) <= (u, span.start));
    let i = i.checked_sub(1)?;
    let c = nodes.get(i)?;
    (c.unit == u && span.end <= c.whole.end).then_some(i)
}

/// Whether node `i` lies on a cycle: its set has another node, or it
/// reaches itself.
fn cyclic(edges: &[Vec<Edge>], comp: &[usize], sizes: &[usize], i: usize) -> bool {
    let c = comp.get(i).copied().unwrap_or(i);
    sizes.get(c).is_some_and(|&n| n > 1)
        || edges
            .get(i)
            .is_some_and(|es| es.iter().any(|&(to, _)| to == i))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    New,
    Open,
    Done,
}

/// The shortest way from `closer` back to itself inside its set, as the
/// nodes after `closer` (ending with it) and the span of `closer`'s own
/// reference that starts it.
fn cycle_from(edges: &[Vec<Edge>], comp: &[usize], closer: usize) -> Option<(Vec<usize>, Span)> {
    let set = comp.get(closer).copied()?;
    let mut parent: HashMap<usize, (usize, Span)> = HashMap::new();
    let mut queue: VecDeque<usize> = VecDeque::from([closer]);
    while let Some(n) = queue.pop_front() {
        for &(to, span) in edges.get(n)? {
            if comp.get(to) != Some(&set) {
                continue;
            }
            if to == closer {
                // Walk back to `closer`; `first` ends as its own edge.
                let mut links = Vec::new();
                let (mut at, mut first) = (n, span);
                while at != closer {
                    links.push(at);
                    let &(p, s) = parent.get(&at)?;
                    first = s;
                    at = p;
                }
                links.reverse();
                links.push(closer);
                return Some((links, first));
            }
            if let std::collections::hash_map::Entry::Vacant(e) = parent.entry(to) {
                e.insert((n, span));
                queue.push_back(to);
            }
        }
    }
    None
}

/// The diagnostic at constant `closer`, naming its way back to itself.
fn report(
    nodes: &[Node],
    edges: &[Vec<Edge>],
    comp: &[usize],
    closer: usize,
    out: &mut [Vec<Diagnostic>],
) {
    let Some(c) = nodes.get(closer) else { return };
    let Some((links, first)) = cycle_from(edges, comp, closer) else {
        return;
    };
    let (taken_hub, escaped_hub) = hubs(nodes);
    let links: Vec<usize> = (links.into_iter())
        .filter(|&i| i != taken_hub && i != escaped_hub)
        .collect();
    let step = |i: &usize| match nodes.get(*i) {
        Some(n) if n.constant => format!("reads `{}`", n.name),
        Some(n) if n.refine => format!("checks a value against `{}`", n.name),
        Some(n) => format!("calls `{}`", n.name),
        None => "reads `?`".to_string(),
    };
    let message = match links.as_slice() {
        [only] if *only == closer => format!(
            "the constant `{}` needs its own value: its initializer reads `{}` itself",
            c.name, c.name
        ),
        _ => {
            // `links` ends at `closer`, which the message names last.
            let before = links.len().saturating_sub(1);
            let named: Vec<String> = links
                .iter()
                .take(before.min(PATH_NAMES))
                .map(step)
                .collect();
            let more = if before > PATH_NAMES { ", …" } else { "" };
            format!(
                "the constant `{}` needs its own value: its initializer {}{more}, which reads `{}`",
                c.name,
                named.join(", which "),
                c.name
            )
        }
    };
    let mut d = Diagnostic::error("type-constant-cycle-forbidden", c.at, message);
    d.related.push(Related {
        span: first,
        message: "the reference that closes the cycle".to_string(),
    });
    if let Some(v) = out.get_mut(c.unit) {
        v.push(d);
    }
}

/// The strongly connected component of each node, by Tarjan's algorithm
/// with an explicit stack: `comp[i]` is the lowest-numbered root found.
pub(crate) fn components<T>(edges: &[Vec<(usize, T)>]) -> Vec<usize> {
    let n = edges.len();
    let mut index = vec![usize::MAX; n];
    let mut low = vec![0; n];
    let mut on = vec![false; n];
    let mut comp: Vec<usize> = (0..n).collect();
    let mut stack: Vec<usize> = Vec::new();
    let mut counter = 0;
    for root in 0..n {
        if index.get(root) != Some(&usize::MAX) {
            continue;
        }
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&(v, e)) = work.last() {
            if e == 0 && index.get(v) == Some(&usize::MAX) {
                if let (Some(i), Some(l)) = (index.get_mut(v), low.get_mut(v)) {
                    *i = counter;
                    *l = counter;
                }
                counter += 1;
                stack.push(v);
                if let Some(o) = on.get_mut(v) {
                    *o = true;
                }
            }
            if let Some(&(w, _)) = edges.get(v).and_then(|es| es.get(e)) {
                if let Some(top) = work.last_mut() {
                    top.1 += 1;
                }
                if index.get(w) == Some(&usize::MAX) {
                    work.push((w, 0));
                } else if on.get(w) == Some(&true) {
                    let iw = index.get(w).copied().unwrap_or(0);
                    if let Some(l) = low.get_mut(v) {
                        *l = (*l).min(iw);
                    }
                }
                continue;
            }
            work.pop();
            let lv = low.get(v).copied().unwrap_or(0);
            if let Some(&(p, _)) = work.last()
                && let Some(lp) = low.get_mut(p)
            {
                *lp = (*lp).min(lv);
            }
            if Some(&lv) == index.get(v) {
                while let Some(w) = stack.pop() {
                    if let Some(o) = on.get_mut(w) {
                        *o = false;
                    }
                    if let Some(c) = comp.get_mut(w) {
                        *c = v;
                    }
                    if w == v {
                        break;
                    }
                }
            }
        }
    }
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph(es: &[&[usize]]) -> Vec<Vec<(usize, Span)>> {
        es.iter()
            .map(|tos| tos.iter().map(|&t| (t, Span::default())).collect())
            .collect()
    }

    /// Steps of a path, each reached by a call that hands a function value.
    fn handed(ks: &[usize]) -> Vec<(usize, bool)> {
        ks.iter().map(|&k| (k, true)).collect()
    }

    /// Functions named `f0`, `f1`, … and, last, the taken and escaped hubs.
    fn named(n: usize) -> Vec<Node> {
        let node = |name: String| Node {
            unit: 0,
            decl: 0,
            whole: Span::default(),
            at: Span::default(),
            name,
            constant: false,
            foreign: false,
            refine: false,
        };
        let mut nodes: Vec<Node> = (0..n).map(|i| node(format!("f{i}"))).collect();
        nodes.push(node(String::new()));
        nodes.push(node(String::new()));
        nodes
    }

    #[test]
    fn a_foreign_path_names_the_hand_over_and_what_may_follow() {
        let nodes = named(8);
        let hub = 9;
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, hub, 1, 2])),
            "calls `f0`, which hands a function value to a dependency, which may call `f1`, which calls the foreign function `f2`"
        );
        assert_eq!(
            foreign_path(&nodes, &handed(&[hub, 2])),
            "hands a function value to a dependency, which may call the foreign function `f2`"
        );
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, 1, 2])),
            "calls `f0`, which calls `f1`, which calls the foreign function `f2`"
        );
    }

    #[test]
    fn a_foreign_path_through_a_value_call_and_a_dependency_call() {
        let nodes = named(8);
        let (taken, escaped) = (8, 9);
        let path = [
            (0, false),
            (taken, false),
            (1, false),
            (escaped, false),
            (2, false),
            (3, false),
        ];
        assert_eq!(
            foreign_path(&nodes, &path),
            "calls `f0`, which calls a function value, which may be `f1`, which calls a dependency, which may call `f2`, a function handed to dependency code, which calls the foreign function `f3`"
        );
        assert_eq!(
            foreign_path(&nodes, &[(escaped, false), (3, false)]),
            "calls a dependency, which may call the foreign function `f3`, a function handed to dependency code"
        );
    }

    #[test]
    fn a_long_foreign_path_cuts_names_but_not_the_hub_at_its_end() {
        let nodes = named(8);
        let hub = 9;
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, 1, 2, 3, 4, 5, 6])),
            "calls `f0`, which calls `f1`, which calls `f2`, which calls `f3`, which …, which calls the foreign function `f6`"
        );
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, 1, 2, 3, hub, 6])),
            "calls `f0`, which calls `f1`, which calls `f2`, which calls `f3`, which hands a function value to a dependency, which may call the foreign function `f6`"
        );
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, 1, 2, 3, hub, 5, 6])),
            "calls `f0`, which calls `f1`, which calls `f2`, which calls `f3`, which …, which may call the foreign function `f6`"
        );
        assert_eq!(
            foreign_path(&nodes, &handed(&[0, 1, 2, 3, 4, hub, 6])),
            "calls `f0`, which calls `f1`, which calls `f2`, which calls `f3`, which …, which may call the foreign function `f6`"
        );
    }

    /// `f0` hands `f1` to a dependency; `f1` calls `f2`, which calls a
    /// function value; `f3` is taken and calls the foreign `f4`.
    fn escaped_then_taken() -> (Vec<Node>, Vec<Vec<Edge>>) {
        let mut nodes = named(5);
        let (taken, escaped) = (5, 6);
        if let Some(n) = nodes.get_mut(4) {
            n.foreign = true;
        }
        let edges = graph(&[&[escaped], &[2], &[taken], &[4], &[], &[3], &[1]]);
        (nodes, edges)
    }

    #[test]
    fn a_value_call_after_a_dependency_call_counts() {
        let (nodes, edges) = escaped_then_taken();
        let ways = Ways::walk(&nodes, &edges);
        assert_eq!(ways.counted(0), Some(Leg::Seen));
        assert_eq!(ways.counted(6), Some(Leg::Seen));
        // `f1` itself owes a dependency call: the evaluator follows its
        // value call.
        assert_eq!(ways.counted(1), None);
        assert_eq!(ways.counted(2), None);
        assert_eq!(ways.counted(3), Some(Leg::Direct));
    }

    #[test]
    fn a_dependency_call_after_a_value_call_counts() {
        // `f0` calls a function value; `f3` is taken and hands `f1` to a
        // dependency; `f1` calls the foreign `f4`. `f2` is taken and pure.
        let mut nodes = named(5);
        let (taken, escaped) = (5, 6);
        if let Some(n) = nodes.get_mut(4) {
            n.foreign = true;
        }
        let edges = graph(&[&[taken], &[4], &[], &[escaped], &[], &[2, 3], &[1]]);
        let ways = Ways::walk(&nodes, &edges);
        assert_eq!(ways.counted(0), Some(Leg::Seen));
        // Without the dependency call the value call is the evaluator's.
        let edges = graph(&[&[taken], &[4], &[], &[1], &[], &[2, 3], &[]]);
        assert_eq!(Ways::walk(&nodes, &edges).counted(0), None);
    }

    #[test]
    fn components_group_cycles() {
        // 0 <-> 1, 1 -> 2 <-> 3, 3 -> 0: all one; 4 alone; 5 -> 5.
        let c = components(&graph(&[&[1], &[0, 2], &[3], &[2, 0], &[0], &[5]]));
        assert!(c[0] == c[1] && c[1] == c[2] && c[2] == c[3]);
        assert_ne!(c[4], c[0]);
        assert_ne!(c[5], c[4]);
    }

    fn param(i: usize) -> ParamId {
        ParamId {
            unit: 0,
            owner: u32::try_from(i).unwrap(),
            index: 0,
            name: std::rc::Rc::from("T"),
        }
    }

    /// The round-by-round fixpoint the worklist replaces.
    fn rounds(instances: &[Instance], decodes: &mut [Decodes]) {
        loop {
            let mut grown = false;
            for inst in instances {
                let mut adds: Vec<(ParamId, bool)> = Vec::new();
                for a in &inst.args {
                    if let Some(&t) = decodes[inst.callee].get(&a.param) {
                        adds.extend(a.params.iter().map(|q| (q.clone(), t || inst.taken)));
                    }
                }
                for (q, t) in adds {
                    grown |= join_decode(&mut decodes[inst.from], q, t);
                }
            }
            if !grown {
                break;
            }
        }
    }

    /// An instance in `from` of `callee`, whose parameter `callee`'s
    /// argument is `from`'s own parameter.
    fn passes(from: usize, callee: usize) -> Instance {
        Instance {
            from,
            callee,
            span: Span::default(),
            taken: false,
            args: vec![InstanceArg {
                param: param(callee),
                refines: Vec::new(),
                params: vec![param(from)],
                ty: Ty::Param(param(from)),
            }],
        }
    }

    /// Asserts the worklist grows `decodes` as the old loop does, and
    /// returns what it grew.
    fn same_as_rounds(instances: &[Instance], decodes: &[Decodes]) -> Vec<Decodes> {
        let mut oracle = decodes.to_vec();
        rounds(instances, &mut oracle);
        let mut grown = decodes.to_vec();
        grow_decodes(instances, &mut grown);
        assert_eq!(grown, oracle);
        grown
    }

    #[test]
    fn the_worklist_closes_a_cycle_and_a_diamond_as_the_rounds_did() {
        // 0 -> 1 -> 2 -> 0, and 2 decodes: every member does.
        let cycle = [passes(0, 1), passes(1, 2), passes(2, 0)];
        let mut decodes = vec![Decodes::new(); 3];
        decodes[2].insert(param(2), false);
        let grown = same_as_rounds(&cycle, &decodes);
        assert!((0..3).all(|i| grown[i].get(&param(i)) == Some(&false)));
        // 0 -> 1 -> 3 and 0 -> 2 -> 3, listed caller-first, 3 decodes;
        // 4 -> 0 is listed before them all.
        let diamond = [
            passes(4, 0),
            passes(0, 1),
            passes(0, 2),
            passes(1, 3),
            passes(2, 3),
        ];
        let mut decodes = vec![Decodes::new(); 5];
        decodes[3].insert(param(3), false);
        let grown = same_as_rounds(&diamond, &decodes);
        assert!((0..5).all(|i| grown[i].get(&param(i)) == Some(&false)));
    }

    #[test]
    fn the_worklist_reaches_the_same_edges_on_a_chain_in_worst_order() {
        // `f_i` calls `f_{i+1}` with its own parameter; only the last
        // decodes. Listed caller-first, each round of the old loop moved
        // the fact one step.
        let n = 2_000;
        let instances: Vec<Instance> = (0..n - 1)
            .map(|i| Instance {
                from: i,
                callee: i + 1,
                span: Span::default(),
                taken: false,
                args: vec![InstanceArg {
                    param: param(i + 1),
                    refines: vec![(0, u32::try_from(i).unwrap())],
                    params: vec![param(i)],
                    ty: Ty::Param(param(i)),
                }],
            })
            .collect();
        let mut decodes: Vec<Decodes> = vec![Decodes::new(); n];
        decodes[n - 1].insert(param(n - 1), false);
        same_as_rounds(&instances, &decodes);
        let index: HashMap<(usize, u32), usize> = (0..n)
            .map(|i| ((0, u32::try_from(i).unwrap()), i))
            .collect();
        let mut edges = vec![Vec::new(); n];
        let mut taken = Vec::new();
        instance_edges(&instances, decodes, &index, &mut edges, &mut taken);
        for (i, es) in edges.iter().enumerate().take(n - 1) {
            assert_eq!(es, &vec![(i, Span::default())]);
        }
        assert!(edges[n - 1].is_empty() && taken.is_empty());
    }

    /// `2` decodes its parameter; `1` names `2` as a value, and, when
    /// `called`, also calls it, listed so the worklist meets the call
    /// last; `0` calls `1`, and constant `3` calls `0` at a type whose
    /// decode checks refinement `4`. Returns `3`'s edges and the hub's.
    fn taken_link(called: bool) -> (Vec<Decodes>, Vec<Edge>, Vec<usize>) {
        let named = Instance {
            taken: true,
            ..passes(1, 2)
        };
        let mut instances = Vec::new();
        if called {
            instances.push(passes(1, 2));
        }
        instances.extend([named, passes(0, 1)]);
        instances.push(Instance {
            args: vec![InstanceArg {
                param: param(0),
                refines: vec![(0, 9)],
                params: Vec::new(),
                ty: Ty::Unknown,
            }],
            ..passes(3, 0)
        });
        let mut decodes = vec![Decodes::new(); 5];
        decodes[2].insert(param(2), false);
        let grown = same_as_rounds(&instances, &decodes);
        let index = HashMap::from([((0, 9), 4)]);
        let mut edges = vec![Vec::new(); 5];
        let mut taken = Vec::new();
        instance_edges(&instances, decodes, &index, &mut edges, &mut taken);
        (grown, edges.swap_remove(3), taken)
    }

    #[test]
    fn a_taken_instance_stays_taken_up_the_chain() {
        let (grown, direct, hub) = taken_link(false);
        assert!((0..2).all(|i| grown[i].get(&param(i)) == Some(&true)));
        assert!(direct.is_empty());
        assert_eq!(hub, vec![4]);
    }

    #[test]
    fn a_call_beats_a_taken_instance_of_the_same_function() {
        let (grown, direct, hub) = taken_link(true);
        assert!((0..2).all(|i| grown[i].get(&param(i)) == Some(&false)));
        assert_eq!(direct, vec![(4, Span::default())]);
        assert!(hub.is_empty());
    }

    /// A chain of `n` generic functions, `f_i` passing its own parameter
    /// to `f_{i+1}`, listed caller-first; the last dispatches `load` on
    /// its parameter, taken when `d_taken`. Node `n` is a constant
    /// calling `f_0` at a concrete type; `link_taken` is the one link
    /// named as a value rather than called. Checks that `D(f_i)` grows
    /// to that one call on `f_i`'s own parameter, taken from the taken
    /// link or dispatch up; returns the instances the pass adds and how
    /// often it looked an impl up.
    fn lift_chain(n: usize, d_taken: bool, link_taken: Option<usize>) -> (Vec<Instance>, usize) {
        let iface = Def::Prelude("Loader");
        let mut instances: Vec<Instance> = (0..n - 1)
            .map(|i| Instance {
                taken: link_taken == Some(i),
                ..passes(i, i + 1)
            })
            .collect();
        instances.push(Instance {
            from: n,
            callee: 0,
            span: Span::default(),
            taken: false,
            args: vec![InstanceArg {
                param: param(0),
                refines: Vec::new(),
                params: Vec::new(),
                ty: Ty::Named(Def::Prelude("Holder"), Vec::new()),
            }],
        });
        let before = instances.len();
        let mut dispatch: Vec<Vec<Dispatch>> = vec![Vec::new(); n + 2];
        dispatch[n - 1].push((param(n - 1), iface.clone(), "load".into(), d_taken));
        let lookups = std::cell::Cell::new(0);
        dispatch_instances(&mut instances, &mut dispatch, |t, i, m| {
            lookups.set(lookups.get() + 1);
            assert!(!matches!(t, Ty::Param(_)) && *i == iface && m == "load");
            Some((n + 1, Vec::new()))
        });
        for (i, d) in dispatch.iter().enumerate().take(n) {
            let taken = d_taken || link_taken.is_some_and(|l| i <= l);
            assert_eq!(d, &vec![(param(i), iface.clone(), "load".into(), taken)]);
        }
        assert!(dispatch[n].is_empty() && dispatch[n + 1].is_empty());
        (instances.split_off(before), lookups.get())
    }

    #[test]
    fn a_bound_call_lifts_up_a_chain_in_worst_order_once() {
        let n = 2_000;
        let (added, lookups) = lift_chain(n, false, None);
        // The dispatch reaches `f_0` and is looked up once, at the
        // constant's concrete argument: one called instance of the impl.
        assert_eq!(lookups, 1);
        assert_eq!(added.len(), 1);
        assert!(added[0].from == n && added[0].callee == n + 1 && !added[0].taken);
    }

    #[test]
    fn a_taken_link_or_dispatch_keeps_the_lifted_call_taken() {
        // A link named as a value midway: the lift from there up is
        // taken, so the constant's instance of the impl is too.
        let (added, _) = lift_chain(50, false, Some(20));
        assert_eq!(added.len(), 1);
        assert!(added[0].taken);
        // The bound member itself named as a value (`H.make`).
        let (added, _) = lift_chain(50, true, None);
        assert_eq!(added.len(), 1);
        assert!(added[0].taken);
    }

    #[test]
    fn a_long_chain_does_not_overflow() {
        let n = 200_000;
        let es: Vec<Vec<(usize, Span)>> = (0..n)
            .map(|i| vec![((i + 1) % n, Span::default())])
            .collect();
        let c = components(&es);
        assert!(c.iter().all(|&x| x == c[0]));
    }
}
