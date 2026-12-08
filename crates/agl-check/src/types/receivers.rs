//! Receiver modes (spec section 5): `take self` is only for resource types
//! and tasks (E0502), and the fix writes `self`. A package type is a
//! resource when its declaration says `resource`; one that holds a resource
//! without saying so is left to the resource rules (decision MC-11). A
//! `Self` that is a type parameter, a std type outside the resources, or
//! unknown is not judged; a primitive, `()`, or a tuple or prelude type
//! (other than `Task`) built only from non-resources is (MC-12).
//!
//! The same rule holds for every other `take` (spec section 5, Take row):
//! a parameter `x: take T`, a function literal's `take x: T` and a function
//! type's `fn(take T)` whose `T` holds no resource are E0502 at the `take`
//! (design 055, decision MC-13). A type parameter is not judged here.
//!
//! A receiver is only the first parameter of a function in an `impl` or an
//! interface: `self` anywhere else is E0194 at `self` (DOC-SPEC 4, ruling
//! #434). The root module's `pub fn main` has E0195 for it instead.

use super::env::{Env, IfaceMember};
use super::ty::{Mode, Tri, Ty};
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Keyword, Span, SyntaxKind, TokenKind, WalkEvent};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    misplaced_self(env, unit, out);
    take_params(env, unit, out);
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    for imp in ast.nodes(root) {
        if ast.kind(imp) != Some(SyntaxKind::ImplDecl) {
            continue;
        }
        let sc = env.impl_scope(unit, imp);
        let Some(self_ty) = &sc.self_ty else {
            continue;
        };
        // A type that declares `requires` but not `resource` has E0504,
        // whose fix declares it a resource: that is the one root cause.
        if env.holds_resource(self_ty) != Tri::No || env.requires_names(self_ty).is_some() {
            continue;
        }
        let name = super::ty::plain(self_ty);
        let iface = env
            .impls
            .iter()
            .find(|e| e.unit == unit && e.node == imp)
            .and_then(|e| e.iface.clone());
        for f in ast.nodes(imp) {
            if ast.kind(f) != Some(SyntaxKind::FnDecl) {
                continue;
            }
            let sig = env.sig(unit, f, Some(&sc));
            if !matches!(sig.receiver, Some((Mode::Take, _))) {
                continue;
            }
            let Some(take) = ast
                .node_of(f, SyntaxKind::ParamList)
                .and_then(|l| ast.nodes(l).next())
                .and_then(|p| {
                    ast.tokens(p).find(|&t| {
                        ast.token(t)
                            .is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::Take))
                    })
                })
            else {
                continue;
            };
            let span = ast.token_span(take);
            let member = ast.lower(f).map_or("", |t| ast.text(t));
            // An interface that asks for `take self` fixes the receiver: the
            // impl cannot write `self` (decision MC-10).
            let wanted = iface.as_ref().is_some_and(|i| {
                matches!(env.iface_member(i, member),
                    IfaceMember::Fn(s) if matches!(s.receiver, Some((Mode::Take, _))))
            });
            let message = match (&iface, wanted) {
                (Some(i), true) => format!(
                    "`{name}` is not a resource type or a task, so it cannot implement `{}`, whose `{member}` takes `take self`",
                    env.def_name(unit, i)
                ),
                _ => format!(
                    "`{name}` is not a resource type or a task, so `{member}` cannot take `take self`: write `self`"
                ),
            };
            let mut d = Diagnostic::error("resource-take-target-invalid", span, message);
            let gap = ast
                .src
                .get(span.end as usize..)
                .map_or(0, |rest| rest.len() - rest.trim_start_matches(' ').len());
            if !wanted {
                d = d.with_fix(
                    "write `self`",
                    Applicability::Safe,
                    vec![Edit {
                        span: Span::new(span.start as usize, span.end as usize + gap),
                        replace: String::new(),
                    }],
                );
            }
            out.push(d);
        }
    }
}

/// The declarations whose type parameters a written type inside them may
/// name: the nearest one is the scope a `take` parameter's type is read in.
const OWNERS: &[SyntaxKind] = &[
    SyntaxKind::FnDecl,
    SyntaxKind::FnSig,
    SyntaxKind::AssocSig,
    SyntaxKind::TypeDecl,
    SyntaxKind::LawDecl,
    SyntaxKind::ImplDecl,
    SyntaxKind::InterfaceDecl,
];

/// E0502 at each `take` on a parameter, a function literal's typed
/// parameter or a function type's parameter whose type holds no resource
/// or task (decision MC-13). A method of `impl I for T` whose interface
/// takes the same parameter is not judged: the interface's `take` is the
/// root cause, as for receivers (MC-10).
fn take_params(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let mut owners: Vec<u32> = Vec::new();
    for ev in ast.tree().preorder() {
        let n = match ev {
            WalkEvent::Enter(n) => n,
            WalkEvent::Leave(n) => {
                if owners.last() == Some(&n) {
                    owners.pop();
                }
                continue;
            }
            WalkEvent::Token(_) => continue,
        };
        let Some(kind) = ast.kind(n) else { continue };
        if OWNERS.contains(&kind) {
            owners.push(n);
            continue;
        }
        // `take` and the type node it marks.
        let marked: Vec<(u32, u32)> = match kind {
            SyntaxKind::Param | SyntaxKind::LamParam => {
                let take = ast.tokens(n).find(|&t| {
                    ast.token(t)
                        .is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::Take))
                });
                let ty = ast
                    .nodes(n)
                    .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type));
                match (take, ty) {
                    (Some(t), Some(ty)) if !interface_takes(env, unit, &owners, n) => {
                        vec![(t, ty)]
                    }
                    _ => Vec::new(),
                }
            }
            SyntaxKind::FnType => fn_type_takes(&ast, n),
            _ => Vec::new(),
        };
        if marked.is_empty() {
            continue;
        }
        let Some(&owner) = owners.last() else {
            continue;
        };
        let sc = env.param_scope(unit, owner);
        for (take, ty) in marked {
            let t = env.lower(&sc, ty);
            let what = match (kind, ast.lower(n)) {
                (SyntaxKind::FnType, _) | (_, None) => "this parameter".to_string(),
                (_, Some(name)) => format!("`{}`", ast.text(name)),
            };
            let tn = super::ty::plain(&t);
            let message = match &t {
                // A type parameter is judged at each use (decision MC-14),
                // except one bounded by `Data`, which is never a resource.
                Ty::Param(p) if !env.data_bounded(p) => continue,
                Ty::Param(_) => format!(
                    "`{tn}` is bounded by `Data`, so it is never a resource or a task, and {what} cannot be taken: write it without `take`"
                ),
                _ if env.holds_resource(&t) != Tri::No => continue,
                _ => format!(
                    "`{tn}` is not a resource type or a task, so {what} cannot be taken: write it without `take`"
                ),
            };
            out.push(take_not_resource(&ast, take, message));
        }
    }
}

/// Each `take` of function type `n`, with the type node it marks.
fn fn_type_takes(ast: &crate::syntax::Ast<'_>, n: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let mut take = None;
    for c in ast.tree().children(n) {
        match c {
            agl_syntax::Child::Token(t) => match ast.token(*t).map(|k| k.kind) {
                Some(TokenKind::Keyword(Keyword::Take)) => take = Some(*t),
                Some(TokenKind::Punct(agl_syntax::Punct::Arrow)) => break,
                _ => {}
            },
            agl_syntax::Child::Node(m) => {
                if let Some(t) = take.take() {
                    out.push((t, *m));
                }
            }
        }
    }
    out
}

/// Whether parameter `p` of a method in `impl I for T` matches a `take`
/// parameter of `I`'s method at a written type: `owners` is the stack of
/// enclosing declarations. An interface's `take Self` or `take T` is not
/// reported there (MC-14), so it is judged at each `impl`, where the type
/// is known (decision MC-13).
fn interface_takes(env: &Env<'_>, unit: usize, owners: &[u32], p: u32) -> bool {
    let Some(ast) = env.ast(unit) else {
        return false;
    };
    let [.., imp, f] = owners else { return false };
    if ast.kind(*imp) != Some(SyntaxKind::ImplDecl) || ast.kind(*f) != Some(SyntaxKind::FnDecl) {
        return false;
    }
    let Some(iface) = env
        .impls
        .iter()
        .find(|e| e.unit == unit && e.node == *imp)
        .and_then(|e| e.iface.clone())
    else {
        return false;
    };
    let sc = env.impl_scope(unit, *imp);
    let sig = env.sig(unit, *f, Some(&sc));
    let Some(i) = sig.params.iter().position(|q| q.node == p) else {
        return false;
    };
    let member = ast.lower(*f).map_or("", |t| ast.text(t));
    matches!(env.iface_member(&iface, member),
        IfaceMember::Fn(s) if s.params.get(i).is_some_and(|q| q.mode == Mode::Take
            && !matches!(&q.ty, Ty::Param(sp) if !env.data_bounded(sp))))
}

/// E0502 at `take` token `take`, with a fix that removes it: `review`,
/// since each call's `take x` must lose its marker too.
fn take_not_resource(ast: &crate::syntax::Ast<'_>, take: u32, message: String) -> Diagnostic {
    let span = ast.token_span(take);
    let d = Diagnostic::error("resource-take-target-invalid", span, message);
    let gap = ast
        .src
        .get(span.end as usize..)
        .map_or(0, |rest| rest.len() - rest.trim_start_matches(' ').len());
    d.with_fix(
        "write it without `take`",
        Applicability::Review,
        vec![Edit {
            span: Span::new(span.start as usize, span.end as usize + gap),
            replace: String::new(),
        }],
    )
}

/// E0194 at each `self` parameter that is not the first parameter of a
/// function in an `impl` or an interface (ruling #434, decision SELF-2).
/// Its type is `Unknown`, which reports nothing further. A `foreign fn`
/// has E0901 for it instead.
fn misplaced_self(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let mains = super::kinds::root_mains(env, unit);
    // Each open node, so a parameter list's owner and its parent are known.
    let mut open: Vec<u32> = Vec::new();
    for ev in ast.tree().preorder() {
        let n = match ev {
            WalkEvent::Enter(n) => n,
            WalkEvent::Leave(_) => {
                open.pop();
                continue;
            }
            WalkEvent::Token(_) => continue,
        };
        if ast.kind(n) == Some(SyntaxKind::ParamList)
            && let Some(&owner) = open.last()
            && !mains.contains(&owner)
            // A foreign function's `self` is E0901's (decision SI-17).
            && !ast.has_keyword(owner, Keyword::Foreign)
        {
            let method = matches!(
                ast.kind(owner),
                Some(SyntaxKind::FnDecl | SyntaxKind::FnSig)
            ) && open.len() >= 2
                && matches!(
                    open.get(open.len() - 2).and_then(|&g| ast.kind(g)),
                    Some(SyntaxKind::ImplDecl | SyntaxKind::InterfaceDecl)
                );
            let ps = ast
                .nodes(n)
                .filter(|&p| ast.kind(p) == Some(SyntaxKind::Param));
            for (i, p) in ps.enumerate() {
                if method && i == 0 {
                    continue;
                }
                let Some(t) = ast.tokens(p).find(|&t| {
                    ast.token(t)
                        .is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::SelfValue))
                }) else {
                    continue;
                };
                let message = if method {
                    "`self` is a receiver only as a method's first parameter: move it first"
                } else {
                    "`self` is a receiver only in a method of an `impl` or an interface: give this parameter a name and a type"
                };
                out.push(Diagnostic::error(
                    "name-self-misplaced",
                    ast.token_span(t),
                    message.to_string(),
                ));
            }
        }
        open.push(n);
    }
}
