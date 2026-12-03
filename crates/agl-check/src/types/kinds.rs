//! An interface is not a type (spec section 6): an interface named where
//! a type is written, and a type named where an `impl` header names its
//! interface, are E0199 (decision IM-8).

use super::env::{Env, Scope};
use super::ty::Ty;
use agl_syntax::{Diagnostic, Keyword, SyntaxKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(root) = ast.tree().root() else {
        return;
    };
    let mut sc = Scope {
        unit,
        tparams: Vec::new(),
        self_ty: Some(Ty::Unknown),
    };
    // (node, entered): a node is visited on entry and again on leaving,
    // so the type parameters it declares are in scope for its subtree.
    let mut stack: Vec<(u32, bool)> = vec![(root, false)];
    while let Some((n, left)) = stack.pop() {
        let Some(kind) = ast.kind(n) else { continue };
        let owns = matches!(
            kind,
            SyntaxKind::TypeDecl
                | SyntaxKind::InterfaceDecl
                | SyntaxKind::ImplDecl
                | SyntaxKind::FnDecl
                | SyntaxKind::FnSig
        );
        if left {
            if owns {
                sc.tparams.pop();
            }
            continue;
        }
        if owns {
            sc.tparams.push((n, Env::tparam_names(&ast, n)));
            stack.push((n, true));
        }
        let slot = (kind == SyntaxKind::ImplDecl && ast.has_keyword(n, Keyword::For))
            .then(|| {
                ast.nodes(n)
                    .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            })
            .flatten();
        if let Some(s) = slot {
            not_an_interface(env, &sc, s, out);
        }
        if kind == SyntaxKind::PathType && Some(n) != slot {
            an_interface(env, &sc, n, out);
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

/// E0199 when `PathType` `n` names an interface.
fn an_interface(env: &Env<'_>, sc: &Scope, n: u32, out: &mut Vec<Diagnostic>) {
    let Ty::Named(d, _) = env.lower_iface(sc, n) else {
        return;
    };
    if !env.is_iface(&d) {
        return;
    }
    let Some(ast) = env.ast(sc.unit) else { return };
    let name = env.def_name(sc.unit, &d);
    out.push(Diagnostic::error(
        "E0199",
        ast.span(n),
        format!(
            "`{name}` is an interface, not a type: no value has an interface's type; take a type parameter bounded by it, as `T: {name}`"
        ),
    ));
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
    out.push(Diagnostic::error(
        "E0199",
        ast.span(s),
        format!(
            "`{what}` is a type, not an interface: `impl I for T` names an interface first; for methods of the type's own, write `impl {what} {{ … }}`"
        ),
    ));
}
