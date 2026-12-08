//! Finishing methods (spec section 10, rule 4): each name after `requires`
//! is a `take self` method of the type, or E0504. Only a resource type can
//! require one, since no other type has a `take self` method (E0502); a
//! name listed twice is E0504 too, and its fix deletes it (decision RS-15).

use super::env::Env;
use super::ty::{Def, Ty};
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Keyword, Span, SyntaxKind, TokenKind};

/// The name tokens of `Requires` node `req`, in order.
pub(crate) fn names(ast: crate::syntax::Ast<'_>, req: u32) -> Vec<u32> {
    ast.tokens(req)
        .filter(|&t| ast.token(t).is_some_and(|k| k.kind == TokenKind::Lower))
        .collect()
}

/// E0506: a resource type that holds a value which must be finished
/// declares `requires` itself (decision RS-11).
fn missing(env: &Env<'_>, unit: usize, decl: u32, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    if !ast.has_keyword(decl, Keyword::Resource) {
        return;
    }
    let Some(module) = env.module_of(unit) else {
        return;
    };
    let Some((field, ft)) = env.required_part(module, unit, decl) else {
        return;
    };
    let Some(tok) = ast.upper(decl) else { return };
    let ty = ast.text(tok);
    let tn = super::ty::plain(&ft);
    let part = match field {
        Some(f) => format!("field `{f}` (`{tn}`)"),
        None => format!("`{tn}` in a variant"),
    };
    out.push(Diagnostic::error(
        "resource-requires-missing",
        ast.token_span(tok),
        format!(
            "`{ty}` holds {part}, which must be finished, but declares no `requires`: name the `take self` methods that finish `{ty}`, as in `resource type {ty} requires finish = …`"
        ),
    ));
}

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    let methods = env
        .module_of(unit)
        .and_then(|m| env.table(m))
        .map(|tb| &tb.methods);
    for decl in ast.nodes(root) {
        if ast.kind(decl) != Some(SyntaxKind::TypeDecl) {
            continue;
        }
        let Some(req) = ast.node_of(decl, SyntaxKind::Requires) else {
            missing(env, unit, decl, out);
            continue;
        };
        let ty = ast.upper(decl).map_or("", |t| ast.text(t));
        if !ast.has_keyword(decl, Keyword::Resource) {
            let mut d = Diagnostic::error(
                "resource-requires-type-invalid",
                ast.span(req),
                format!(
                    "`{ty}` is not a resource type, so nothing can finish it: only a resource type has `take self` methods, which `requires` names"
                ),
            );
            // `resource` goes before `type`.
            if let Some(kw) = ast.tokens(decl).find(|&t| {
                ast.token(t)
                    .is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::Type))
            }) {
                let at = ast.token_span(kw).start as usize;
                d = d.with_fix(
                    format!("declare `{ty}` a resource type"),
                    Applicability::Review,
                    vec![Edit {
                        span: Span::new(at, at),
                        replace: "resource ".into(),
                    }],
                );
            }
            out.push(d);
            continue;
        }
        let own = methods.and_then(|m| m.get(ty));
        // A method an `impl I for T` gives the type counts too, as `finish`
        // does for a package `stream.Sink`.
        let module = env.module_of(unit);
        let by_impl = |name: &str| {
            env.impls.iter().find_map(|e| match &e.target {
                Ty::Named(Def::Pkg { module: m, name: n }, _)
                    if Some(*m) == module && &**n == ty =>
                {
                    e.methods.get(name).copied()
                }
                _ => None,
            })
        };
        let names = names(ast, req);
        let mut seen: Vec<&str> = Vec::new();
        for (i, &t) in names.iter().enumerate() {
            let name = ast.text(t);
            let span = ast.token_span(t);
            if seen.contains(&name) {
                // Delete `| name`, from the end of the name before it.
                let from = names
                    .get(i.wrapping_sub(1))
                    .map_or(span.start, |&p| ast.token_span(p).end);
                let d = Diagnostic::error(
                    "resource-requires-method-duplicate",
                    span,
                    format!("`requires` names `{name}` twice: list each finishing method once"),
                )
                .with_fix(
                    format!("remove the second `{name}`"),
                    Applicability::Safe,
                    vec![Edit {
                        span: Span::new(from as usize, span.end as usize),
                        replace: String::new(),
                    }],
                );
                out.push(d);
                continue;
            }
            seen.push(name);
            let method = own
                .and_then(|m| m.get(name).copied())
                .or_else(|| by_impl(name))
                .filter(|it| {
                    env.ast(it.unit)
                        .is_some_and(|a| a.kind(it.node) == Some(SyntaxKind::FnDecl))
                });
            let Some(it) = method else {
                out.push(Diagnostic::error(
                    "resource-requires-method-unknown",
                    span,
                    format!(
                        "`{ty}` has no method `{name}`: each name after `requires` is a method of `{ty}` that takes `take self`"
                    ),
                ));
                continue;
            };
            let Some(fa) = env.ast(it.unit) else { continue };
            // The receiver: the first parameter, when it is `self`.
            let receiver = fa
                .node_of(it.node, SyntaxKind::ParamList)
                .and_then(|l| fa.nodes(l).next())
                .filter(|&p| fa.has_keyword(p, Keyword::SelfValue));
            if receiver.is_some_and(|p| fa.has_keyword(p, Keyword::Take)) {
                continue;
            }
            let (what, at) = match receiver {
                Some(p) => ("takes `self` without `take`", fa.span(p)),
                None => (
                    "is an associated function, with no `self`",
                    fa.upper(it.node)
                        .or_else(|| fa.lower(it.node))
                        .map_or(it.span, |t| fa.token_span(t)),
                ),
            };
            let mut d = Diagnostic::error(
                "resource-requires-method-invalid",
                span,
                format!(
                    "`{ty}.{name}` {what}, so it does not finish `{ty}`: a method that `requires` names takes `take self`"
                ),
            );
            if it.unit == unit {
                d.related.push(Related {
                    span: at,
                    message: format!("`{name}` is declared here"),
                });
            }
            out.push(d);
        }
    }
}
