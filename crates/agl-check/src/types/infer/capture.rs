//! Captures, second-class storage, resource storage and overlapping `mut`
//! or `take` arguments (spec sections 5, 8 and 10): E0410, E0421, E0422,
//! E0440 and E0441. E0420 is the
//! scope walk's, and the method-call half of it is in `member.rs`. Design
//! note 025.

use super::{Expect, Walk, has_type_params};
use crate::std_lib::CAPABILITIES;
use crate::types::env::{Env, Scope, Sig, TEST};
use crate::types::ty::{Def, MAX_DEPTH, ParamId, Tri, Ty, any_sub, find_param, has_unknown, subst};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::HashSet;

/// Whether the values of prelude type `name` are second-class: a
/// capability, or `Task` (spec section 8). `Test` is a capability too
/// (spec section 12).
pub(crate) fn second_class_prelude(name: &str) -> bool {
    CAPABILITIES.contains(&name) || matches!(name, TEST | "Task")
}

/// Whether `t` is the prelude `Task`: the one second-class type a `within`
/// or `shielded` literal may capture (decision TK-27).
pub(super) fn is_task(t: &Ty) -> bool {
    matches!(t, Ty::Named(Def::Prelude("Task"), _))
}

/// Whether `t`, unresolved, has a type variable anywhere.
pub(super) fn has_var(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Var(_) => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| has_var(x, depth + 1)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, x)| has_var(x, depth + 1)) || has_var(r, depth + 1),
        _ => false,
    }
}

/// Collects the type variables in `t`, unresolved.
pub(super) fn var_ids(t: &Ty, out: &mut Vec<u32>, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    match t {
        Ty::Var(v) => out.push(*v),
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().for_each(|x| var_ids(x, out, depth + 1));
        }
        Ty::Fn(ps, r) => {
            ps.iter().for_each(|(_, x)| var_ids(x, out, depth + 1));
            var_ids(r, out, depth + 1);
        }
        _ => {}
    }
}

/// The prelude collection types: a resource must not be an element of one
/// (spec section 10, rule 5).
const COLLECTIONS: &[&str] = &["List", "Map", "Set"];

/// The types that may hold a resource as a type argument (spec section
/// 6, rule 5 of section 10).
const HOLDS_RESOURCE: &[&str] = &["Option", "Result"];

/// Whether `t` gives a resource as a type argument to a type other than
/// `Option`, `Result` or a resource type, at its top or inside one of
/// those or a tuple: `List<Handle>`, `Box<Handle>`, `Option<List<Handle>>`.
/// Such a type is reported E0422 where it is written or formed. A
/// resource type's argument is treated as its field (DOC-SPEC 10, rule 6),
/// so `stream.Reader<fs.File>` stores nothing.
pub(super) fn stores_resource(env: &Env, t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Named(Def::Prelude(n), a) if HOLDS_RESOURCE.contains(n) => {
            a.iter().any(|x| stores_resource(env, x, depth + 1))
        }
        Ty::Named(d, a) if resource_head(env, d) => {
            a.iter().any(|x| stores_resource(env, x, depth + 1))
        }
        Ty::Tuple(a) => a.iter().any(|x| stores_resource(env, x, depth + 1)),
        Ty::Named(_, a) => a
            .iter()
            .any(|x| !env.holds_second_class(x) && env.holds_resource(x) == Tri::Yes),
        _ => false,
    }
}

/// Whether `d` names a resource type, std or package: its arguments are
/// its fields (DOC-SPEC 10, rule 6; decision SL-29).
pub(crate) fn resource_head(env: &Env, d: &Def) -> bool {
    match d {
        Def::Std(..) => std_resource_head(env, d),
        Def::Pkg { module, name } => wraps_resources(env, *module, name),
        _ => false,
    }
}

fn std_resource_head(env: &Env, d: &Def) -> bool {
    matches!(d, Def::Std(..)) && env.holds_resource(&Ty::Named(d.clone(), Vec::new())) == Tri::Yes
}

/// Whether package resource type `name` may take a resource as a type
/// argument, which is then treated as its field (DOC-SPEC 10, rule 6): a
/// record or newtype whose fields, and whose methods' signatures, use each
/// of its parameters only where a resource may sit: bare (`Cell<T> = { x:
/// T }`), in a tuple, an `Option` or a `Result`, or inside a std resource
/// type's arguments (`Wrap<S> = { inner: stream.Reader<S> }`). Its `impl`
/// bodies then treat a value of the parameter as a resource. One that puts
/// it in a collection (`Bag<T> = { items: List<T> }`), a function type or
/// another type could copy or store a resource, so its arguments stay
/// E0422's (decision SL-29, #194).
fn wraps_resources(env: &Env, module: usize, name: &std::rc::Rc<str>) -> bool {
    let key = (module, name.clone());
    if let Some(&b) = env.wraps_memo.borrow().get(&key) {
        return b;
    }
    let d = Def::Pkg {
        module,
        name: name.clone(),
    };
    let b = env.holds_resource(&Ty::Named(d, Vec::new())) == Tri::Yes
        && wraps_uncached(env, module, name);
    env.wraps_memo.borrow_mut().insert(key, b);
    b
}

fn wraps_uncached(env: &Env, module: usize, name: &str) -> bool {
    let Some(c) = env.pkg_ctor(module, name) else {
        return false;
    };
    let own = Def::Pkg {
        module,
        name: name.into(),
    };
    if !c
        .fields
        .iter()
        .all(|(_, t)| resource_places(env, t, &|q| c.tparams.contains(q), &own, 0))
    {
        return false;
    }
    // A method's owner names the type's arguments.
    let owner_param = |q: &ParamId| {
        env.ast(q.unit).and_then(|a| a.kind(q.owner)) == Some(agl_syntax::SyntaxKind::Owner)
    };
    let sig_ok = |it: &crate::items::Item| {
        let sig = env.item_sig(it);
        sig.params
            .iter()
            .all(|p| resource_places(env, &p.ty, &owner_param, &own, 0))
            && resource_places(env, &sig.result, &owner_param, &own, 0)
    };
    env.table(module)
        .and_then(|tb| tb.methods.get(name))
        .into_iter()
        .flat_map(|m| m.values())
        .all(sig_ok)
}

/// Whether every parameter `is` picks in `t` sits where a resource may:
/// bare, in a tuple, an `Option` or a `Result`, or inside a std resource
/// head's arguments (DOC-SPEC 10, rule 6), or in type `own` itself, as a
/// method that gives back a `Cell<T>` does.
fn resource_places(
    env: &Env,
    t: &Ty,
    is: &dyn Fn(&ParamId) -> bool,
    own: &Def,
    depth: usize,
) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Tuple(a) | Ty::Named(Def::Prelude("Option" | "Result"), a) => a
            .iter()
            .all(|x| resource_places(env, x, is, own, depth + 1)),
        Ty::Named(d, a) if d == own => a
            .iter()
            .all(|x| resource_places(env, x, is, own, depth + 1)),
        Ty::Named(d, _) if std_resource_head(env, d) => true,
        Ty::Named(_, a) | Ty::Union(a) => a.iter().all(|x| !mentions(x, is, depth + 1)),
        Ty::Fn(ps, r) => {
            ps.iter().all(|(_, x)| !mentions(x, is, depth + 1)) && !mentions(r, is, depth + 1)
        }
        _ => true,
    }
}

/// Whether `t` mentions a parameter `is` picks.
fn mentions(t: &Ty, is: &dyn Fn(&ParamId) -> bool, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Param(q) => is(q),
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| mentions(x, is, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| mentions(x, is, depth + 1)) || mentions(r, is, depth + 1)
        }
        _ => false,
    }
}

/// E0422 or E0506, with its message, when resource type `head` takes
/// type argument `arg`, which must be finished, where it cannot finish it
/// (DOC-SPEC 10, rule 6; `Env::head_arg_code`).
pub(super) fn head_arg_error(
    env: &Env,
    head: &Ty,
    arg: &Ty,
    shown: &dyn Fn(&Ty) -> String,
) -> Option<(&'static str, String)> {
    let code = env.head_arg_code(head, arg)?;
    let (hn, an) = (shown(head), shown(arg));
    let message = if code == "resource-storage-forbidden" {
        format!(
            "`{an}` must be finished by its own named method, which `{hn}`, a std resource type, cannot run: it cannot be a std resource type's argument; keep it in a `let` binding or a field of a resource type that declares `requires`"
        )
    } else {
        let name = match head {
            Ty::Named(Def::Pkg { name, .. }, _) => name.to_string(),
            _ => hn.clone(),
        };
        format!(
            "`{hn}` takes `{an}`, which must be finished, as a type argument, but `{name}` declares no `requires`: a type argument is treated as a field; name the `take self` methods that finish `{name}`, as in `resource type {name}<…> requires finish = …`"
        )
    };
    Some((code, message))
}

/// Whether every use of type parameter `p` in `sig` (its parameters, its
/// result and its receiver) is inside a resource type's arguments, as `S`
/// is in `count_lines<S: stream.Source>(source: stream.Reader<S>)`. Such a
/// parameter may stand for a resource (decision SL-29); one that appears
/// bare, as in `fn two<S>(s: take S) -> (S, S)`, may not.
pub(super) fn only_in_resources(env: &Env, sig: &Sig, p: &ParamId) -> bool {
    fn walk(env: &Env, t: &Ty, p: &ParamId, inside: bool, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        match t {
            Ty::Param(q) => q != p || inside,
            Ty::Named(d, a) => {
                let inside = inside || resource_head(env, d);
                a.iter().all(|x| walk(env, x, p, inside, depth + 1))
            }
            Ty::Tuple(a) | Ty::Union(a) => a.iter().all(|x| walk(env, x, p, inside, depth + 1)),
            Ty::Fn(ps, r) => {
                ps.iter().all(|(_, x)| walk(env, x, p, inside, depth + 1))
                    && walk(env, r, p, inside, depth + 1)
            }
            _ => true,
        }
    }
    let bounds: Vec<Ty> = sig
        .tparams
        .iter()
        .flat_map(|q| env.bounds(q))
        .flat_map(|b| b.args)
        .collect();
    let types = || {
        sig.params
            .iter()
            .map(|x| &x.ty)
            .chain(std::iter::once(&sig.result))
            .chain(sig.receiver.as_ref().map(|(_, t)| t))
            .chain(&bounds)
    };
    // A parameter its declaration writes but its lowered signature does
    // not use sits only under a type that lowered to `Unknown` (one too
    // deep, E0254, or given the wrong number of arguments, E0200): it is
    // not known to sit inside a resource type, and that type's diagnostic
    // is the one. A parameter the declaration never writes keeps its
    // reading whatever else in the signature is unknown.
    let is = |q: &ParamId| q == p;
    if !types().any(|t| mentions(t, &is, 0))
        && types().any(|t| has_unknown(t, 0))
        && written_in_header(env, p)
    {
        return false;
    }
    // A bound's type argument is a use outside a resource type's
    // arguments too: `K: Conv<S>` with a resource for `S` would give an
    // interface a resource (decision GN-27).
    types().all(|t| walk(env, t, p, false, 0))
}

/// Whether the declaration that owns type parameter `p` names it, unqualified,
/// in its header: a bound, a parameter type, the result, or an `impl`'s
/// interface and target. A body is not read.
fn written_in_header(env: &Env, p: &ParamId) -> bool {
    let Some(ast) = env.ast(p.unit) else {
        return false;
    };
    ast.nodes(p.owner)
        .filter(|&c| {
            ast.kind(c).is_some_and(|k| {
                k.is_type() || matches!(k, SyntaxKind::TypeParams | SyntaxKind::ParamList)
            })
        })
        .any(|c| {
            ast.tree().preorder_from(c).any(|ev| {
                matches!(ev, WalkEvent::Enter(n)
                    if ast.kind(n) == Some(SyntaxKind::PathType)
                        && ast.qualifier(n).is_none()
                        && ast.upper(n).is_some_and(|t| ast.text(t) == &*p.name))
            })
        })
}

/// Whether type parameter `p` sits, somewhere in its function's signature,
/// inside the arguments of a resource type that declares `requires`: a
/// value of it is then one to finish (DOC-SPEC 10 rule 6; decision SL-38b).
fn in_required_head(env: &Env, p: &ParamId) -> bool {
    let sig = env.sig(p.unit, p.owner, None);
    let is = |q: &ParamId| q == p;
    let head = |t: &Ty, _: usize| {
        matches!(t, Ty::Named(d, a)
            if resource_head(env, d)
                && env.requires_names(t).is_some()
                && a.iter().any(|x| mentions(x, &is, 0)))
    };
    sig.params
        .iter()
        .map(|x| &x.ty)
        .chain(std::iter::once(&sig.result))
        .chain(sig.receiver.as_ref().map(|(_, t)| t))
        .any(|t| any_sub(t, 0, &head))
}

/// The interface that owner parameter `p` is given to as a type argument,
/// if any, in a bound of one of `params`, the owner's own and the called
/// member's (decision GN-27b).
fn owner_param_iface(env: &Env, p: &ParamId, params: &[ParamId]) -> Option<Def> {
    let names = |t: &Ty| any_sub(t, 0, &|s, _| matches!(s, Ty::Param(q) if q == p));
    params
        .iter()
        .flat_map(|q| env.bounds(q))
        .find(|b| b.args.iter().any(names))
        .map(|b| b.iface)
}

/// What a second-class value is, for a message.
pub(super) fn what(t: &Ty) -> &'static str {
    match t {
        Ty::Named(Def::Prelude("Task"), _) => "a task",
        Ty::Named(Def::Std(..), _) => "a value that holds a capability",
        _ => "a capability",
    }
}

/// A resource named in the body of a std `update`, or in a literal of the
/// body, whose field path decides what is captured.
pub(super) struct PathCapture {
    /// The name.
    name: u32,
    ty: Ty,
    /// The binding, and the outermost closure that captures it.
    id: usize,
    lambda: u32,
    /// The body of the `update`.
    body: u32,
    /// The scoped literals around the body that use the resource.
    scoped: Vec<(u32, bool)>,
}

impl PathCapture {
    pub(super) fn is_at(&self, name: u32) -> bool {
        self.name == name
    }
}

impl Walk<'_, '_> {
    /// [`super::Facts::captured_fields`], for lowering.
    pub(super) fn captured_fields(&mut self) {
        let mut around: Option<Span> = None;
        // The outer literal of two comes first, and its walk is the inner's.
        for l in std::mem::take(&mut self.update_bodies).into_iter().rev() {
            let at = self.ast.span(l);
            if around.is_some_and(|s| s.start <= at.start && at.end <= s.end) {
                continue;
            }
            around = Some(at);
            for ev in self.ast.tree().preorder_from(l) {
                let WalkEvent::Enter(n) = ev else { continue };
                if self.facts.fields.contains(&n)
                    && let Some(t) = self.lin.place_tys.get(&n)
                {
                    self.facts.captured_fields.insert(n, self.tab.settle(t));
                }
            }
        }
    }

    /// E0440 at each written type that stores a second-class type: a type
    /// argument, a tuple element, a field or what a newtype wraps. A
    /// function type's parameters and result are not storage. Returns the callee spans of the calls
    /// that hold one as an explicit type argument: they get no second
    /// report.
    pub(super) fn written_second_class(&mut self) -> Vec<Span> {
        let mut open: Vec<u32> = Vec::new();
        let mut hit: Vec<Span> = Vec::new();
        // `Test` outside a test file is E0800's alone.
        let e0800: HashSet<Span> = self
            .out
            .iter()
            .filter(|d| matches!(d.code, "test-type-forbidden" | "test-bench-misplaced"))
            .map(|d| d.span)
            .collect();
        // A type of this file named like a capability is E0196's alone.
        let declared: HashSet<String> = self
            .ast
            .tree()
            .preorder()
            .filter_map(|ev| match ev {
                WalkEvent::Enter(n)
                    if matches!(
                        self.ast.kind(n),
                        Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl)
                    ) =>
                {
                    self.ast.upper(n).map(|t| self.ast.text(t).to_string())
                }
                _ => None,
            })
            .collect();
        // Type parameters in scope: `fn f<Group>(x: List<Group>)` names one.
        let mut tparams: Vec<(u32, Vec<String>)> = Vec::new();
        // The type already reported E0422: its inner ones are the same
        // mistake.
        let mut stored_resource: Option<u32> = None;
        // A capability type holds capabilities as its parts, and a wrong
        // part has its own report.
        let mut part: Option<u32> = None;
        for ev in self.ast.tree().preorder() {
            match ev {
                WalkEvent::Enter(n) => {
                    let parent = open.last().copied();
                    open.push(n);
                    if part.is_some() {
                        continue;
                    }
                    if self.ast.kind(n) == Some(SyntaxKind::RecordDef)
                        && parent.is_some_and(|d| self.ast.capability_type(d))
                    {
                        part = Some(n);
                        continue;
                    }
                    if self.ast.kind(n).is_some_and(has_type_params) {
                        // A method's owner names the type's parameters.
                        let names = (self.ast.owner(n).into_iter().chain([n]))
                            .flat_map(|o| Env::tparam_names(&self.ast, o))
                            .collect();
                        tparams.push((n, names));
                    }
                    // A field of a type that is not a resource type.
                    if stored_resource.is_none()
                        && self.ast.kind(n) == Some(SyntaxKind::Field)
                        && let Some(&decl) = open
                            .iter()
                            .rev()
                            .find(|&&o| self.ast.kind(o) == Some(SyntaxKind::TypeDecl))
                        && !self.ast.has_keyword(decl, Keyword::Resource)
                        && let Some(ty) = self
                            .ast
                            .nodes(n)
                            .find(|&k| self.ast.kind(k).is_some_and(SyntaxKind::is_type))
                    {
                        let sc = self.env.param_scope(self.unit, decl);
                        if self.field_resource(ty, decl, &sc) {
                            stored_resource = Some(ty);
                        }
                    }
                    // A bound's interface, or an `impl` header's.
                    let iface_args = self.ast.kind(n) == Some(SyntaxKind::Bound)
                        || (self.ast.kind(n) == Some(SyntaxKind::PathType)
                            && parent.is_some_and(|p| self.impl_header_iface(p, n)));
                    if stored_resource.is_none() && iface_args {
                        let owner = tparams.last().map_or(n, |(o, _)| *o);
                        let sc = self.env.param_scope(self.unit, owner);
                        if self.iface_arg_resource(n, &sc) {
                            stored_resource = Some(n);
                        }
                    }
                    if self.ast.kind(n) == Some(SyntaxKind::PathType) && !iface_args {
                        let Some(t) = self.ast.upper(n) else { continue };
                        let name = self.ast.text(t);
                        let wraps = self.ast.qualifier(n).is_none()
                            && HOLDS_RESOURCE.contains(&name)
                            && !declared.contains(name);
                        if stored_resource.is_none()
                            && !wraps
                            && !self.ast.type_args(n).is_empty()
                            && !tparams.iter().any(|(_, ps)| ps.iter().any(|p| p == name))
                        {
                            let owner = tparams.last().map_or(n, |(o, _)| *o);
                            let sc = self.env.param_scope(self.unit, owner);
                            if self.written_resource(n, &sc) {
                                stored_resource = Some(n);
                            }
                        }
                        let within = parent.and_then(|p| self.ast.kind(p));
                        // A newtype is plain data, stored freely, so it
                        // stores what it wraps.
                        let newtype = within == Some(SyntaxKind::NewtypeDef);
                        let stored = newtype
                            || matches!(
                                within,
                                Some(
                                    SyntaxKind::TypeArgs
                                        | SyntaxKind::TupleType
                                        | SyntaxKind::Field
                                )
                            );
                        // A prelude capability by its name; a qualified std
                        // type (`rand.Secure`) by what it lowers to.
                        // `Group<C>` names the capability that opened the
                        // group, and stores none (spec section 8).
                        let of_group = within == Some(SyntaxKind::TypeArgs)
                            && open
                                .len()
                                .checked_sub(3)
                                .and_then(|i| open.get(i))
                                .is_some_and(|&g| self.names_group(g, &declared, &tparams));
                        let own = (self.env.table(self.module))
                            .is_some_and(|tb| tb.capabilities.contains(name));
                        let second = if !stored || of_group {
                            None
                        } else if self.ast.qualifier(n).is_none() && !own {
                            (second_class_prelude(name)
                                && !e0800.contains(&self.ast.span(n))
                                && !tparams.iter().any(|(_, ps)| ps.iter().any(|p| p == name))
                                && !declared.contains(name))
                            .then(|| {
                                let kind = if name == "Task" {
                                    "a task"
                                } else {
                                    "a capability"
                                };
                                (name.to_string(), kind)
                            })
                        } else {
                            let owner = tparams.last().map_or(n, |(o, _)| *o);
                            let sc = self.env.param_scope(self.unit, owner);
                            let t = self.env.lower(&sc, n);
                            self.env
                                .second_class(&t)
                                .then(|| (self.env.show_ty(self.unit, &t), what(&t)))
                        };
                        if let Some((name, kind)) = second {
                            let not = if newtype {
                                "wrapped in a newtype"
                            } else {
                                "stored in a type argument, a tuple or a field"
                            };
                            self.error(
                                "capability-storage-forbidden",
                                self.ast.span(n),
                                format!(
                                    "`{name}` is {kind}, a second-class type: it may be a parameter, a `let` binding or a function's result, but not {not}"
                                ),
                            );
                            // An explicit type argument (`t.forall<Io>(…)`):
                            // the call's callee, which its bound uses name.
                            let grand =
                                open.len().checked_sub(3).and_then(|i| open.get(i)).copied();
                            if let Some(g) = grand
                                && self.ast.kind(g) == Some(SyntaxKind::CallExpr)
                                && let Some(callee) = self.ast.nodes(g).next()
                            {
                                hit.push(self.ast.span(callee));
                            }
                        }
                    }
                }
                WalkEvent::Leave(n) => {
                    open.pop();
                    if part == Some(n) {
                        part = None;
                    }
                    if stored_resource == Some(n) {
                        stored_resource = None;
                    }
                    if tparams.last().is_some_and(|(o, _)| *o == n) {
                        tparams.pop();
                    }
                }
                WalkEvent::Token(_) => {}
            }
        }
        hit
    }

    /// Whether `PathType` `n` names the prelude's `Group`, and no type of
    /// this file or type parameter of that name.
    fn names_group(
        &self,
        n: u32,
        declared: &HashSet<String>,
        tparams: &[(u32, Vec<String>)],
    ) -> bool {
        self.ast.kind(n) == Some(SyntaxKind::PathType)
            && self.ast.qualifier(n).is_none()
            && self.ast.upper(n).map(|t| self.ast.text(t)) == Some("Group")
            && !declared.contains("Group")
            && !(tparams.iter()).any(|(_, ps)| ps.iter().any(|p| p == "Group"))
    }

    /// E0422 at constant `decl` whose declared type `t` is or holds a
    /// resource: a constant is not a place a resource may be, since every
    /// read of it would hand out the one value (DOC-SPEC 10 rule 6;
    /// #850). A collection of resources is reported where it is written.
    pub(super) fn const_resource(&mut self, decl: u32, t: &Ty) {
        let t = &self.tab.resolve(t);
        if !self.resource_value(t) {
            return;
        }
        let span = self
            .ast
            .lower(decl)
            .map(|t| self.ast.token_span(t))
            .unwrap_or_else(|| self.ast.span(decl));
        let tn = self.name_of(t);
        let what = if matches!(t, Ty::Named(d, _) if resource_head(self.env, d)) {
            "is a resource"
        } else {
            "holds a resource"
        };
        self.error(
            "resource-storage-forbidden",
            span,
            format!(
                "`{tn}` {what}, which has one owner: a constant cannot hold one, since every read of it would hand out the same value; make it a function that builds a new one, as in `fn make() -> {tn}`"
            ),
        );
    }

    /// E0440 at a `var` whose value is second-class (spec section 8), or
    /// E0422 at one that holds a resource (spec section 10). A collection
    /// of resources is reported where it is formed or written.
    pub(super) fn var_second_class(&mut self, stmt: u32, t: &Ty) {
        let t = self.tab.resolve(t);
        let span = self
            .ast
            .lower(stmt)
            .map(|t| self.ast.token_span(t))
            .unwrap_or_else(|| self.ast.span(stmt));
        if !self.env.second_class(&t) {
            let tn = self.name_of(&t);
            if self.resource_value(&t) {
                self.error(
                    "resource-storage-forbidden",
                    span,
                    format!(
                        "`{tn}` holds a resource, which has one owner: it cannot be held in a `var`; bind it with `let`"
                    ),
                );
            } else if let Some(p) = self.maybe_resource_value(&t) {
                let why = self.may_hold(&t, &p);
                self.error(
                    "resource-storage-forbidden",
                    span,
                    format!(
                        "{why}; a resource has one owner, so it cannot be held in a `var`; bind it with `let`"
                    ),
                );
            }
            return;
        }
        let kind = what(&t);
        let tn = self.name_of(&t);
        self.error(
            "capability-storage-forbidden",
            span,
            format!(
                "`{tn}` is {kind}, a second-class value: it cannot be held in a `var`; bind it with `let`"
            ),
        );
    }

    /// The report at `span`, the argument of a call that makes a value of
    /// interface `made` from a value of type `t`, when `t` is what no
    /// closure may capture (decision IF-4): E0440 for a second-class value,
    /// E0422 for one that holds a resource, E0421 for one that may.
    pub(super) fn iface_holds(&self, t: &Ty, made: &str, span: Span) -> Option<Diagnostic> {
        let tn = self.name_of(t);
        let (code, message) = if self.env.second_class(t) {
            let kind = what(t);
            (
                "capability-storage-forbidden",
                format!(
                    "`{tn}` is {kind}, a second-class value: a value of `{made}` cannot hold it; a method that needs it takes it as a parameter"
                ),
            )
        } else if self.resource_value(t) {
            (
                "resource-storage-forbidden",
                format!(
                    "`{tn}` holds a resource, which has one owner: a value of `{made}` is copied freely, so it cannot hold one; pass the resource itself"
                ),
            )
        } else {
            let p = self.maybe_resource_value(t)?;
            let why = self.may_hold(t, &p);
            (
                "closure-resource-capture-forbidden",
                format!(
                    "{why}; a value of `{made}` is copied freely, so it cannot hold one: pass the value itself"
                ),
            )
        };
        Some(Diagnostic::error(code, span, message))
    }

    /// Whether `t` stores a second-class type inside it (`Option<Io>`,
    /// `(Io, Int)`): such a type is written somewhere and reported there.
    /// A bare `Io` is not storage and was never reported.
    pub(super) fn stores(&self, t: &Ty) -> bool {
        let t = self.tab.resolve(t);
        !self.env.second_class(&t) && self.env.holds_second_class(&t)
    }

    /// Whether expectation `e` is a written type that stores a
    /// second-class type. One with a type variable in it was inferred, so
    /// nothing reported it yet.
    pub(super) fn reported(&self, e: &Expect) -> bool {
        matches!(e, Expect::Ty(t) if !has_var(t, 0) && self.stores(t))
    }

    /// Whether a value of `t` holds a resource and is not itself a
    /// collection (one of those is reported where it is formed or
    /// written). One holding a second-class value is E0440's.
    fn resource_value(&self, t: &Ty) -> bool {
        !stores_resource(self.env, t, 0)
            && !self.env.holds_second_class(t)
            && self.env.holds_resource(t) == Tri::Yes
    }

    /// `t` with each type parameter that may stand for a resource in a
    /// body put as one, and the first such parameter: a function's
    /// parameter that its signature uses only inside resource types'
    /// arguments, and that `Data` does not bound (DOC-SPEC 10 rule 6,
    /// DOC-SPEC 6 "Checked at the definition"; decision SL-38). A resource
    /// type's `impl` parameter already holds one (`Env::holds_resource`).
    /// `None` when `t` has no such parameter.
    fn as_resource(&self, t: &Ty) -> Option<(Ty, ParamId)> {
        let may = |q: &ParamId| self.may_be_resource(q);
        let p = find_param(t, 0, &may)?;
        let resource = Ty::Named(Def::Std("fs", "File"), Vec::new());
        let map = |q: &ParamId| may(q).then(|| resource.clone());
        Some((subst(t, &map, 0), p))
    }

    /// Whether function type parameter `q` may stand for a resource in its
    /// body, as [`Self::as_resource`] reads it.
    fn may_be_resource(&self, q: &ParamId) -> bool {
        let env = self.env;
        if let Some(&b) = self.may_resource.borrow().get(q) {
            return b;
        }
        let b = env.ast(q.unit).and_then(|a| a.kind(q.owner)) == Some(SyntaxKind::FnDecl)
            && !env.data_bounded(q)
            && only_in_resources(env, &env.sig(q.unit, q.owner, None), q);
        self.may_resource.borrow_mut().insert(q.clone(), b);
        b
    }

    /// Whether a value of `t`, which [`Env::holds_resource`] leaves
    /// unknown, holds a resource once each type parameter that may stand
    /// for one is one: the caller may pass one, so it is never copied (DOC-SPEC
    /// 10 rules 1 and 6; decision SL-38b). `Some(must)`, where `must` says
    /// one such parameter sits, in its function's signature, inside a
    /// resource type that declares `requires`: such a value is one to
    /// finish. `None` for any other type, and for one that stores a
    /// resource (E0422's where it is written).
    pub(super) fn maybe_holds(&self, t: &Ty) -> Option<bool> {
        let env = self.env;
        if env.holds_resource(t) != Tri::Unknown {
            return None;
        }
        let (r, _) = self.as_resource(t)?;
        if env.holds_linear(&r) != Tri::Yes
            || stores_resource(env, &r, 0)
            || self.env.holds_second_class(&r)
        {
            return None;
        }
        let must = find_param(t, 0, &|q| {
            self.may_be_resource(q) && in_required_head(env, q)
        })
        .is_some();
        Some(must)
    }

    /// Whether a value of `t` is, or may be, a resource: `Env::holds_resource`
    /// (`Env::holds_linear` without `tasks`), or [`Self::maybe_holds`].
    pub(super) fn holds_or_may(&self, t: &Ty, tasks: bool) -> bool {
        let holds = if tasks {
            self.env.holds_resource(t)
        } else {
            self.env.holds_linear(t)
        };
        holds == Tri::Yes || self.maybe_holds(t).is_some()
    }

    /// Why type parameter `p`, for which [`Self::as_resource`] holds, may
    /// be a resource.
    fn may_be(&self, p: &ParamId) -> String {
        let f = self
            .env
            .ast(p.unit)
            .and_then(|a| a.lower(p.owner).map(|k| a.text(k).to_string()))
            .unwrap_or_default();
        format!(
            "`{}` may be a resource, since every use of it in `{f}`'s signature sits inside a resource type's arguments",
            p.name
        )
    }

    /// Why a value of `t` may hold a resource, through parameter `p`.
    fn may_hold(&self, t: &Ty, p: &ParamId) -> String {
        let why = self.may_be(p);
        if matches!(t, Ty::Param(q) if q == p) {
            return why;
        }
        format!("`{}` may hold a resource: {why}", self.name_of(t))
    }

    /// The parameter that makes a value of `t` hold a resource in a body
    /// when [`Self::resource_value`] does not say so already.
    fn maybe_resource_value(&self, t: &Ty) -> Option<ParamId> {
        if self.resource_value(t) {
            return None;
        }
        let (r, p) = self.as_resource(t)?;
        self.resource_value(&r).then_some(p)
    }

    /// Whether `t` gives a resource as a type argument, a type parameter
    /// that may stand for one counted as one.
    fn stores_maybe(&self, t: &Ty) -> bool {
        stores_resource(self.env, t, 0)
            || self
                .as_resource(t)
                .is_some_and(|(r, _)| stores_resource(self.env, &r, 0))
    }

    /// Whether expectation `e` is a written type that gives a resource as
    /// a type argument, reported E0422 where it is written.
    fn reported_resource(&self, e: &Expect) -> bool {
        matches!(e, Expect::Ty(t) if !has_var(t, 0) && self.stores_maybe(&self.tab.resolve(t)))
    }

    /// E0422 when field type `ty` of type declaration `decl`, which is not
    /// a resource type, holds a resource (spec section 10, rule 5).
    fn field_resource(&mut self, ty: u32, decl: u32, sc: &Scope) -> bool {
        let t = self.env.lower(sc, ty);
        // A type argument holding one is reported at its type.
        if self.env.holds_second_class(&t)
            || self.env.holds_resource(&t) != Tri::Yes
            || stores_resource(self.env, &t, 0)
        {
            return false;
        }
        let tn = self.env.show_ty(self.unit, &t);
        let owner = self
            .ast
            .upper(decl)
            .map(|u| self.ast.text(u).to_string())
            .unwrap_or_default();
        self.error(
            "resource-storage-forbidden",
            self.ast.span(ty),
            format!(
                "this field holds `{tn}`, a resource, but `{owner}` is not a resource type: only a resource type may own one; write `resource type {owner}`"
            ),
        );
        true
    }

    /// Whether `n` is the interface `impl` header `imp` implements.
    fn impl_header_iface(&self, imp: u32, n: u32) -> bool {
        self.ast.kind(imp) == Some(SyntaxKind::ImplDecl)
            && self
                .ast
                .nodes(imp)
                .find(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
                == Some(n)
    }

    /// E0422 at a resource written as an interface's type argument, in a
    /// bound or an `impl` header (DOC-SPEC 6 "Type arguments", 10 rule 6;
    /// decision GN-27): an interface is not `Option`, `Result`, a resource
    /// type or a function, so it takes none. An argument that is itself a
    /// collection of resources is reported where it is written.
    fn iface_arg_resource(&mut self, n: u32, sc: &Scope) -> bool {
        let Some(args) = self.ast.node_of(n, SyntaxKind::TypeArgs) else {
            return false;
        };
        let kids: Vec<u32> = self
            .ast
            .nodes(args)
            .filter(|&c| self.ast.kind(c).is_some_and(SyntaxKind::is_type))
            .collect();
        for k in kids {
            let a = self.env.lower(sc, k);
            let wraps = match &a {
                Ty::Named(d, _) if resource_head(self.env, d) => true,
                Ty::Named(Def::Prelude(c), _) => HOLDS_RESOURCE.contains(c),
                Ty::Tuple(_) => true,
                _ => false,
            };
            if !wraps
                || self.env.holds_second_class(&a)
                || self.env.holds_resource(&a) != Tri::Yes
                || resource_collection(self.env, &a, 0)
            {
                continue;
            }
            let tn = self.env.show_ty(self.unit, &a);
            let what = if matches!(&a, Ty::Named(d, _) if resource_head(self.env, d)) {
                "is a resource"
            } else {
                "holds a resource"
            };
            self.error(
                "resource-storage-forbidden",
                self.ast.span(k),
                format!(
                    "`{tn}` {what}, and an interface's type argument cannot hold one: only `Option`, `Result`, a resource type or a function may take a resource as a type argument"
                ),
            );
            return true;
        }
        false
    }

    /// E0422 when written generic type `n`, read in scope `sc`, gives a
    /// resource as a type argument, and is not `Option` or `Result` (spec
    /// sections 6 and 10, rule 5).
    fn written_resource(&mut self, n: u32, sc: &Scope) -> bool {
        let t = self.env.lower(sc, n);
        let Ty::Named(def, args) = &t else {
            return false;
        };
        if resource_head(self.env, def) {
            let arg_nodes: Vec<u32> = self
                .ast
                .node_of(n, SyntaxKind::TypeArgs)
                .map(|l| self.ast.nodes(l).collect())
                .unwrap_or_default();
            for (i, a) in args.iter().enumerate() {
                let unit = self.unit;
                let env = self.env;
                if let Some((code, message)) = head_arg_error(env, &t, a, &|x| env.show_ty(unit, x))
                {
                    let at = arg_nodes
                        .get(i)
                        .map_or(self.ast.span(n), |&k| self.ast.span(k));
                    self.error(code, at, message);
                    return true;
                }
            }
            return false;
        }
        if matches!(def, Def::Prelude(c) if HOLDS_RESOURCE.contains(c))
            || resource_head(self.env, def)
        {
            return false;
        }
        let holds =
            |a: &Ty| !self.env.holds_second_class(a) && self.env.holds_resource(a) == Tri::Yes;
        // A type parameter that may stand for a resource (SL-38).
        let maybe = if args.iter().any(holds) {
            None
        } else {
            match self.as_resource(&t) {
                Some((Ty::Named(_, r), p)) if r.iter().any(holds) => Some(p),
                _ => return false,
            }
        };
        let tn = self.env.show_ty(self.unit, &t);
        let collection = matches!(def, Def::Prelude(c) if COLLECTIONS.contains(c));
        let message = match (collection, maybe) {
            (true, None) => format!(
                "`{tn}` is a collection of resources: a resource has one owner, so it cannot be an element; keep each in a `let` binding or a field of another resource type"
            ),
            (false, None) => format!(
                "`{tn}` gives a resource as a type argument: only `Option` and `Result` may hold one; keep it in a `let` binding or a field of a resource type"
            ),
            (true, Some(p)) => format!(
                "`{tn}` may be a collection of resources: {}; a resource has one owner, so it cannot be an element; keep each in a `let` binding or a field of a resource type",
                self.may_be(&p)
            ),
            (false, Some(p)) => format!(
                "`{tn}` may give a resource as a type argument: {}; only `Option` and `Result` may hold one; keep it in a `let` binding or a field of a resource type",
                self.may_be(&p)
            ),
        };
        self.error("resource-storage-forbidden", self.ast.span(n), message);
        true
    }

    /// Records the type variables of a call that a type reported elsewhere
    /// decides: its written expected type (`Ok(io)` returned as
    /// `Result<Io, F>`), and, for a resource, a parameter's, as its
    /// argument decided it. Those type arguments get no second report; the
    /// call's other type arguments are still judged (decision FL-7). Those
    /// an inferred expected type decides are [`Self::expected_vars`]'. A
    /// capability an argument brings is [`Self::capability_uses`]'s.
    pub(super) fn expected_second_class(&mut self, e: &Expect, params: &[Ty], result: &Ty) {
        let mut vars = Vec::new();
        for p in params {
            let r = self.tab.resolve(p);
            if self.stores(&r) || self.stores_maybe(&r) {
                var_ids(p, &mut vars, 0);
            }
        }
        let stores = self.reported(e);
        if stores || self.reported_resource(e) {
            let mut written = Vec::new();
            var_ids(result, &mut written, 0);
            if stores {
                self.sc_vars.extend(written.iter().copied());
            }
            vars.extend(written);
        }
        if let Expect::Ty(t) = e
            && !stores
        {
            self.expected_vars(t, result, 0);
        }
        self.resource_vars.extend(vars);
    }

    /// E0440 at the elements of a tuple or list expression that are
    /// second-class, unless the expected type already holds one (written,
    /// and reported where it is written).
    pub(super) fn element_second_class(
        &mut self,
        kind: SyntaxKind,
        kids: &[(u32, Ty)],
        e: &Expect,
    ) {
        if self.reported(e) {
            return;
        }
        let container = if kind == SyntaxKind::TupleExpr {
            "a tuple"
        } else {
            "a list"
        };
        let list = kind == SyntaxKind::ListExpr && !self.reported_resource(e);
        for (e, t) in kids {
            let t = self.tab.resolve(t);
            if list && self.resource_value(&t) {
                let tn = self.name_of(&t);
                self.error(
                    "resource-storage-forbidden",
                    self.ast.span(*e),
                    format!(
                        "`{tn}` holds a resource, which has one owner: it cannot be an element of a list; pass it on its own"
                    ),
                );
                return;
            }
            if list && let Some(p) = self.maybe_resource_value(&t) {
                let why = self.may_hold(&t, &p);
                self.error(
                    "resource-storage-forbidden",
                    self.ast.span(*e),
                    format!(
                        "{why}; a resource has one owner, so it cannot be an element of a list; pass it on its own"
                    ),
                );
                return;
            }
            if self.env.second_class(&t) {
                let tn = self.name_of(&t);
                self.stored_elements.insert(*e);
                self.error(
                    "capability-storage-forbidden",
                    self.ast.span(*e),
                    format!(
                        "`{tn}` is {}, a second-class value: it cannot be stored in {container}; pass it on its own",
                        what(&t)
                    ),
                );
                return;
            }
        }
    }

    /// E0422 at a call of a method that gives its owner's parameter `p` to
    /// an interface as a type argument, in a bound of one of `params`, where `p` is given `t`: a type parameter in scope that
    /// may stand for a resource, or a type that holds one (DOC-SPEC 6
    /// "Checked at the definition", 10 rule 6; decision GN-27b). An
    /// interface's type argument holds no resource. `Some(true)` when `t`
    /// holds a resource, `Some(false)` when a parameter only may.
    pub(super) fn impl_param_resource(
        &mut self,
        p: &ParamId,
        t: &Ty,
        params: &[ParamId],
        span: Span,
    ) -> Option<bool> {
        const ONLY: &str = "only `Option`, `Result`, a resource type or a function may take a resource as a type argument";
        let iface = owner_param_iface(self.env, p, params)?;
        let iname = self.env.def_name(self.unit, &iface);
        let env = self.env;
        // A function's parameter its signature holds only inside resource
        // types, or a resource type's owner parameter (decision SL-29).
        let may_be_resource = |q: &ParamId| match env.ast(q.unit).and_then(|a| a.kind(q.owner)) {
            Some(SyntaxKind::FnDecl) => only_in_resources(env, &env.sig(q.unit, q.owner, None), q),
            Some(SyntaxKind::Owner) => env.holds_resource(&Ty::Param(q.clone())) == Tri::Yes,
            _ => false,
        };
        let (message, resource) = if let Some(s) = find_param(t, 0, &may_be_resource) {
            let why = if env.ast(s.unit).and_then(|a| a.kind(s.owner)) == Some(SyntaxKind::Owner) {
                "it is a resource type's parameter"
            } else {
                "its signature uses it only inside resource types"
            };
            let m = format!(
                "`{}` may stand for a resource ({why}), and this method gives it to interface `{iname}` as a type argument, which cannot hold one: {ONLY}",
                s.name
            );
            (m, false)
        } else if !self.env.holds_second_class(t) && env.holds_resource(t) == Tri::Yes {
            let tn = self.name_of(t);
            let what = if matches!(t, Ty::Named(d, _) if resource_head(env, d)) {
                "is a resource"
            } else {
                "holds a resource"
            };
            let m = format!(
                "`{tn}` {what}, and this method gives its type's `{}` to interface `{iname}` as a type argument, which cannot hold one: {ONLY}",
                p.name
            );
            (m, true)
        } else {
            return None;
        };
        self.error("resource-storage-forbidden", span, message);
        Some(resource)
    }

    /// E0440 at `span` for type argument `t`, second-class, of `callee`'s
    /// parameter `param`: `Some(io)`, `identity(io)` (spec section 6).
    /// [`Self::capability_uses`] says which calls have one.
    pub(super) fn type_arg_second_class(
        &mut self,
        t: &Ty,
        callee: &str,
        param: &ParamId,
        span: Span,
    ) {
        let tn = self.name_of(t);
        self.error(
            "capability-storage-forbidden",
            span,
            format!(
                "`{callee}`'s type argument `{}` would be `{tn}`, {}, a second-class type: a type argument cannot be one",
                param.name,
                what(t)
            ),
        );
    }

    /// E0422 when a call's type argument `t`, which is not second-class,
    /// holds a resource its parameter may not; whether the use is settled,
    /// so that no bound is judged.
    /// A type parameter of an owner is decided by the receiver's type,
    /// which is reported where written or made; a call with no receiver
    /// (`Box.of(f)`) decides it itself.
    /// A resource may stand for a parameter whose every use in the
    /// signature is a resource type's argument, which is that type's field
    /// (decision SL-29): `count_lines<S: stream.Source>` over a file. A
    /// non-resource type's owner parameter, called with no receiver
    /// (`Plain.wrap(take r)`), is judged as a function's is (SL-38c).
    #[expect(
        clippy::too_many_arguments,
        reason = "one call site, each argument distinct"
    )]
    pub(super) fn type_arg_held(
        &mut self,
        var: &Ty,
        t: &Ty,
        (owner_kind, received, wrapped): (Option<SyntaxKind>, bool, bool),
        callee: &str,
        param: &ParamId,
        span: Span,
        built: Option<&Ty>,
    ) -> bool {
        let owned = owner_kind == Some(SyntaxKind::Owner);
        if wrapped || (owned && (received || !self.plain_owner_param(param))) {
            return self.head_arg(t, span, built);
        }
        self.type_arg_resource(var, t, callee, &param.name, span)
    }

    /// Whether `p` is a parameter of an owner of the package whose type is not a
    /// resource type: only a resource type's argument is its field
    /// (DOC-SPEC 10 rule 6).
    fn plain_owner_param(&self, p: &ParamId) -> bool {
        let env = self.env;
        !env.std.is_owner_param(p)
            && matches!(
                env.param_self(p),
                Some(Ty::Named(ref d @ Def::Pkg { .. }, _)) if !resource_head(env, d)
            )
    }

    /// E0440 at each closure whose result is second-class: a closure
    /// outlives the call that made it, so returning one from it stores it
    /// (spec section 8). Judged after the walk, once its result is known.
    pub(super) fn closure_results(&mut self) {
        for (lambda, t) in std::mem::take(&mut self.closures) {
            let t = self.tab.resolve(&t);
            if !self.env.second_class(&t) {
                continue;
            }
            let at = self
                .ast
                .tokens(lambda)
                .next()
                .map(|k| self.ast.token_span(k))
                .unwrap_or_else(|| self.ast.span(lambda));
            let tn = self.name_of(&t);
            self.error(
                "capability-storage-forbidden",
                at,
                format!(
                    "this closure returns `{tn}`, {}, a second-class value: a closure outlives the call that made it, so it cannot return one; pass it where it is needed",
                    what(&t)
                ),
            );
        }
    }

    /// E0422 when a call's type argument holds a resource and the callee
    /// is not `Option`'s or `Result`'s (`dup(h)` with `fn dup<T>(x: T)`).
    /// One decided by a type already reported is not reported again.
    /// E0422 or E0506 when a call that builds resource type `built`
    /// (`Cell(f)`, `stream.Reader.over(take s)`) gives it type argument
    /// `t`, which must be finished, where that type cannot finish it: the
    /// argument is treated as its field (DOC-SPEC 10, rule 6).
    fn head_arg(&mut self, t: &Ty, span: Span, built: Option<&Ty>) -> bool {
        let Some(head @ Ty::Named(def, args)) = built else {
            return false;
        };
        if !resource_head(self.env, def) || !args.contains(t) {
            return false;
        }
        let (unit, env) = (self.unit, self.env);
        let Some((code, message)) = head_arg_error(env, head, t, &|x| env.show_ty(unit, x)) else {
            return false;
        };
        self.error(code, span, message);
        true
    }

    /// Whether `t` is `testing.handle`'s `R` at callee `node` and not
    /// second-class: the resource it makes, exempt from E0422 as `Option`'s
    /// argument is (decision SH-7). A resource nested in it is E0422 where
    /// its type is written.
    pub(super) fn handle_made(&self, node: u32, t: &Ty) -> bool {
        self.facts
            .std
            .get(&node)
            .is_some_and(|f| f.owner == "testing" && f.name == "handle" && !f.method)
            && !self.env.second_class(t)
    }

    fn type_arg_resource(
        &mut self,
        var: &Ty,
        t: &Ty,
        callee: &str,
        param: &str,
        span: Span,
    ) -> bool {
        if ["Some", "None", "Ok", "Err"].contains(&callee) || self.env.holds_second_class(t) {
            return false;
        }
        // A type parameter that may stand for a resource (SL-38).
        let maybe = if self.env.holds_resource(t) == Tri::Yes {
            None
        } else {
            match self.as_resource(t) {
                Some((r, p)) if self.env.holds_resource(&r) == Tri::Yes => Some(p),
                _ => return false,
            }
        };
        if matches!(var, Ty::Var(v) if self.resource_vars.contains(v))
            || self.sc_written.contains(&span)
        {
            return true;
        }
        let tn = self.name_of(t);
        // A constructor of a generic type (`Box(h)`) builds a value of it.
        let fix = if callee.starts_with(|c: char| c.is_ascii_uppercase()) && !callee.contains('.') {
            "declare a resource type that holds it"
        } else {
            "write the function for the resource type itself"
        };
        let holds = match maybe {
            None => "which holds a resource".to_string(),
            Some(p) => format!("and {}", self.may_hold(t, &p)),
        };
        self.error(
            "resource-storage-forbidden",
            span,
            format!(
                "`{callee}`'s type argument `{param}` would be `{tn}`, {holds}: only `Option` and `Result` may hold one; {fix}"
            ),
        );
        true
    }

    /// E0441 or E0421 when name `n`, of type `t`, is a binding an
    /// enclosing closure captures: a second-class value or a resource
    /// (spec sections 5, 8 and 10). Once per binding and closure.
    pub(super) fn check_capture(&mut self, n: u32, t: &Ty) {
        let Some(&(id, lambda)) = self.res.captures.get(&n) else {
            return;
        };
        self.report_capture(n, t, id, lambda);
    }

    /// E0441 or E0421 when a name bound outside every closure, `self` in
    /// a method ([`SELF_ID`]) or `result` in an `ensures` clause
    /// ([`RESULT_ID`], spec section 12), is used inside one: the outermost
    /// closure captures it.
    pub(super) fn check_outer_capture(&mut self, n: u32, t: &Ty, id: usize) {
        let Some(lambda) = self.outer_lambda() else {
            return;
        };
        self.report_capture(n, t, id, lambda);
    }

    /// The outermost closure being typed.
    fn outer_lambda(&self) -> Option<u32> {
        let &i = self.lambdas.first()?;
        self.frames.get(i).map(|f| f.node)
    }

    /// Lets a later use of what name `n` names, in the same closure, be
    /// reported: the report at `n` was taken back.
    pub(super) fn forget_capture(&mut self, n: u32) {
        let key = match self.res.captures.get(&n) {
            Some(&k) => Some(k),
            None => {
                let id = if self.ast.has_keyword(n, Keyword::SelfValue) {
                    SELF_ID
                } else {
                    RESULT_ID
                };
                self.outer_lambda().map(|l| (id, l))
            }
        };
        if let Some(k) = key {
            self.capture_seen.remove(&k);
        }
    }

    /// The outermost body of a std `update` being typed, from closure
    /// `outer` in: its frame and its literal.
    fn update_body_in(&self, outer: u32) -> Option<(usize, u32)> {
        let from = self.frames.iter().position(|f| f.node == outer)?;
        (from..self.frames.len()).find_map(|i| {
            let l = self.frames.get(i)?;
            if l.kind != Some(SyntaxKind::Lambda) {
                return None;
            }
            let call = self.frames.get(i.checked_sub(3)?)?;
            let is = call.kind == Some(SyntaxKind::CallExpr)
                && self.facts.update_body(&self.ast, call.node) == Some(l.node);
            is.then_some((i, l.node))
        })
    }

    /// Judges the captures an `update` body left open: one that names a
    /// field path captures the path's value, so the path's type decides,
    /// and any other use captures the whole variable (DOC-SPEC 5,
    /// "Closures"; decision UP-5). Before the linearity pass, which reads
    /// the outcome.
    pub(super) fn judge_captured_paths(&mut self) {
        if self.path_captures.is_empty() {
            return;
        }
        let mut open = std::mem::take(&mut self.path_captures);
        // Node numbers are in source order: the first use has the report.
        open.sort_by_key(|c| c.name);
        open.dedup_by_key(|c| c.name);
        let paths = self.longest_paths();
        for c in open {
            let path = paths.get(&c.name).copied();
            match path.and_then(|p| self.lin.place_tys.get(&p)) {
                // A field that did not resolve has its own error.
                Some(t) if matches!(self.tab.resolve(t), Ty::Unknown) => {
                    if path.is_some_and(|p| self.std_unknown.contains(&p)) {
                        self.refuse_capture(c.name, &c.ty, c.id, c.lambda);
                    }
                    self.lin.capture_errs.insert(c.id);
                }
                Some(t) if !self.one_owner(&self.tab.resolve(t)) => {
                    self.lin.scoped.extend(c.scoped);
                    self.lin.captured_names.insert(c.name);
                    let at = self.lin.captured_paths.entry(c.body).or_default();
                    at.extend(path);
                }
                _ => self.refuse_capture(c.name, &c.ty, c.id, c.lambda),
            }
        }
    }

    /// Whether a closure may not hold a value of `t`: a capability, a task
    /// or a resource, or what holds or may hold one.
    fn one_owner(&self, t: &Ty) -> bool {
        self.env.holds_second_class(t) || self.holds_or_may(t, true)
    }

    /// The longest field path that starts at each name, by the name's
    /// node, or the member of it that did not resolve. A field lowering
    /// reads by name (`Facts::loose_fields`) is no path: the closure
    /// captures the whole variable there.
    fn longest_paths(&self) -> crate::HashMap<u32, u32> {
        let ast = self.ast;
        let mut out = crate::HashMap::new();
        // The fields of the path walked last, inner ones, met again.
        let mut inside = HashSet::new();
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else { continue };
            if ast.kind(n) != Some(SyntaxKind::FieldExpr) || inside.contains(&n) {
                continue;
            }
            let mut cur = n;
            while let Some(next) = ast.nodes(cur).next() {
                if ast.kind(cur) != Some(SyntaxKind::ParenExpr)
                    && !self.facts.fields.contains(&cur)
                    && !(cur == n && self.unresolved_of_name(n))
                {
                    break;
                }
                inside.insert(cur);
                cur = next;
            }
            if cur != n && ast.kind(cur) == Some(SyntaxKind::NameExpr) {
                out.insert(cur, n);
            }
        }
        out
    }

    /// Whether member `n` of a name did not resolve and has its error.
    fn unresolved_of_name(&self, n: u32) -> bool {
        let ast = self.ast;
        let mut base = ast.nodes(n).next();
        while let Some(b) = base
            && ast.kind(b) == Some(SyntaxKind::ParenExpr)
        {
            base = ast.nodes(b).next();
        }
        base.is_some_and(|b| ast.kind(b) == Some(SyntaxKind::NameExpr))
            && !self.facts.loose_fields.contains(&n)
            && !self.std_unknown.contains(&n)
            && (self.lin.place_tys.get(&n))
                .is_some_and(|t| matches!(self.tab.resolve(t), Ty::Unknown))
    }

    /// Whether every closure from `outer` (the outermost one that
    /// captures a name) to frame `until` is a literal
    /// written directly as the argument of `Io.group`, `Io.within`,
    /// `Io.shielded` or `Group.spawn`, which may use a surrounding resource
    /// (spec section 10, rule 7). Each such literal is recorded for the
    /// linearity pass, with whether it is `spawn`'s. With `task`, the
    /// binding of a captured `Task`, only `Io.within` and `Io.shielded`
    /// count: the literals that may capture one (decision TK-27). Each
    /// accepted (literal, task) pair is recorded too.
    fn scoped_path(&mut self, outer: u32, task: Option<usize>) -> Tri {
        let found = match self.scoped_literals(outer, self.frames.len(), task) {
            Ok(found) => found,
            Err(why) => return why,
        };
        if let Some(id) = task {
            self.lin
                .task_caps
                .extend(found.iter().map(|&(l, _)| (l, id)));
        }
        self.lin.scoped.extend(found);
        Tri::Yes
    }

    /// The literals [`Self::scoped_path`] records, of the frames before
    /// `until`; `Err` of its answer when one is not such a literal.
    fn scoped_literals(
        &self,
        outer: u32,
        until: usize,
        task: Option<usize>,
    ) -> Result<Vec<(u32, bool)>, Tri> {
        let Some(from) = self.frames.iter().position(|f| f.node == outer) else {
            return Err(Tri::No);
        };
        let mut found = Vec::new();
        for i in from..until {
            if self.frames.get(i).and_then(|f| f.kind) != Some(SyntaxKind::Lambda) {
                continue;
            }
            let at = |k: usize| i.checked_sub(k).and_then(|j| self.frames.get(j));
            let call = match (at(1), at(2), at(3)) {
                (Some(a), Some(l), Some(c))
                    if a.kind == Some(SyntaxKind::Arg)
                        && l.kind == Some(SyntaxKind::ArgList)
                        && c.kind == Some(SyntaxKind::CallExpr) =>
                {
                    c
                }
                _ => return Err(Tri::No),
            };
            let Some((callee, cty)) = call.kids.first() else {
                return Err(Tri::No);
            };
            let Some(spawn) = self.lin.scoped_callees.get(callee) else {
                // A callee that did not resolve has its own error.
                return Err(if matches!(self.tab.resolve(cty), Ty::Unknown) {
                    Tri::Unknown
                } else {
                    Tri::No
                });
            };
            if task.is_some() && !self.lin.task_callees.contains(callee) {
                return Err(Tri::No);
            }
            if let Some(f) = self.frames.get(i) {
                found.push((f.node, *spawn));
            }
        }
        Ok(found)
    }

    /// Whether a value of `t` is captured as a resource, as one of a type
    /// parameter that may stand for a resource is (decision SL-38b).
    fn captured_as_resource(&self, t: &Ty) -> bool {
        !self.env.holds_second_class(t) && self.holds_or_may(t, true)
    }

    fn report_capture(&mut self, n: u32, t: &Ty, id: usize, lambda: u32) {
        {
            let t = self.tab.resolve(t);
            // A `Task` is captured as a resource by a `within` or
            // `shielded` literal (#746, decision TK-27).
            let task = is_task(&t);
            if task || !self.env.second_class(&t) && self.captured_as_resource(&t) {
                // The body of an `update` captures the field path the name
                // starts, which is typed after it.
                if !task
                    && let Some((at, body)) = self.update_body_in(lambda)
                    && let Ok(scoped) = self.scoped_literals(lambda, at, None)
                {
                    self.path_captures.push(PathCapture {
                        name: n,
                        ty: t,
                        id,
                        lambda,
                        body,
                        scoped,
                    });
                    return;
                }
                match self.scoped_path(lambda, task.then_some(id)) {
                    Tri::Yes => return,
                    Tri::Unknown => {
                        self.lin.capture_errs.insert(id);
                        return;
                    }
                    Tri::No => {}
                }
            }
        }
        self.refuse_capture(n, t, id, lambda);
    }

    /// The report of [`Self::report_capture`] for a value of type `t` that
    /// closure `lambda` may not capture; none for any other.
    fn refuse_capture(&mut self, n: u32, t: &Ty, id: usize, lambda: u32) {
        let name = || match id {
            SELF_ID => "self".to_string(),
            RESULT_ID => "result".to_string(),
            _ => self
                .ast
                .lower(n)
                .map(|x| self.ast.text(x).to_string())
                .unwrap_or_default(),
        };
        if self.capture_seen.contains(&(id, lambda)) {
            return;
        }
        let t = self.tab.resolve(t);
        let at = self
            .ast
            .tokens(lambda)
            .next()
            .map(|k| self.ast.token_span(k))
            .unwrap_or_else(|| self.ast.span(lambda));
        let d = if self.env.second_class(&t) {
            let name = name();
            let tn = self.name_of(&t);
            Diagnostic::error(
                "closure-capability-capture-forbidden",
                self.ast.span(n),
                format!(
                    "this closure captures `{name}`, {} (`{tn}`): a closure that needs it takes it as a parameter",
                    what(&t)
                ),
            )
        } else if self.captured_as_resource(&t) {
            let name = name();
            let tn = self.name_of(&t);
            let what = match self.as_resource(&t) {
                Some((_, p)) if self.env.holds_resource(&t) != Tri::Yes => format!(
                    "`{name}` (`{tn}`), which is never copied: {};",
                    self.may_hold(&t, &p)
                ),
                _ => format!("`{name}`, a resource (`{tn}`), which is never copied:"),
            };
            Diagnostic::error(
                "closure-resource-capture-forbidden",
                self.ast.span(n),
                format!("this closure captures {what} pass it to the closure as a parameter"),
            )
        } else {
            return;
        };
        self.capture_seen.insert((id, lambda));
        // The binding's E0421 is its error: no E0500 for it as well.
        self.lin.capture_errs.insert(id);
        let mut d = d;
        d.related.push(Related {
            span: at,
            message: "the closure".to_string(),
        });
        self.out.push(d);
    }

    /// E0410: one call passes the same variable as `mut` twice, or as
    /// `mut` or `take` and by read (spec section 5). Judged by the root
    /// variable; a read argument counts only when it is a place (decision
    /// FL-4). `mut` beside `take` overlaps too; `take` twice is E0501's
    /// (decision FL-15).
    pub(super) fn overlapping_mut(&mut self, call: u32) {
        let mut seen: Vec<(Root, Pass, u32)> = Vec::new();
        let mut positions: Vec<(u32, Pass)> = Vec::new();
        let mut first: Option<First> = None;
        let callee = self.ast.nodes(call).next();
        if let Some(callee) = callee
            && self.ast.kind(callee) == Some(SyntaxKind::FieldExpr)
            && let Some(base) = self.ast.nodes(callee).next()
        {
            let pass = if self.mut_receivers.contains(&base) {
                Pass::Mut
            } else if self.take_receivers.contains(&base) {
                Pass::Take
            } else {
                Pass::Read
            };
            positions.push((base, pass));
            first = Some(First::Receiver);
        } else if let Some(callee) = callee
            && self.ast.kind(callee) != Some(SyntaxKind::ArgList)
            && (self.ast.kind(given_place(self.ast, callee)) != Some(SyntaxKind::NameExpr)
                || self.place_root_of(callee).is_some())
        {
            // A computed callee (`adder(mut c)(c.n)`) or a local one
            // (`k(reset(mut k))`) is evaluated before the arguments, in
            // the same sequence; a function's name is not (decision FL-24).
            positions.push((callee, Pass::Read));
            first = Some(First::Callee);
        }
        if let Some(list) = self.ast.node_of(call, SyntaxKind::ArgList) {
            for a in self.ast.nodes(list) {
                let Some(e) = self.ast.nodes(a).next() else {
                    continue;
                };
                let pass = if self.ast.has_keyword(a, Keyword::Mut) {
                    Pass::Mut
                } else if self.ast.has_keyword(a, Keyword::Take) {
                    Pass::Take
                } else {
                    Pass::Read
                };
                positions.push((e, pass));
            }
        }
        let in_closure = !self.lambdas.is_empty();
        // The `mut` and `take` positions with a place root, for the nested
        // search below: (index in `positions`, root).
        let mut changed: Vec<(usize, Root)> = Vec::new();
        let mut reported = false;
        for (i, &(e, m)) in positions.iter().enumerate() {
            let Some((root, name, node)) = self.place_root_of(e) else {
                continue;
            };
            // A captured variable cannot change at all (E0420): an overlap
            // on it is no second mistake. A `let` one (E0400) is: making it
            // a `var` leaves the overlap standing. Only that root is
            // skipped: the call's other positions are still judged.
            if self.res.captures.contains_key(&node) || (root == Root::SelfValue && in_closure) {
                continue;
            }
            if m != Pass::Read {
                changed.push((i, root));
            }
            // One report per call; the loop goes on so that every `mut`
            // and `take` position lands in `changed`.
            if !reported
                && let Some(&(_, pm, at)) =
                    seen.iter().find(|(r, pm, _)| *r == root && pm.overlaps(m))
            {
                let first = pm.how();
                let now = m.how();
                let mut d = Diagnostic::error(
                    "call-arguments-overlapping",
                    self.ast.span(e),
                    format!(
                        "`{name}` is passed {now} here and {first} earlier in the same call: a call may change or give away a variable only through one argument, and read it through no other"
                    ),
                );
                d.related.push(Related {
                    span: self.ast.span(at),
                    message: format!("`{name}` is passed {first} here"),
                });
                self.out.push(d);
                self.lin.overlaps.insert(call);
                self.reported_roots.entry(call).or_default().push(root);
                reported = true;
            }
            seen.push((root, m, e));
        }
        if !reported {
            self.nested_overlap(call, &positions, Seq::Call { first }, &[]);
        }
        // This call's own `mut` and `take` positions are change sites for
        // the calls around it, which are judged after it.
        for &(i, root) in &changed {
            if let Some(&(e, m)) = positions.get(i) {
                let how = match m {
                    Pass::Mut if self.mut_receivers.contains(&e) => "passed as `mut self`",
                    Pass::Take if self.take_receivers.contains(&e) => "passed with `take self`",
                    Pass::Take => "passed with `take`",
                    _ => "passed as `mut`",
                };
                self.add_change_site(root, e, how);
            }
        }
    }

    /// E0410 among an operator's operands, a list's or tuple's elements,
    /// an f-literal's placeholders or a `for` range's bounds
    /// (spec section 5, #113): as among a call's arguments, a sub-expression
    /// that changes a variable while it is evaluated must be the only one
    /// to use it.
    pub(super) fn sequence_overlap(&mut self, n: u32, seq: Seq) {
        let mut kids: Vec<u32> = self.ast.nodes(n).collect();
        if matches!(seq, Seq::Range) {
            // A `for` range's bounds follow its pattern; its body is no
            // bound.
            kids.retain(|&e| self.ast.kind(e) != Some(SyntaxKind::Block));
            kids.drain(..kids.len().min(1));
        }
        // A root a part has its E0410 for already (`c` of `c.n + bump(mut c)`
        // inside `c.n + bump(mut c) + bump(mut c)`) is not judged again in
        // the sequence around it, or above: one report per chain and root.
        // Other roots still are.
        let mut done: Vec<Root> = kids
            .iter()
            .filter_map(|&e| self.reported_roots.get(&given_place(self.ast, e)))
            .flatten()
            .copied()
            .collect();
        done.sort();
        done.dedup();
        let positions: Vec<(u32, Pass)> = kids.into_iter().map(|e| (e, Pass::Read)).collect();
        self.nested_overlap(n, &positions, seq, &done);
        if !done.is_empty() {
            self.reported_roots.entry(n).or_default().extend(done);
        }
    }

    /// Records a resource place given away without `take` (into a
    /// constructor or a tuple, or by a `let` of one name; decision FL-14)
    /// as a change site: it changes its root while it is evaluated
    /// (spec section 5, ruling #116).
    pub(super) fn implicit_give(&mut self, e: u32, t: &Ty) {
        let t = self.tab.resolve(t);
        if self.env.holds_resource(&t) != Tri::Yes {
            return;
        }
        // An `if` or `match` gives away the place its taken arm ends in
        // (FL-14's valued tail): every arm's place is a site.
        let mut work = vec![e];
        while let Some(v) = work.pop() {
            let v = given_place(self.ast, v);
            match self.ast.kind(v) {
                Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr) => {
                    if let Some((root, ..)) = self.place_root_of(v) {
                        self.add_change_site(root, v, "given away");
                    }
                }
                Some(SyntaxKind::ExprStmt) => work.extend(self.ast.nodes(v).next()),
                Some(SyntaxKind::Block) => work.extend(self.ast.nodes(v).last()),
                Some(SyntaxKind::IfExpr) => work.extend(self.ast.nodes(v).skip(1)),
                Some(SyntaxKind::MatchExpr) => {
                    let arms: Vec<u32> = self
                        .ast
                        .nodes(v)
                        .skip(1)
                        .filter_map(|arm| self.ast.nodes(arm).nth(1))
                        .collect();
                    work.extend(arms);
                }
                _ => {}
            }
        }
    }

    /// Records an assignment's target as a change site (design 029).
    pub(super) fn assignment_site(&mut self, stmt: u32) {
        if let Some(target) = self.ast.nodes(stmt).next()
            && let Some((root, ..)) = self.place_root_of(target)
        {
            self.add_change_site(root, target, "assigned");
        }
    }

    /// Records that place `e` with root `root` is changed `how`, with the
    /// closures it sits in.
    fn add_change_site(&mut self, root: Root, e: u32, how: &'static str) {
        let span = self.ast.span(e);
        let closures: Vec<Span> = self
            .lambdas
            .iter()
            .filter_map(|&i| self.frames.get(i))
            .map(|f| self.ast.span(f.node))
            .collect();
        self.change_sites.insert(
            (root, span.start, e),
            ChangeSite {
                end: span.end,
                place: given_place(self.ast, e),
                how,
                closures,
            },
        );
    }

    /// E0410 through nesting (spec section 5): an argument that changes a
    /// variable while it is evaluated (passes its root `mut` or `take` to
    /// a nested call, or assigns it) must be the only position of the call,
    /// the receiver included, that names that root. A change inside a
    /// closure is E0420's and is not counted (decision FL-18); a read
    /// inside one is (FL-20). One report per call, at the node in the
    /// later of the two positions (FL-17).
    fn nested_overlap(&mut self, call: u32, positions: &[(u32, Pass)], seq: Seq, done: &[Root]) {
        if positions.len() < 2 {
            return;
        }
        let first = seq.first();
        // A conflict needs two positions, so at least one of them is not
        // the widest, and that one names the root: only the narrower
        // positions are walked, which keeps chains and deep nests cheap.
        let widest = positions
            .iter()
            .enumerate()
            .max_by_key(|(_, (e, _))| {
                let sp = self.ast.span(*e);
                sp.end.saturating_sub(sp.start)
            })
            .map_or(0, |(i, _)| i);
        let mut roots: Vec<Root> = Vec::new();
        let mut seen: HashSet<Root> = HashSet::new();
        for (i, &(e, _)) in positions.iter().enumerate() {
            if i != widest {
                self.roots_named(e, &mut roots, &mut seen);
            }
        }
        let in_closure = !self.lambdas.is_empty();
        // Positions are in source order: a site or a name maps to the one
        // holding it by its start, so each root looks only at the
        // positions that change or name it, not at every pair.
        let spans: Vec<Span> = positions.iter().map(|&(e, _)| self.ast.span(e)).collect();
        let hi = spans.iter().map(|s| s.end).max().unwrap_or(0);
        let mut best: Option<Conflict> = None;
        for root in roots {
            if (root == Root::SelfValue && in_closure) || done.contains(&root) {
                continue;
            }
            let changers = holders(&spans, |from| {
                self.change_sites
                    .range((root, from, 0)..(root, hi, 0))
                    .next()
                    .map(|(&(_, at, _), _)| at)
            });
            if changers.is_empty() {
                continue;
            }
            let named = holders(&spans, |from| {
                self.name_sites
                    .range((root, from, 0)..(root, hi, 0))
                    .next()
                    .map(|&(_, at, _)| at)
            });
            for ai in changers {
                // The report goes to the earliest later position: a pair
                // whose later position is past the best one found cannot
                // win.
                if best.as_ref().is_some_and(|x| ai > x.later.0) {
                    break;
                }
                let Some(&(a, _)) = positions.get(ai) else {
                    continue;
                };
                let Some(site) = self.change_inside(a, root) else {
                    continue;
                };
                // A captured variable cannot change at all (E0420).
                if self
                    .place_root_of(site.place)
                    .is_some_and(|(_, _, n)| self.res.captures.contains_key(&n))
                {
                    break;
                }
                for &bi in &named {
                    if best.as_ref().is_some_and(|x| bi.max(ai) > x.later.0) {
                        break;
                    }
                    if bi == ai {
                        continue;
                    }
                    let Some(&(b, pass)) = positions.get(bi) else {
                        continue;
                    };
                    let Some(touch) = self.touch_in(b, pass, root, seq, first.filter(|_| bi == 0))
                    else {
                        continue;
                    };
                    let change = Use {
                        node: site.node,
                        place: Some(site.place),
                        how: Some(site.how),
                        what: Mention::Nested,
                    };
                    let c = if ai < bi {
                        Conflict {
                            root,
                            changer: ai,
                            later: (bi, touch),
                            earlier: (ai, change),
                            first,
                        }
                    } else {
                        Conflict {
                            root,
                            changer: ai,
                            later: (ai, change),
                            earlier: (bi, touch),
                            first,
                        }
                    };
                    if best.as_ref().is_none_or(|x| c.key(self) < x.key(self)) {
                        best = Some(c);
                    }
                }
            }
        }
        if let Some(c) = best {
            self.report_nested(call, positions, seq, c);
        }
    }

    fn report_nested(&mut self, call: u32, positions: &[(u32, Pass)], seq: Seq, c: Conflict) {
        let (li, later) = c.later;
        let (ei, earlier) = c.earlier;
        let name = self
            .place_root_of(later.node)
            .map(|(_, n, _)| n)
            .unwrap_or_default();
        let place = |i: usize| {
            if let (Some(f), 0) = (c.first, i) {
                f.name()
            } else {
                seq.part()
            }
        };
        let now = later.describe(place(li));
        let before = earlier.describe(place(ei));
        let fix = if [later.how, earlier.how].contains(&Some("assigned")) {
            format!("make the assignment before the {}", seq.whole())
        } else {
            "bind the inner call with `let` first".to_string()
        };
        let a_part = match (c.first, c.changer) {
            (Some(f), 0) => f.name(),
            _ => seq.part(),
        };
        let mut d = Diagnostic::error(
            "call-arguments-overlapping",
            self.ast.span(later.node),
            format!(
                "`{name}` is {now} here, and {before} earlier in the same {whole}: {a_part} that changes a variable must be the only one in its {whole} to use it, so that the order they run in cannot matter; {fix}",
                whole = seq.whole(),
            ),
        );
        d.related.push(Related {
            span: self.ast.span(earlier.node),
            message: format!("`{name}` is {before} here"),
        });
        self.out.push(d);
        self.lin.overlaps.insert(call);
        self.reported_roots.entry(call).or_default().push(c.root);
        // A change site this report names is one root cause: it leaves
        // the index, so no call around this one names it again, and the
        // lookups that pass over it stay cheap.
        for u in [later, earlier] {
            if let Some(p) = u.place {
                self.lin.overlap_gives.insert(p);
                let start = self.ast.span(u.node).start;
                self.change_sites.remove(&(c.root, start, u.node));
            }
        }
        // No E0501 at a use of the root in any position beside the change,
        // a third one included: one root cause. The changing position
        // keeps its own (its order is its own).
        // Spans, not names, so a chain of reports on one root stays
        // near-linear.
        for (j, &(e, _)) in positions.iter().enumerate() {
            if j != c.changer {
                let span = self.ast.span(e);
                self.lin.overlap_quiet.insert(c.root, span.start, span.end);
            }
        }
    }

    /// Whether the use of place `e` sits beside a change of its root that
    /// has its E0410 (design 030): the linearity pass reports no E0501 there.
    pub(super) fn quiet_use(&self, e: u32) -> bool {
        let n = root_node(self.ast, e);
        let root = if self.ast.has_keyword(n, Keyword::SelfValue) {
            Some(Root::SelfValue)
        } else {
            self.res.locals.get(&n).map(|&id| Root::Local(id))
        };
        root.is_some_and(|r| self.lin.overlap_quiet.contains(r, self.ast.span(n).start))
    }

    /// Whether position `b` (passed `pass`) names `root`, and where: the
    /// position itself, a change inside it, or else its first name of
    /// `root`, closures included.
    fn touch_in(
        &self,
        b: u32,
        pass: Pass,
        root: Root,
        seq: Seq,
        first: Option<First>,
    ) -> Option<Use> {
        if let Some((r, _, _)) = self.place_root_of(b)
            && r == root
        {
            let receiver = first.is_some();
            let how = match (pass, first) {
                (Pass::Read, Some(First::Receiver)) => "read as the receiver",
                (Pass::Read, Some(First::Callee)) => "called",
                (Pass::Read, None) if matches!(seq, Seq::Call { .. }) => "passed by read",
                (Pass::Read, None) => "read",
                (Pass::Mut, _) if receiver => "passed as `mut self`",
                (Pass::Mut, _) => "passed as `mut`",
                (Pass::Take, _) if receiver => "passed with `take self`",
                (Pass::Take, _) => "passed with `take`",
            };
            return Some(Use {
                node: b,
                place: None,
                how: Some(how),
                what: Mention::Direct,
            });
        }
        if let Some(site) = self.change_inside(b, root) {
            return Some(Use {
                node: site.node,
                place: Some(site.place),
                how: Some(site.how),
                what: Mention::Nested,
            });
        }
        let span = self.ast.span(b);
        self.name_sites
            .range((root, span.start, 0)..(root, span.end, 0))
            .next()
            .map(|&(_, _, n)| Use {
                node: n,
                place: None,
                how: None,
                what: Mention::Nested,
            })
    }

    /// Adds to `roots` each local or `self` that expression `e` names,
    /// closures included.
    fn roots_named(&self, e: u32, roots: &mut Vec<Root>, seen: &mut HashSet<Root>) {
        let mut stack = vec![e];
        while let Some(n) = stack.pop() {
            if self.ast.kind(n) == Some(SyntaxKind::NameExpr) {
                let root = if self.ast.has_keyword(n, Keyword::SelfValue) {
                    Some(Root::SelfValue)
                } else {
                    self.res.locals.get(&n).map(|&id| Root::Local(id))
                };
                if let Some(r) = root
                    && seen.insert(r)
                {
                    roots.push(r);
                }
            }
            stack.extend(self.ast.nodes(n));
        }
    }

    /// The first change site of `root` inside expression `e`, outside any
    /// closure that `e` holds (a site an E0410 named has left the index). A lookup
    /// by root and span, so nested calls are not walked again for every
    /// call around them.
    fn change_inside(&self, e: u32, root: Root) -> Option<Site> {
        let span = self.ast.span(e);
        self.change_sites
            .range((root, span.start, 0)..(root, span.end, 0))
            .find(|(_, site)| {
                site.end <= span.end
                    && !site
                        .closures
                        .iter()
                        .any(|c| span.start <= c.start && c.end <= span.end)
            })
            .map(|(&(_, _, node), site)| Site {
                node,
                place: site.place,
                how: site.how,
            })
    }

    /// The root variable of place expression `e` (a name or a field path
    /// of one), with its name.
    fn place_root_of(&self, e: u32) -> Option<(Root, String, u32)> {
        let root = root_node(self.ast, e);
        if self.ast.kind(root) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        if self.ast.has_keyword(root, Keyword::SelfValue) {
            return Some((Root::SelfValue, "self".to_string(), root));
        }
        let id = *self.res.locals.get(&root)?;
        let name = self.ast.text(self.ast.lower(root)?).to_string();
        Some((Root::Local(id), name, root))
    }
}

/// How a call passes one of its positions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pass {
    Read,
    Mut,
    Take,
}

impl Pass {
    /// Whether two positions on one variable overlap: any pair but two
    /// reads, and two `take`s (the second is a use after `take`, E0501).
    fn overlaps(self, other: Pass) -> bool {
        !matches!(
            (self, other),
            (Pass::Read, Pass::Read) | (Pass::Take, Pass::Take)
        )
    }

    fn how(self) -> &'static str {
        match self {
            Pass::Read => "by read",
            Pass::Mut => "as `mut`",
            Pass::Take => "with `take`",
        }
    }
}

/// The binding id that stands for `self` in `capture_seen`.
pub(super) const SELF_ID: usize = usize::MAX;

/// The binding id that stands for an `ensures` clause's `result` in
/// `capture_seen`.
pub(super) const RESULT_ID: usize = usize::MAX - 1;

/// A place changed inside a call: passed `mut` or `take`, or assigned.
#[derive(Debug)]
pub(super) struct ChangeSite {
    end: u32,
    /// The place a give-away names (its parentheses stripped).
    place: u32,
    how: &'static str,
    /// The closures the site sits in.
    closures: Vec<Span>,
}

/// Change sites by root, then position (design 029).
pub(super) type ChangeSites = std::collections::BTreeMap<(Root, u32, u32), ChangeSite>;

/// Spans of positions whose uses of a root get no E0501, by root: disjoint
/// intervals, merged on insert, so a lookup is one predecessor search.
#[derive(Debug, Default)]
pub(super) struct QuietSpans(std::collections::BTreeMap<(Root, u32), u32>);

impl QuietSpans {
    pub(super) fn insert(&mut self, root: Root, start: u32, end: u32) {
        let (mut start, mut end) = (start, end);
        if let Some((&(r, s), &e)) = self.0.range(..=(root, start)).next_back()
            && r == root
            && e >= start
        {
            if e >= end {
                return;
            }
            start = s;
        }
        let inside: Vec<(Root, u32)> = self
            .0
            .range((root, start)..=(root, end))
            .map(|(&k, _)| k)
            .collect();
        for k in inside {
            if let Some(e) = self.0.remove(&k) {
                end = end.max(e);
            }
        }
        self.0.insert((root, start), end);
    }

    pub(super) fn contains(&self, root: Root, at: u32) -> bool {
        self.0
            .range(..=(root, at))
            .next_back()
            .is_some_and(|(&(r, _), &e)| r == root && at < e)
    }
}

/// Names of locals and `self` by root, then position (design 030).
pub(super) type NameSites = std::collections::BTreeSet<(Root, u32, u32)>;

/// Where sub-expressions run in sequence (spec section 5): a call's
/// receiver and arguments, an operator's operands, a list's or a tuple's
/// elements.
#[derive(Clone, Copy)]
pub(super) enum Seq {
    Call {
        first: Option<First>,
    },
    Operator,
    List,
    Tuple,
    /// An f-literal's placeholders.
    Text,
    /// A `for` range's two bounds.
    Range,
}

impl Seq {
    /// What position 0 is when it is not an argument.
    fn first(self) -> Option<First> {
        match self {
            Seq::Call { first } => first,
            _ => None,
        }
    }

    fn part(self) -> &'static str {
        match self {
            Seq::Call { .. } => "an argument",
            Seq::Operator => "an operand",
            Seq::List | Seq::Tuple => "an element",
            Seq::Text => "a placeholder",
            Seq::Range => "a bound",
        }
    }

    fn whole(self) -> &'static str {
        match self {
            Seq::Call { .. } => "call",
            Seq::Operator => "operation",
            Seq::List => "list",
            Seq::Tuple => "tuple",
            Seq::Text => "text literal",
            Seq::Range => "range",
        }
    }
}

/// What a call's position 0 is when it is not an argument.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum First {
    Receiver,
    Callee,
}

impl First {
    fn name(self) -> &'static str {
        match self {
            First::Receiver => "the receiver",
            First::Callee => "the callee",
        }
    }
}

/// A change site found inside a position.
struct Site {
    node: u32,
    place: u32,
    how: &'static str,
}

/// Whether a position is the place itself or holds the mention deeper.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mention {
    Direct,
    Nested,
}

/// One position's part in a nested E0410: its node, the place a change
/// names (none for a read or a direct position), and how it uses the
/// root (`None`: read).
#[derive(Clone, Copy)]
struct Use {
    node: u32,
    place: Option<u32>,
    how: Option<&'static str>,
    what: Mention,
}

impl Use {
    fn describe(self, inside: &str) -> String {
        // A bare name may be a read, or a change an earlier E0410 named.
        let how = self.how.unwrap_or("used");
        match self.what {
            Mention::Direct => how.to_string(),
            Mention::Nested => format!("{how} inside {inside}"),
        }
    }
}

/// Two positions of one call that use one root, one of them changing it
/// while it is evaluated: (index in the call's positions, use).
struct Conflict {
    root: Root,
    /// The index of the position that changes the root; uses of the root
    /// in every other position get no E0501.
    changer: usize,
    later: (usize, Use),
    earlier: (usize, Use),
    first: Option<First>,
}

impl Conflict {
    /// Reported first: the earliest later position, then node.
    fn key(&self, w: &Walk<'_, '_>) -> (usize, u32) {
        (self.later.0, w.ast.span(self.later.1.node).start)
    }
}

/// The node a field path `e` starts from, through parentheses (`e` itself
/// for a name).
pub(super) fn root_node(ast: crate::syntax::Ast<'_>, e: u32) -> u32 {
    let mut x = e;
    while matches!(
        ast.kind(x),
        Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
    ) {
        match ast.nodes(x).next() {
            Some(k) => x = k,
            None => break,
        }
    }
    x
}

/// The positions, in order and once each, that hold a site: `first(from)`
/// is the offset of the first site at or after `from`. Each step jumps
/// past the position it found, so a wide position (a receiver chain) with
/// many sites costs one lookup, not one per site (#114). `spans` are a
/// call's or a sequence's positions: sibling expressions, in source order
/// and disjoint.
fn holders(spans: &[Span], first: impl Fn(u32) -> Option<u32>) -> Vec<usize> {
    let mut out = Vec::new();
    let mut from = spans.first().map_or(0, |s| s.start);
    while let Some(at) = first(from) {
        let next = spans.partition_point(|s| s.start <= at);
        match next.checked_sub(1).and_then(|i| Some((i, spans.get(i)?))) {
            Some((i, s)) if at < s.end => {
                out.push(i);
                from = s.end;
            }
            // Between positions: go on from the next one.
            _ => match spans.get(next) {
                Some(s) => from = s.start,
                None => break,
            },
        }
    }
    out
}

/// The node a give-away of place `e` names: `e` without parentheses, as
/// the linearity pass reads it.
fn given_place(ast: crate::syntax::Ast<'_>, e: u32) -> u32 {
    let mut x = e;
    while ast.kind(x) == Some(SyntaxKind::ParenExpr) {
        match ast.nodes(x).next() {
            Some(k) => x = k,
            None => break,
        }
    }
    x
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum Root {
    Local(usize),
    SelfValue,
}

/// Whether `t` holds a collection of resources, which is reported where
/// it is written (E0422), not again at the interface around it.
fn resource_collection(env: &Env, t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Named(Def::Prelude(c), a) if COLLECTIONS.contains(c) => {
            a.iter().any(|x| env.holds_resource(x) == Tri::Yes)
                || a.iter().any(|x| resource_collection(env, x, depth + 1))
        }
        Ty::Named(_, a) | Ty::Tuple(a) => a.iter().any(|x| resource_collection(env, x, depth + 1)),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::holders;
    use agl_syntax::Span;

    fn sp(start: u32, end: u32) -> Span {
        Span { start, end }
    }

    /// The holders of `sites` among `spans`, by the lookup `nested_overlap`
    /// makes.
    fn held(spans: &[Span], sites: &[u32]) -> Vec<usize> {
        holders(spans, |from| sites.iter().copied().find(|&at| at >= from))
    }

    #[test]
    fn holders_are_found_once_each_in_order() {
        // Adjacent positions, many sites in one.
        let spans = [sp(0, 10), sp(10, 12), sp(14, 20)];
        assert_eq!(held(&spans, &[1, 2, 3, 9, 10, 15]), vec![0, 1, 2]);
        // A site in a gap between positions, and one past the last.
        assert_eq!(held(&spans, &[12, 13, 19, 25]), vec![2]);
        // Before the first position, and none at all.
        let later = [sp(5, 8)];
        assert_eq!(held(&later, &[1, 6]), vec![0]);
        assert_eq!(held(&later, &[]), Vec::<usize>::new());
        assert_eq!(held(&[], &[1]), Vec::<usize>::new());
    }
}
