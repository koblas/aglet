//! A private type or interface named in the signature of a `pub` item is
//! E0197 (spec section 3, Visibility; decision IM-5): callers in other
//! modules could not name the types they pass and get back.
//!
//! The surface of an item is what another module sees of it: a `pub` or
//! `pub foreign` function's parameters, result and bounds; a `pub`
//! constant's type; a `pub` item that names a `pub` type as its owner, the
//! owner's bounds with it; the fields, payloads or base of a `pub` type that is not `opaque`, and
//! its bounds; a `pub` interface's function signatures and bounds.

use super::env::Env;
use crate::syntax::Ast;
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Keyword, SyntaxKind};
use std::collections::HashSet;

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let Some(module) = env.module_of(unit) else {
        return;
    };
    let Some(table) = env.table(module) else {
        return;
    };
    let Some(root) = ast.tree().root() else {
        return;
    };
    let pubs = |n: u32| ast.has_keyword(n, Keyword::Pub);
    let x = Exposure {
        ast,
        table,
        unit,
        bad_parts: env.bad_parts(unit),
    };
    for item in ast.nodes(root) {
        match ast.kind(item) {
            // A method shows no more than its type does.
            Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl | SyntaxKind::ForeignDecl)
                if pubs(item)
                    && ast
                        .owner_name(item)
                        .is_none_or(|t| table.types.get(t).is_some_and(|it| it.public)) =>
            {
                let owner = ast.owner(item);
                let owners: Vec<u32> = owner.into_iter().chain([item]).collect();
                x.item(item, &owners, out);
            }
            Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl) if pubs(item) => {
                x.item(item, &[item], out);
            }
            _ => {}
        }
    }
}

struct Exposure<'c, 'a> {
    ast: Ast<'a>,
    table: &'c crate::items::ItemTable,
    unit: usize,
    /// A capability type's wrong part has that report alone.
    bad_parts: Vec<u32>,
}

impl Exposure<'_, '_> {
    /// Reports each private name in `item`'s surface once. `owners` are
    /// the nodes whose type parameters are in scope.
    fn item(&self, item: u32, owners: &[u32], out: &mut Vec<Diagnostic>) {
        let ast = &self.ast;
        let tparams: Vec<String> = owners
            .iter()
            .flat_map(|&o| super::env::Env::tparam_names(ast, o))
            .collect();
        let opaque =
            ast.kind(item) == Some(SyntaxKind::TypeDecl) && ast.has_keyword(item, Keyword::Opaque);
        let mut seen: HashSet<String> = HashSet::new();
        // (node, inside a bound): a bound's type arguments are shown even
        // by an opaque type.
        let mut stack: Vec<(u32, bool)> = ast.nodes(item).map(|n| (n, false)).collect();
        stack.reverse();
        while let Some((n, in_bound)) = stack.pop() {
            if self.bad_parts.contains(&n) {
                continue;
            }
            let Some(kind) = ast.kind(n) else { continue };
            let descend = match kind {
                SyntaxKind::Owner | SyntaxKind::TypeParams | SyntaxKind::TypeParam => true,
                SyntaxKind::Bound => {
                    if ast.qualifier(n).is_none()
                        && let Some(t) = ast.upper(n)
                    {
                        self.name(item, t, &tparams, &mut seen, out);
                    }
                    true
                }
                // An opaque type shows only its name and bounds.
                _ if opaque && !in_bound => false,
                SyntaxKind::PathType => {
                    if ast.qualifier(n).is_none()
                        && !ast.has_keyword(n, Keyword::SelfType)
                        && let Some(t) = ast.upper(n)
                    {
                        self.name(item, t, &tparams, &mut seen, out);
                    }
                    true
                }
                SyntaxKind::ParamList
                | SyntaxKind::Param
                | SyntaxKind::RecordDef
                | SyntaxKind::Field
                | SyntaxKind::SumDef
                | SyntaxKind::Variant
                | SyntaxKind::NewtypeDef
                | SyntaxKind::RefineDef
                | SyntaxKind::FnSig
                | SyntaxKind::TypeArgs => true,
                k => k.is_type(),
            };
            if descend {
                let inner = in_bound || kind == SyntaxKind::Bound;
                let mut kids: Vec<(u32, bool)> = ast.nodes(n).map(|c| (c, inner)).collect();
                kids.reverse();
                stack.extend(kids);
            }
        }
    }

    /// E0197 when upper-case token `t` names a private type or interface
    /// of this module, the first time in `item`.
    fn name(
        &self,
        item: u32,
        t: u32,
        tparams: &[String],
        seen: &mut HashSet<String>,
        out: &mut Vec<Diagnostic>,
    ) {
        let ast = &self.ast;
        let name = ast.text(t);
        if tparams.iter().any(|p| p == name) || seen.contains(name) {
            return;
        }
        let Some(it) = self.table.types.get(name) else {
            return;
        };
        if it.public {
            return;
        }
        seen.insert(name.to_string());
        let what = it.kind.noun();
        let owner = describe(ast, item);
        let message = format!(
            "{what} `{name}` is private to this module, but {owner} is `pub` and shows it to modules that cannot name it: mark `{name}` `pub`, or make {owner} private"
        );
        let mut d = Diagnostic::error("name-private-type-exposed", ast.token_span(t), message);
        if it.unit == self.unit {
            d.related.push(Related {
                span: it.span,
                message: format!("`{name}` is declared here"),
            });
        }
        out.push(d);
    }
}

/// How a message names `item`: "`pub fn leak`", "type `Wallet`".
fn describe(ast: &Ast<'_>, item: u32) -> String {
    // `capability` before `type` is a lower-case name to the lexer.
    let (noun, name) = match ast.kind(item) {
        Some(SyntaxKind::FnDecl | SyntaxKind::ForeignDecl) => ("function", ast.lower(item)),
        Some(SyntaxKind::ConstDecl) => ("constant", ast.lower(item)),
        Some(SyntaxKind::InterfaceDecl) => ("interface", ast.upper(item)),
        _ => ("type", ast.upper(item)),
    };
    let name = name.map_or("", |t| ast.text(t));
    format!("{noun} `{name}`")
}
