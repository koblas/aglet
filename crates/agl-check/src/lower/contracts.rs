//! Which functions get a contract test (DOC-SPEC 12, "Contracts"; design
//! 427, decision TG-1): those with an `ensures` clause, declared in a
//! shipped file, with no type parameters and not in a generic `impl`,
//! whose every parameter, the receiver included, is `Data`. A parameter
//! no generator reaches makes its test fail as not built. Each test
//! carries the tuple codec its arguments are generated from.

use super::body::Cx;
use super::{Ids, Input, codec, fn_name, impl_iface, impl_owner};
use crate::modules::FileKind;
use crate::syntax::Ast;
use crate::types::{Tri, Ty};
use agl_ir as ir;
use agl_syntax::{Keyword, SyntaxKind};

/// The package's contract tests, by unit and then source order; a
/// dependency's are its own (decision LK-52).
pub(super) fn contract_tests<'c>(
    input: &Input<'_>,
    ids: &Ids,
    cx_for: &dyn Fn(usize) -> Option<Cx<'c>>,
) -> Vec<ir::ContractTest> {
    let mut out = Vec::new();
    for (unit, u) in input.units.iter().enumerate() {
        if input.pkg.kind.get(unit) != Some(&FileKind::Shipped)
            || u.synthetic.is_some()
            || u.package != 0
        {
            continue;
        }
        let (Some(ast), Some(&module)) = (u.ast(), input.pkg.module_of.get(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let mpath = input
            .pkg
            .modules
            .get(module)
            .map_or("", |m| m.path.as_str());
        let mut found: Vec<(u32, Option<u32>, String)> = Vec::new();
        for item in ast.nodes(root) {
            match ast.kind(item) {
                Some(SyntaxKind::FnDecl) => {
                    found.push((item, None, format!("{mpath}.{}", fn_name(&ast, item))));
                }
                Some(SyntaxKind::ImplDecl) => {
                    // A method of `impl I for T` is `T.I.m`, so two interfaces'
                    // methods of one name stay apart (TG-4).
                    let mut owner = impl_owner(&ast, item);
                    if ast.has_keyword(item, Keyword::For)
                        && let Some(iface) = impl_iface(&ast, item)
                    {
                        owner = format!("{owner}.{}", ast.text(iface));
                    }
                    for m in ast.nodes(item) {
                        if ast.kind(m) == Some(SyntaxKind::FnDecl) {
                            let name = format!("{mpath}.{owner}.{}", fn_name(&ast, m));
                            found.push((m, Some(item), name));
                        }
                    }
                }
                _ => {}
            }
        }
        for (f, owner, name) in found {
            if ids.generic.contains(&(unit, f)) || !has_ensures(&ast, f) {
                continue;
            }
            let Some(&func) = ids.funcs.get(&(unit, f)) else {
                continue;
            };
            let scope = owner.and_then(|o| input.env.owner_scope(unit, o));
            let sig = input.env.sig(unit, f, scope.as_ref());
            let tys: Vec<Ty> = sig
                .receiver
                .iter()
                .map(|(_, t)| t.clone())
                .chain(sig.params.iter().map(|p| p.ty.clone()))
                .collect();
            let Some(params) = all_data(input, tys) else {
                continue;
            };
            let Some(cx) = cx_for(unit) else {
                continue;
            };
            let args = codec::codec(&cx, &Ty::Tuple(params));
            let at = ast
                .lower(f)
                .map_or_else(|| ast.span(f), |t| ast.token_span(t));
            let lc = u.file.line_col(at.start);
            out.push(ir::ContractTest {
                name: format!("{name}.contract"),
                func,
                args,
                loc: ir::Loc {
                    file: u32::try_from(unit).unwrap_or(u32::MAX),
                    line: lc.line,
                    col: lc.col,
                },
                kind: ir::TestKind::Contract,
                discard_overflow: false,
                integration: false,
            });
        }
    }
    out
}

/// Whether function `f` has an `ensures` clause.
fn has_ensures(ast: &Ast<'_>, f: u32) -> bool {
    ast.nodes(f)
        .any(|c| ast.kind(c) == Some(SyntaxKind::Clause) && ast.has_keyword(c, Keyword::Ensures))
}

/// `tys`, when every one is surely `Data`.
fn all_data(input: &Input<'_>, tys: Vec<Ty>) -> Option<Vec<Ty>> {
    tys.iter()
        .all(|t| input.env.is_data(t) == Tri::Yes)
        .then_some(tys)
}
