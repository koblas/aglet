//! Written types (spec section 6). An interface of the prelude or std, or
//! one a value could not call, named where a type is written (decision
//! IF-1), a type named where an `impl` header names its interface, and a
//! type named as a bound are E0199. A written type gives as many type arguments as its
//! type takes, E0200 otherwise (GN-7), and each meets its parameter's
//! bounds, E0240 otherwise (E0250 for `Data`, GN-3).

use super::env::{Env, Scope, Unusable};
use super::ty::{Bound, Def, ParamId, Prim, Tri, Ty, has_unknown};
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::{Child, Diagnostic, Keyword, Punct, Span, SyntaxKind, TokenKind};
use std::collections::HashSet;

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    main_shape(env, unit, out);
    main_show(env, unit, out);
    let mut sc = Scope {
        unit,
        tparams: Vec::new(),
        self_ty: Some(Ty::Unknown),
    };
    // (node, entered): a node is visited on entry and again on leaving,
    // so the type parameters it declares are in scope for its subtree.
    let mut stack: Vec<(u32, bool)> = vec![(root, false)];
    // Union nodes in `Result`'s error slot, where a union is a type.
    let mut error_slots: HashSet<u32> = HashSet::new();
    // The types `impl` headers give an interface to.
    let mut targets: HashSet<u32> = HashSet::new();
    // A capability type's wrong part has that report alone.
    let bad_parts = env.bad_parts(unit);
    while let Some((n, left)) = stack.pop() {
        if bad_parts.contains(&n) {
            continue;
        }
        let Some(kind) = ast.kind(n) else { continue };
        let owns = matches!(
            kind,
            SyntaxKind::TypeDecl
                | SyntaxKind::InterfaceDecl
                | SyntaxKind::ImplDecl
                | SyntaxKind::FnDecl
                | SyntaxKind::FnSig
        );
        let owner = ast.owner(n);
        if left {
            for _ in owner.into_iter().chain(owns.then_some(n)) {
                sc.tparams.pop();
            }
            continue;
        }
        for o in owner.into_iter().chain(owns.then_some(n)) {
            sc.tparams.push((o, Env::tparam_names(&ast, o)));
        }
        if owns || owner.is_some() {
            stack.push((n, true));
        }
        let slot = (kind == SyntaxKind::ImplDecl)
            .then(|| {
                ast.nodes(n)
                    .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            })
            .flatten();
        if let Some(s) = slot {
            not_an_interface(env, &sc, s, out);
            written(env, &sc, s, out);
        }
        // An interface that is no type here has its E0199 alone.
        let iface_here = kind == SyntaxKind::PathType
            && Some(n) != slot
            && an_interface(env, &sc, n, targets.contains(&n), out);
        if let Some(s) = slot {
            targets.extend(ast.nodes(n).filter(|&c| c != s));
        }
        if kind == SyntaxKind::PathType && !iface_here {
            written(env, &sc, n, out);
            if let Ty::Named(Def::Prelude("Result"), _) = env.lower(&sc, n)
                && let Some(e) = ast.node_of(n, SyntaxKind::TypeArgs).and_then(|a| {
                    ast.nodes(a)
                        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                        .nth(1)
                })
            {
                error_slots.insert(e);
            }
        }
        if kind == SyntaxKind::UnionType {
            union_type(env, &sc, n, error_slots.contains(&n), out);
        }
        if kind == SyntaxKind::TypeParam {
            type_bounds(env, &sc, n, out);
        }
        // The slot's own arguments are types, checked like any other.
        let args = slot.and_then(|s| ast.node_of(s, SyntaxKind::TypeArgs));
        let mut kids: Vec<u32> = ast
            .nodes(n)
            .filter(|&c| Some(c) != slot)
            .chain(args)
            .collect();
        kids.reverse();
        stack.extend(kids.into_iter().map(|c| (c, false)));
    }
}

/// E0199 for each bound of `TypeParam` `n` that names a type, a type
/// parameter or a std type: a bound is an interface (spec section 6).
/// E0196 for an interface named twice, whatever its arguments: a type
/// implements an interface once (decisions GN-14, GN-23). Each other
/// bound's type arguments are checked as a written type's.
fn type_bounds(env: &Env<'_>, sc: &Scope, n: u32, out: &mut Vec<Diagnostic>) {
    let unit = sc.unit;
    let Some(ast) = env.ast(unit) else { return };
    let mut seen: Vec<Def> = Vec::new();
    for bound in ast.bounds(n) {
        let (q, t) = (bound.qual, bound.name);
        let name = ast.text(t);
        let def = env.bound_def(unit, q, t);
        let what = match (&def, q) {
            (Some(d), _) if env.is_iface(d) => {
                if seen.contains(d) {
                    let pn = ast.upper(n).map(|p| ast.text(p)).unwrap_or_default();
                    let written = env.def_name(unit, d);
                    out.push(Diagnostic::error(
                        "type-bound-duplicate",
                        ast.span(bound.node),
                        format!(
                            "`{written}` is already a bound of `{pn}`: a type implements an interface once, so name it once"
                        ),
                    ));
                } else {
                    seen.push(d.clone());
                    bound_args(env, sc, bound.node, d, out);
                }
                continue;
            }
            (Some(Def::Pkg { module, name: dn }), _) => {
                if !env
                    .table(*module)
                    .is_some_and(|tb| tb.types.contains_key(&**dn))
                {
                    continue;
                }
                "a type"
            }
            (Some(_), _) => continue,
            (None, Some(qt)) => match env.import(unit, ast.text(qt)) {
                Some(crate::imports::Target::Std(sm))
                    if sm.types.iter().any(|(x, _)| *x == name) =>
                {
                    "a std type"
                }
                _ => continue,
            },
            (None, None)
                if sc
                    .tparams
                    .iter()
                    .any(|(_, ps)| ps.iter().any(|p| p == name)) =>
            {
                "a type parameter"
            }
            // `Self` names a type wherever it is written (decision GN-29).
            (None, None) if std_lib::prelude_type(name).is_some() || name == "Self" => "a type",
            (None, None) => continue,
        };
        out.push(Diagnostic::error(
            "type-interface-mismatch",
            ast.token_span(t),
            format!(
                "`{name}` is {what}, not an interface: a bound names an interface the type parameter must implement"
            ),
        ));
    }
}

/// The `pub fn main` declarations of `unit` when it is in the root module:
/// the entry point (spec section 3). A `main` anywhere else, or one not
/// `pub`, is an ordinary function (decision UN-18).
pub(super) fn root_mains(env: &Env<'_>, unit: usize) -> Vec<u32> {
    let Some(ast) = env.ast(unit) else {
        return Vec::new();
    };
    let root_module = env
        .module_of(unit)
        .and_then(|m| env.pkg.modules.get(m))
        .is_some_and(|m| !m.path.contains('.'));
    let Some(root) = ast.tree().root().filter(|_| root_module) else {
        return Vec::new();
    };
    ast.nodes(root)
        .filter(|&f| {
            ast.kind(f) == Some(SyntaxKind::FnDecl)
                && ast.has_keyword(f, Keyword::Pub)
                && ast.owner(f).is_none()
                && ast.lower(f).map(|t| ast.text(t)) == Some("main")
        })
        .collect()
}

/// The scope of a top-level declaration's signature in `unit`: no type
/// parameters and no `Self`.
fn root_scope(unit: usize) -> Scope {
    Scope {
        unit,
        tparams: Vec::new(),
        self_ty: None,
    }
}

/// E0195 at the first piece of the root module's `pub fn main` that
/// differs from `pub fn main(io: Io, args: List<String>) -> Result<(), E>`,
/// in source order (spec section 3; decision UN-17). A piece whose type
/// holds an `Unknown` has its own diagnostic and counts as matching.
fn main_shape(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let sc = root_scope(unit);
    for f in root_mains(env, unit) {
        if let Some((span, what)) = main_misfit(env, &ast, &sc, f) {
            out.push(Diagnostic::error(
                "type-main-signature-invalid",
                span,
                format!(
                    "`main` must be `pub fn main(io: Io, args: List<String>) -> Result<(), E>`; {what}"
                ),
            ));
        }
    }
}

/// Whether `t` is a capability type that this package declares.
fn own_capability(env: &Env<'_>, t: &Ty) -> bool {
    env.capability_type(t)
        && matches!(t, Ty::Named(Def::Pkg { module, .. }, _)
            if env.pkg.modules.get(*module).is_some_and(|m| m.package == 0))
}

/// Where `main` declaration `f` first differs from the entry point's
/// shape, and how.
fn main_misfit(env: &Env<'_>, ast: &Ast<'_>, sc: &Scope, f: u32) -> Option<(Span, String)> {
    let show = |t: &Ty| env.show_ty(sc.unit, t);
    let name = ast
        .lower(f)
        .map(|t| ast.token_span(t))
        .unwrap_or_else(|| ast.span(f));
    if let Some(tp) = ast.node_of(f, SyntaxKind::TypeParams) {
        return Some((
            ast.span(tp),
            "it takes no type parameters, as the runtime cannot choose a type argument".to_string(),
        ));
    }
    let want = [
        ("io", Ty::prelude("Io", Vec::new())),
        ("args", Ty::prelude("List", vec![Ty::Prim(Prim::String)])),
    ];
    let mut taken = 0;
    if let Some(list) = ast.node_of(f, SyntaxKind::ParamList) {
        let mut labeled = false;
        for c in ast.children(list) {
            let p = match *c {
                Child::Token(t) => {
                    labeled |= ast
                        .token(t)
                        .is_some_and(|k| k.kind == TokenKind::Punct(Punct::Semi));
                    continue;
                }
                Child::Node(p) if ast.kind(p) == Some(SyntaxKind::Param) => p,
                Child::Node(_) => continue,
            };
            if ast.has_keyword(p, Keyword::SelfValue) {
                return Some((ast.span(p), "it takes no `self`".to_string()));
            }
            let pname = ast.lower(p).map(|t| ast.text(t)).unwrap_or("_");
            let Some((_, want_ty)) = want.get(taken) else {
                return Some((
                    ast.span(p),
                    format!("`{pname}` is a third parameter, and `main` takes two"),
                ));
            };
            taken += 1;
            if labeled {
                return Some((
                    ast.span(p),
                    format!("`{pname}` is labeled, and both of `main`'s parameters are positional"),
                ));
            }
            let tn = ast
                .nodes(p)
                .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type));
            let t = tn.map_or(Ty::Unknown, |tn| env.lower(sc, tn));
            if ast.has_keyword(p, Keyword::Mut) {
                return Some((
                    ast.span(p),
                    format!("`{pname}` is `mut`, and `main`'s parameters take no mode"),
                ));
            }
            // `take` on a type that is not a resource is E0502's, and on an
            // unknown type that type's error's: the type is still checked.
            if ast.has_keyword(p, Keyword::Take)
                && env.holds_resource(&t) != Tri::No
                && !has_unknown(&t, 0)
            {
                return Some((
                    ast.span(p),
                    format!("`{pname}` is `take`, and `main`'s parameters take no mode"),
                ));
            }
            let Some(tn) = tn else {
                continue;
            };
            // `main` may take a capability type of the package in place of
            // `Io` (spec section 3); a private one has its own report.
            let granted = taken == 1 && own_capability(env, &t);
            if !has_unknown(&t, 0) && t != *want_ty && !granted {
                let or = if taken == 1 {
                    " or a `pub capability type` of this package"
                } else {
                    ""
                };
                return Some((
                    ast.span(tn),
                    format!("`{pname}` is `{}`, not `{}`{or}", show(&t), show(want_ty)),
                ));
            }
        }
    }
    if let Some((missing, ty)) = want.get(taken) {
        return Some((
            name,
            format!("it has no parameter `{missing}: {}`", show(ty)),
        ));
    }
    let Some(result) = ast
        .nodes(f)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last()
    else {
        return Some((name, "it has no result type".to_string()));
    };
    match env.lower(sc, result) {
        Ty::Named(Def::Prelude("Result"), args) => {
            let ok = args.first()?;
            if has_unknown(ok, 0) || *ok == Ty::Unit {
                return None;
            }
            let at = ast
                .type_args(result)
                .first()
                .map_or_else(|| ast.span(result), |&a| ast.span(a));
            Some((at, format!("its success type is `{}`, not `()`", show(ok))))
        }
        t if has_unknown(&t, 0) => None,
        t => Some((
            ast.span(result),
            format!("its result is `{}`, not a `Result`", show(&t)),
        )),
    }
}

/// E0240 when the error type `E` of the root module's `pub fn main`
/// does not implement `Show`, naming the member that fails when `E` is a
/// union (spec section 3; decisions EX-4, UN-9).
fn main_show(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    for f in root_mains(env, unit) {
        let Some((e, et)) = error_type(env, &ast, unit, f) else {
            continue;
        };
        let show = Bound::bare(Def::Prelude("Show"));
        // A member that is or holds a capability or `Task` has its E0440
        // at the type argument: that is the root cause.
        let Some(bad) = et
            .members()
            .into_iter()
            .find(|m| !env.holds_second_class(m) && env.implements(m, &show) == Tri::No)
        else {
            continue;
        };
        let bn = env.show_ty(unit, &bad);
        // A prelude or std type's impls are its listing's, and an interface
        // implements none: a package cannot add `Show` to one (E0231), so
        // it wraps it.
        let root = env.root(&bad);
        let fix = if super::bounds::debug_only(&root)
            || matches!(root, Ty::Named(Def::Std(..) | Def::Prelude(_), _))
            || env.is_iface_type(&root)
        {
            "wrap it in a `type` of your own that has `impl Show`".to_string()
        } else {
            format!("write `impl Show for {bn}`")
        };
        out.push(Diagnostic::error(
            "type-bound-not-satisfied",
            ast.span(e),
            format!(
                "`{bn}` does not implement `Show`, and `main`'s error type must: the runtime shows the error it returns; {fix}"
            ),
        ));
    }
}

/// The error type `E` written in `main` declaration `f`'s result
/// `Result<(), E>`, with its node; `None` when the result is no `Result`.
fn error_type(env: &Env<'_>, ast: &Ast<'_>, unit: usize, f: u32) -> Option<(u32, Ty)> {
    let sc = root_scope(unit);
    let result = ast
        .nodes(f)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last()?;
    if !matches!(env.lower(&sc, result), Ty::Named(Def::Prelude("Result"), _)) {
        return None;
    }
    let e = ast.node_of(result, SyntaxKind::TypeArgs).and_then(|a| {
        ast.nodes(a)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .nth(1)
    })?;
    Some((e, env.lower(&sc, e)))
}

/// The root module's first `pub fn main` in `unit` and the error type of
/// its `Result<(), E>` (spec section 3): what `agl run` calls, and what it
/// shows when `main` returns `Err`.
pub(crate) fn main_entry(env: &Env<'_>, unit: usize) -> Option<(u32, Ty)> {
    let ast = env.ast(unit)?;
    let f = root_mains(env, unit).into_iter().next()?;
    let (_, e) = error_type(env, &ast, unit, f)?;
    Some((f, e))
}

/// E0200 for a union written anywhere but `Result`'s error argument
/// (spec section 4; decisions MB-10, UN-2); E0196 for a member written
/// twice (UN-10).
fn union_type(env: &Env<'_>, sc: &Scope, n: u32, allowed: bool, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(sc.unit) else { return };
    if !allowed {
        out.push(Diagnostic::error(
            "type-union-misplaced",
            ast.span(n),
            "a union `A | B` is a type only as `Result`'s error argument: declare a sum type, or return a `Result`".to_string(),
        ));
    }
    let mut seen: Vec<Ty> = Vec::new();
    for m in ast
        .nodes(n)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
    {
        let t = env.lower(sc, m);
        if matches!(t, Ty::Unknown) {
            continue;
        }
        // A refinement counts as its base type (DOC-SPEC 4, decision UN-10).
        let key = env.root(&t);
        let tn = env.show_ty(sc.unit, &t);
        if allowed && env.is_iface_type(&t) {
            out.push(Diagnostic::error(
                "type-union-member-invalid",
                ast.span(m),
                format!("`{tn}` cannot be a union member, as it is an interface: each member is a type declared with `type`; wrap it in a variant of a sum type"),
            ));
            continue;
        }
        if allowed && !env.nominal(&key) {
            let what = if key == t {
                format!("`{tn}`")
            } else {
                format!("`{tn}`, a refinement of `{}`,", env.show_ty(sc.unit, &key))
            };
            out.push(Diagnostic::error(
                "type-union-member-invalid",
                ast.span(m),
                format!("{what} cannot be a union member: each member is a type declared with `type`; wrap it in a variant of a sum type"),
            ));
            continue;
        }
        if seen.contains(&key) {
            let msg = if key == t {
                format!("`{tn}` is already a member of this union: write it once")
            } else {
                let kn = env.show_ty(sc.unit, &key);
                format!(
                    "`{tn}` counts as its base `{kn}`, which is already a member of this union: write it once"
                )
            };
            out.push(Diagnostic::error(
                "type-union-member-duplicate",
                ast.span(m),
                msg,
            ));
        } else {
            seen.push(key);
        }
    }
}

/// E0200 for a wrong number of type arguments, at `n`.
pub(super) fn arity_error(span: Span, name: &str, taken: usize, given: usize) -> Diagnostic {
    let what = match taken {
        0 => format!("`{name}` takes no type arguments"),
        1 => format!("`{name}` takes 1 type argument"),
        k => format!("`{name}` takes {k} type arguments"),
    };
    Diagnostic::error(
        "type-argument-count-mismatch",
        span,
        format!("{what}, and this gives {given}"),
    )
}

/// Bound `n` on interface `d`: E0200 when it gives the wrong number of
/// type arguments (decision GN-22); else each argument against the
/// interface parameter's bounds, as in a written type.
fn bound_args(env: &Env<'_>, sc: &Scope, n: u32, d: &Def, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(sc.unit) else { return };
    let nodes = ast.type_args(n);
    let taken = env.iface_arity(d);
    if nodes.len() != taken {
        out.push(arity_error(
            ast.span(n),
            &env.def_name(sc.unit, d),
            taken,
            nodes.len(),
        ));
        return;
    }
    let args: Vec<Ty> = nodes.iter().map(|&c| env.lower(sc, c)).collect();
    args_meet_bounds(env, sc, d, &args, &nodes, out);
}

/// E0200 when `PathType` `n` gives the wrong number of type arguments;
/// else E0240 or E0250 for each argument that fails a bound of the
/// type's parameter: a package type's, a std type's, or the `Data` a
/// `Map` key and a `Set` element need (DOC-SPEC 4, decision SB-3).
fn written(env: &Env<'_>, sc: &Scope, n: u32, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(sc.unit) else { return };
    if let Some((name, taken, given)) = env.arity(sc, n) {
        out.push(arity_error(ast.span(n), &name, taken, given));
        return;
    }
    let Ty::Named(d, args) = env.lower_iface(sc, n) else {
        return;
    };
    // A package type dropped by E0196 for a prelude name (`type Map`) is
    // that diagnostic's alone.
    if let Def::Prelude(p) = &d
        && env
            .module_of(sc.unit)
            .and_then(|m| env.table(m))
            .is_some_and(|tb| tb.dropped.contains(*p))
    {
        return;
    }
    if let Def::Prelude("Group") = d {
        group_arg(env, sc, &ast.type_args(n), &args, out);
        return;
    }
    args_meet_bounds(env, sc, &d, &args, &ast.type_args(n), out);
}

/// `type-bound-not-satisfied` when `Group`'s argument is no capability that
/// opens a group (spec section 11). One not known has its own report.
fn group_arg(env: &Env<'_>, sc: &Scope, nodes: &[u32], args: &[Ty], out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(sc.unit) else { return };
    for (&n, t) in nodes.iter().zip(args) {
        if has_unknown(t, 0) || env.caller_type(t) {
            continue;
        }
        let tn = env.show_ty(sc.unit, t);
        out.push(Diagnostic::error(
            "type-bound-not-satisfied",
            ast.span(n),
            format!(
                "`Group<C>` names the capability that opened the group: `Io`, `TaskScope` or a capability type, and `{tn}` is none of them"
            ),
        ));
    }
}

/// The prelude types whose parameters have a bound, though the prelude
/// declares no type for them: a `Map` key and a `Set` element are `Data`
/// (DOC-SPEC 4).
/// Each entry: the type, the parameter's index and name, and its bound.
const PRELUDE_BOUNDS: &[(&str, usize, &str, &str)] =
    &[("Map", 0, "K", "Data"), ("Set", 0, "T", "Data")];

/// Each parameter of type or interface `d`: its name and its bounds,
/// with a bound's own arguments read against `args` (they may name the
/// declaration's other parameters).
pub(super) fn param_bounds(env: &Env<'_>, d: &Def, args: &[Ty]) -> Vec<(String, Vec<Bound>)> {
    let read = |params: &[ParamId]| -> Vec<(String, Vec<Bound>)> {
        let map = |q: &ParamId| {
            params
                .iter()
                .position(|p| p == q)
                .map(|i| args.get(i).cloned().unwrap_or(Ty::Unknown))
        };
        params
            .iter()
            .map(|p| {
                let bs = env.bounds(p).iter().map(|b| b.subst(&map)).collect();
                (p.name.to_string(), bs)
            })
            .collect()
    };
    match d {
        Def::Pkg { module, name } => {
            let Some(it) = env.table(*module).and_then(|tb| tb.types.get(&**name)) else {
                return Vec::new();
            };
            let names = env
                .ast(it.unit)
                .map(|a| Env::tparam_names(&a, it.node))
                .unwrap_or_default();
            let params: Vec<ParamId> = names
                .iter()
                .enumerate()
                .map(|(index, pname)| ParamId {
                    unit: it.unit,
                    owner: it.node,
                    index,
                    name: pname.as_str().into(),
                })
                .collect();
            read(&params)
        }
        Def::Std(m, n) => read(env.std.type_params(m, n).unwrap_or_default()),
        // Only the bounded parameters: the others need nothing.
        Def::Prelude(n) => (0..args.len())
            .map(|i| {
                match PRELUDE_BOUNDS
                    .iter()
                    .find(|(t, at, _, _)| t == n && *at == i)
                {
                    Some((_, _, pname, iface)) => {
                        ((*pname).to_string(), vec![Bound::bare(Def::Prelude(iface))])
                    }
                    None => (String::new(), Vec::new()),
                }
            })
            .collect(),
    }
}

/// E0240 or E0250 for each of `args`, written at `arg_nodes`, that fails a
/// bound of type or interface `d`'s parameter.
pub(super) fn args_meet_bounds(
    env: &Env<'_>,
    sc: &Scope,
    d: &Def,
    args: &[Ty],
    arg_nodes: &[u32],
    out: &mut Vec<Diagnostic>,
) {
    let Some(ast) = env.ast(sc.unit) else { return };
    let name = env.def_name(sc.unit, d);
    let params = param_bounds(env, d, args);
    // A second-class argument has its E0440, and a resource in a prelude
    // collection or a bounded one of `collections` its E0422: each is the
    // root cause, so no bound is judged.
    let container = matches!(
        d,
        Def::Prelude(_) | Def::Std("collections", "Heap" | "Lru" | "SortedMap" | "SortedSet")
    );
    for ((arg, node), (pname, bounds)) in args.iter().zip(arg_nodes).zip(&params) {
        if env.lost_param(arg)
            || env.second_class(arg)
            || (container && env.holds_resource(arg) == Tri::Yes)
        {
            continue;
        }
        for b in bounds {
            if env.implements_in(arg, b, sc.unit) != Tri::No {
                continue;
            }
            out.push(unmet(
                env,
                sc.unit,
                ast.span(*node),
                arg,
                b,
                &format!("`{name}`'s parameter `{pname}` needs"),
            ));
            break;
        }
    }
}

/// E0240 (E0250 for `Data`, E0253 for `Json`) for type `arg` failing
/// bound `b`; `who`
/// says what needs it: "`f`'s parameter `T` needs".
pub(crate) fn unmet(
    env: &Env<'_>,
    unit: usize,
    span: Span,
    arg: &Ty,
    b: &Bound,
    who: &str,
) -> Diagnostic {
    let tn = env.show_ty(unit, arg);
    let bn = env.show_ty(unit, &b.as_ty());
    if b.iface == Def::Prelude("Json") {
        let fix = match arg {
            Ty::Param(_) => format!("add the bound `{tn}: Json`"),
            _ if env.is_data(arg) == Tri::No => "it is not `Data`".to_string(),
            _ => match env.no_codec_part(arg, env.module_of(unit)) {
                Some(p @ Ty::Union(_)) => format!(
                    "the error union `{}` has no JSON codec; convert it to a sum first",
                    env.show_ty(unit, &p)
                ),
                Some(p) => format!(
                    "`{}` is an opaque type of another module, which only its own module can encode or decode",
                    env.show_ty(unit, &p)
                ),
                None => "it has no JSON codec".to_string(),
            },
        };
        return Diagnostic::error(
            "type-json-not-satisfied",
            span,
            format!("`{tn}` does not implement `Json`, which {who}: {fix}"),
        );
    }
    // A type implements an interface once (DOC-SPEC 6): name the
    // arguments it has instead.
    // A union fails through a member: name it (decision UN-11).
    let failing = match arg {
        Ty::Union(ms) => ms.iter().find(|m| env.implements(m, b) == Tri::No),
        _ => None,
    };
    let fix = match (arg, failing) {
        (_, Some(m)) => {
            let mn = env.show_ty(unit, m);
            match env.implemented_as(m, &b.iface) {
                Some(have) => format!(
                    "its member `{mn}` implements `{}`, and a type implements an interface once",
                    env.show_ty(unit, &have.as_ty())
                ),
                None => format!(
                    "its member `{mn}` does not: write `impl {bn} for {mn}`, or `match` on the union"
                ),
            }
        }
        // A refinement does not implement an interface that hands back
        // `Self`; its base does (DOC-SPEC 12).
        _ if env.refinement_base(arg).is_some()
            && let Some((m, why)) = env.refinement_lack(&b.iface) =>
        {
            let root = env.show_ty(unit, &env.root(arg));
            if super::bounds::is_arithmetic(&b.iface) {
                format!(
                    "a refinement does not implement `{bn}`, only its base `{root}` does, so compute with `{root}` values"
                )
            } else {
                format!(
                    "a refinement does not take `{bn}` from its base, as its member `{m}` {why}"
                )
            }
        }
        _ => match (arg, env.implemented_as(arg, &b.iface)) {
            (_, Some(have)) => format!(
                "it implements `{}`, and a type implements an interface once",
                env.show_ty(unit, &have.as_ty())
            ),
            (Ty::Param(_), None) => format!("add the bound `{tn}: {bn}`"),
            (Ty::Named(d, _), None) if *d == b.iface => {
                "a value of an interface's type does not implement the interface".to_string()
            }
            _ => format!("pass a type that implements `{bn}`"),
        },
    };
    let code = if b.iface == Def::Prelude("Data") {
        "type-data-not-satisfied"
    } else {
        "type-bound-not-satisfied"
    };
    Diagnostic::error(
        code,
        span,
        format!("`{tn}` does not implement `{bn}`, which {who}: {fix}"),
    )
}

/// E0199 when `PathType` `n` names an interface that is not the type of a
/// value (decision IF-1), or any interface where `target` says `n` is the
/// type an `impl` header gives an interface to. Whether it was reported.
fn an_interface(
    env: &Env<'_>,
    sc: &Scope,
    n: u32,
    target: bool,
    out: &mut Vec<Diagnostic>,
) -> bool {
    let Ty::Named(d, _) = env.path_head(sc, n) else {
        return false;
    };
    let Some(ast) = env.ast(sc.unit).filter(|_| env.is_iface(&d)) else {
        return false;
    };
    let message = match env.iface_value(&d) {
        Err(why) => unusable(&env.def_name(sc.unit, &d), &why),
        Ok(()) if target => format!(
            "`{}` is an interface, and an interface implements none: write an `impl` for each type that implements it",
            env.def_name(sc.unit, &d)
        ),
        Ok(()) => return false,
    };
    out.push(Diagnostic::error(
        "type-interface-value-forbidden",
        ast.span(n),
        message,
    ));
    true
}

/// Why the interface written `name` is not the type of a value.
pub(crate) fn unusable(name: &str, why: &Unusable) -> String {
    let why = match why {
        Unusable::Library(whose) => format!("it belongs to {whose}"),
        Unusable::Empty => "it declares no function to call".to_string(),
        Unusable::Function(f, how) => format!("its `{f}` {how}"),
    };
    format!(
        "no value can have the type `{name}`, an interface, because {why}: take a type parameter bounded by it, as `T: {name}`"
    )
}

/// E0199 when the interface slot `s` of an `impl` header names a type.
fn not_an_interface(env: &Env<'_>, sc: &Scope, s: u32, out: &mut Vec<Diagnostic>) {
    let t = env.lower_iface(sc, s);
    let what = match &t {
        Ty::Unknown => return,
        Ty::Named(d, _) if env.is_iface(d) => return,
        Ty::Named(d, _) => env.def_name(sc.unit, d),
        _ => super::ty::plain(&t),
    };
    let Some(ast) = env.ast(sc.unit) else { return };
    // Only the module that defines a type gives it methods.
    let own = matches!(&t, Ty::Named(Def::Pkg { module, .. }, _)
        if Some(*module) == env.module_of(sc.unit));
    let advice = if own {
        format!("; a method of the type's own is written `fn {what}.name(self)`")
    } else {
        String::new()
    };
    out.push(Diagnostic::error(
        "type-interface-mismatch",
        ast.span(s),
        format!(
            "`{what}` is a type, not an interface: `impl I for T` names an interface first{advice}"
        ),
    ));
}
