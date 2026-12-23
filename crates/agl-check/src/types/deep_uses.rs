//! A type written at a use whose chain of refinement bases, with each
//! level's type arguments put in, is deeper than 128 levels (DOC-SPEC 12):
//! E0254 once per cause, at the smallest such type expression (decision
//! SR-G2h, design 520). The expression then lowers to `Unknown`
//! ([`Env::deep_uses`]), so its uses and the types built on it report
//! nothing more. A type on the chain of a declaration with no root is
//! explained by that declaration's E0254 and is skipped.

use super::env::{Env, Scope};
use super::{Def, Ty};
use crate::syntax::Ast;
use agl_syntax::{Diagnostic, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

pub(crate) const MESSAGE: &str = "this type's chain of refinement bases, with each level's type arguments put in, is more than 128 levels deep: a chain of refinement bases may be at most 128 levels deep";

/// Reports each too-deep written type of every unit into `extra`, by
/// unit, and records it in [`Env::deep_uses`]. Runs after
/// [`super::refine_decl::check`] has filled [`Env::cyclic`].
pub(crate) fn check(env: &Env<'_>, extra: &mut [Vec<Diagnostic>]) {
    let mut rooted = HashMap::new();
    for unit in 0..env.units.len() {
        let Some(ast) = env.ast(unit) else { continue };
        let spine = spines(env, &ast, unit);
        let mut sc = Scope {
            unit,
            tparams: Vec::new(),
            self_ty: Some(Ty::Unknown),
        };
        let mut found = Vec::new();
        // Post-order: an inner type is judged, and lowers to `Unknown`
        // once reported, before the types built on it.
        for ev in ast.tree().preorder() {
            match ev {
                WalkEvent::Enter(n) if owns(&ast, n) && ast.owner(n).is_none() => {
                    sc.tparams.push((n, Env::tparam_names(&ast, n)));
                    // `Self` is the `impl`'s target, as `Env::impl_scope`
                    // finds it, from the header on. A target too deep has
                    // its own E0254, so its `Self` is `Unknown` and is not
                    // judged again.
                    if ast.kind(n) == Some(SyntaxKind::ImplDecl) {
                        let target = type_kids(&ast, n)
                            .last()
                            .map_or(Ty::Unknown, |t| env.lower(&sc, t));
                        sc.self_ty = Some(if env.too_deep(&target, &mut rooted) {
                            Ty::Unknown
                        } else {
                            target
                        });
                    }
                }
                // The owner's parameters come first, and `Self` is its type.
                // One too deep has its own E0254, so its `Self` is not
                // judged again.
                WalkEvent::Enter(n) if ast.owner(n).is_some() => {
                    let Some(own) = env.item_scope(unit, n) else {
                        continue;
                    };
                    sc = own;
                    if (sc.self_ty.as_ref()).is_some_and(|t| env.too_deep(t, &mut rooted)) {
                        sc.self_ty = Some(Ty::Unknown);
                    }
                    if owns(&ast, n) {
                        sc.tparams.push((n, Env::tparam_names(&ast, n)));
                    }
                }
                WalkEvent::Leave(n) => {
                    if ast.kind(n) == Some(SyntaxKind::PathType)
                        && !spine.contains(&n)
                        && env.too_deep(&env.lower(&sc, n), &mut rooted)
                    {
                        env.deep_uses.borrow_mut().insert((unit, n));
                        found.push(Diagnostic::error(
                            "type-refinement-chain-excessive",
                            ast.span(n),
                            MESSAGE,
                        ));
                    }
                    if owns(&ast, n) {
                        sc.tparams.pop();
                    }
                    // Items do not nest: outside an `impl` and an item that
                    // names its type, `Self` is not judged.
                    if ast.owner(n).is_some() {
                        sc.tparams.clear();
                    }
                    if ast.owner(n).is_some() || ast.kind(n) == Some(SyntaxKind::ImplDecl) {
                        sc.self_ty = Some(Ty::Unknown);
                    }
                }
                _ => {}
            }
        }
        if let Some(out) = extra.get_mut(unit) {
            out.extend(found);
        }
    }
}

/// Whether node `n` declares type parameters for its subtree.
fn owns(ast: &Ast<'_>, n: u32) -> bool {
    matches!(
        ast.kind(n),
        Some(
            SyntaxKind::TypeDecl
                | SyntaxKind::InterfaceDecl
                | SyntaxKind::ImplDecl
                | SyntaxKind::FnDecl
                | SyntaxKind::FnSig
        )
    )
}

/// The type nodes of `unit` on the chain of a declaration in
/// [`Env::cyclic`]: its base, and below each `PathType` naming refinement
/// `d` on it, the type argument at [`Env::spine_arg`] of `d`, looking
/// through parentheses.
fn spines(env: &Env<'_>, ast: &Ast<'_>, unit: usize) -> HashSet<u32> {
    let mut on = HashSet::new();
    // Each declaration's spine argument, worked out once.
    let mut spine_args = HashMap::new();
    for &(u, decl) in &env.cyclic {
        if u != unit {
            continue;
        }
        let sc = env.decl_scope(unit, decl);
        let mut next = ast
            .node_of(decl, SyntaxKind::RefineDef)
            .and_then(|rd| crate::lower::refine_base(ast, rd));
        // Each step goes to a child, so the walk ends with the tree.
        while let Some(n) = next {
            on.insert(n);
            next = match ast.kind(n) {
                Some(SyntaxKind::ParenType) => type_kids(ast, n).next(),
                Some(SyntaxKind::PathType) => match env.path_head(&sc, n) {
                    Ty::Named(Def::Pkg { module, name }, _) => env
                        .type_decl(module, &name)
                        .and_then(|d| *spine_args.entry(d).or_insert_with(|| env.spine_arg(d)))
                        .and_then(|i| {
                            let args = ast.node_of(n, SyntaxKind::TypeArgs)?;
                            type_kids(ast, args).nth(i)
                        }),
                    _ => None,
                },
                _ => None,
            };
        }
    }
    on
}

/// The type children of node `n`.
fn type_kids<'t>(ast: &'t Ast<'_>, n: u32) -> impl Iterator<Item = u32> + 't {
    ast.nodes(n)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
}
