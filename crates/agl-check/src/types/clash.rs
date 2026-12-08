//! Coherence between interfaces (spec section 6): two interfaces
//! implemented for one type must not both declare an associated function
//! of the same name, since no call could choose between them. The second
//! `impl`, in package order, is E0220.

use super::env::{Env, IfaceMember, impls_overlap};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, SyntaxKind};
use std::collections::HashSet;

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let assoc = |e: &super::env::ImplEntry<'_>, name: &str| {
        e.iface.as_ref().is_some_and(
            |d| matches!(env.iface_member(d, name), IfaceMember::Fn(s) if s.receiver.is_none()),
        )
    };
    for (i, e) in env.impls.iter().enumerate() {
        // A refinement's impl of its base's interface, and an impl an
        // earlier one of its interface overlaps, have their E0231.
        if e.unit != unit || e.over_base.is_some() || super::impls::shadowed(env, i).is_some() {
            continue;
        }
        let mut seen = HashSet::new();
        for name in &e.names {
            if !assoc(e, name) || seen.contains(name) {
                continue;
            }
            let earlier = env.impls.iter().take(i).find(|f| {
                f.over_base.is_none()
                    && f.iface != e.iface
                    && impls_overlap(f, e)
                    && f.names.contains(name)
                    && assoc(f, name)
            });
            let Some(f) = earlier else { continue };
            seen.insert(name.clone());
            let (Some(d1), Some(d2)) = (&f.iface, &e.iface) else {
                continue;
            };
            let (i1, i2) = (env.def_name(unit, d1), env.def_name(unit, d2));
            let at = ast
                .nodes(e.node)
                .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .map_or_else(|| ast.span(e.node), |c| ast.span(c));
            let mut d = Diagnostic::error(
                "type-associated-function-ambiguous",
                at,
                format!(
                    "`{name}` is an associated function of both `{i1}` and `{i2}` here, and no call could choose between them: rename one"
                ),
            );
            if f.unit == unit {
                d.related.push(Related {
                    span: ast.span(f.node),
                    message: format!("`{i1}` is implemented here"),
                });
            }
            out.push(d);
        }
    }
}
