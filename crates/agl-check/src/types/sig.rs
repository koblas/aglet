//! Parameter rules of spec section 5: two positional parameters must not
//! share a declared type (E0310), and a `Bool` parameter is labeled
//! (E0311). Types are compared after resolution and before instantiation
//! (IMP-9). The receiver is exempt, and so are laws and closures. The
//! functions of an `impl I for T` are exempt too: the interface fixes
//! their signatures, so its own signature carries the diagnostic.

use super::env::{Env, Scope};
use super::ty::{Prim, Ty, plain};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, SyntaxKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    for item in ast.nodes(root) {
        match ast.kind(item) {
            Some(SyntaxKind::FnDecl) => check(env, unit, item, None, out),
            Some(SyntaxKind::ForeignDecl) if ast.has_keyword(item, Keyword::Fn) => {
                check(env, unit, item, None, out);
            }
            Some(SyntaxKind::ImplDecl) if !ast.has_keyword(item, Keyword::For) => {
                let sc = env.impl_scope(unit, item);
                for f in ast.nodes(item) {
                    if ast.kind(f) == Some(SyntaxKind::FnDecl) {
                        check(env, unit, f, Some(&sc), out);
                    }
                }
            }
            Some(SyntaxKind::InterfaceDecl) => {
                let sc = Scope {
                    unit,
                    tparams: vec![(item, Env::tparam_names(&ast, item))],
                    self_ty: Some(Ty::Unknown),
                };
                for f in ast.nodes(item) {
                    if ast.kind(f) == Some(SyntaxKind::FnSig) {
                        check(env, unit, f, Some(&sc), out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn check(env: &Env<'_>, unit: usize, f: u32, outer: Option<&Scope>, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let sig = env.sig(unit, f, outer);
    let mut seen: Vec<(String, Ty, u32)> = Vec::new();
    for p in sig.params.iter().filter(|p| !p.labeled) {
        let span = ast
            .lower(p.node)
            .map(|t| ast.token_span(t))
            .unwrap_or_default();
        if p.ty == Ty::Prim(Prim::Bool) {
            out.push(Diagnostic::error(
                "call-bool-label-missing",
                span,
                format!(
                    "`{}` is a positional `Bool` parameter; a `Bool` is labeled: move it after `;`",
                    p.name
                ),
            ));
            continue;
        }
        if p.ty == Ty::Unknown {
            continue;
        }
        if let Some((first, _, node)) = seen.iter().find(|(_, t, _)| *t == p.ty) {
            let mut d = Diagnostic::error(
                "call-positional-type-duplicate",
                span,
                format!(
                    "`{}` has the same type as `{first}`, `{}`; two positional parameters must not share a type: label one after `;`",
                    p.name,
                    plain(&p.ty)
                ),
            );
            d.related.push(Related {
                span: ast
                    .lower(*node)
                    .map(|t| ast.token_span(t))
                    .unwrap_or_default(),
                message: format!("`{first}` is declared here"),
            });
            out.push(d);
            continue;
        }
        seen.push((p.name.clone(), p.ty.clone(), p.node));
    }
}
