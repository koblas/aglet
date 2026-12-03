//! Receiver modes (spec section 5): `take self` is only for resource types
//! and tasks (E0502), and the fix writes `self`. A package type is a
//! resource when its declaration says `resource`; one that holds a resource
//! without saying so is left to the resource rules (decision MC-11). A
//! `Self` that is a type parameter, a std type outside the resources, or
//! unknown is not judged; a primitive, `()`, or a tuple or prelude type
//! (other than `Task`) built only from non-resources is (MC-12).

use super::env::{Env, IfaceMember};
use super::ty::{Def, Mode, Tri, Ty};
use agl_syntax::diag::Edit;
use agl_syntax::{Applicability, Diagnostic, Keyword, Span, SyntaxKind, TokenKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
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
        if holds_resource(env, self_ty, 0) != Tri::No {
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
            let mut d = Diagnostic::error(
                "E0502",
                span,
                format!(
                    "`{name}` is not a resource type or a task, so `{member}` cannot take `take self`: write `self`"
                ),
            );
            // An interface that asks for `take self` fixes the receiver: the
            // impl cannot write `self` (decision MC-10).
            let wanted = iface.as_ref().is_some_and(|i| {
                matches!(env.iface_member(i, member),
                    IfaceMember::Fn(s) if matches!(s.receiver, Some((Mode::Take, _))))
            });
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

/// Whether a value of `t` is, or holds, a resource or a task.
fn holds_resource(env: &Env<'_>, t: &Ty, depth: usize) -> Tri {
    if depth > 8 {
        return Tri::Unknown;
    }
    let any = |ts: &[Ty]| {
        ts.iter()
            .map(|x| holds_resource(env, x, depth + 1))
            .fold(Tri::No, |acc, x| match (acc, x) {
                (Tri::Yes, _) | (_, Tri::Yes) => Tri::Yes,
                (Tri::Unknown, _) | (_, Tri::Unknown) => Tri::Unknown,
                _ => Tri::No,
            })
    };
    match t {
        Ty::Prim(_) | Ty::Unit => Tri::No,
        Ty::Tuple(ts) => any(ts),
        Ty::Named(Def::Prelude("Task"), _) => Tri::Yes,
        Ty::Named(Def::Prelude(_), args) => any(args),
        Ty::Named(d @ Def::Std(..), _) => {
            if env.std_resource(d) {
                Tri::Yes
            } else {
                Tri::Unknown
            }
        }
        Ty::Named(Def::Pkg { module, name }, _) => match env.declared_resource(*module, name) {
            Some(true) => Tri::Yes,
            None => Tri::Unknown,
            Some(false) => match env.fields(t) {
                Some(fs) => {
                    let tys: Vec<Ty> = fs.into_iter().map(|(_, x)| x).collect();
                    any(&tys)
                }
                None => Tri::No,
            },
        },
        _ => Tri::Unknown,
    }
}
