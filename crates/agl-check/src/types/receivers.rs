//! Receiver modes (spec section 5): `take self` is only for resource types
//! and tasks (E0502), and the fix writes `self`. A package type is a
//! resource when its declaration says `resource`; one that holds a resource
//! without saying so is left to the resource rules (decision MC-11). A
//! `Self` that is a type parameter, a std type outside the resources, or
//! unknown is not judged; a primitive, `()`, or a tuple or prelude type
//! (other than `Task`) built only from non-resources is (MC-12).

use super::env::{Env, IfaceMember};
use super::ty::{Mode, Tri};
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
            let mut d = Diagnostic::error("E0502", span, message);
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
