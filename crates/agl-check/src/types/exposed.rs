//! A private type or interface named in the signature of a `pub` item is
//! E0197 (spec section 3, Visibility; decision IM-5): callers in other
//! modules could not name the types they pass and get back.
//!
//! The surface of an item is what another module sees of it: a `pub` or
//! `pub foreign` function's parameters, result and bounds; a `pub`
//! constant's type; a `pub` member of the inherent `impl` of a `pub` type;
//! the fields, payloads or base of a `pub` type that is not `opaque`, and
//! its bounds; a `pub` interface's function signatures and bounds. Members
//! of `impl I for T` are exempt: their signatures are `I`'s (IM-7).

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
    let x = Exposure { ast, table, unit };
    for item in ast.nodes(root) {
        match ast.kind(item) {
            Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl | SyntaxKind::ForeignDecl)
                if pubs(item) =>
            {
                x.item(item, &[item], out);
            }
            Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl) if pubs(item) => {
                x.item(item, &[item], out);
            }
            Some(SyntaxKind::ImplDecl) if !ast.has_keyword(item, Keyword::For) => {
                let public = crate::items::inherent_type(&ast, item)
                    .and_then(|t| table.types.get(&t).map(|it| it.public));
                if public != Some(true) {
                    continue;
                }
                for f in ast.nodes(item) {
                    if matches!(
                        ast.kind(f),
                        Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl)
                    ) && pubs(f)
                    {
                        x.item(f, &[item, f], out);
                    }
                }
            }
            _ => {}
        }
    }
}

struct Exposure<'c, 'a> {
    ast: Ast<'a>,
    table: &'c crate::items::ItemTable,
    unit: usize,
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
            let Some(kind) = ast.kind(n) else { continue };
            let descend = match kind {
                SyntaxKind::TypeParams | SyntaxKind::TypeParam => true,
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
        let mut d = Diagnostic::error(
            "name-private-type-exposed",
            ast.token_span(t),
            format!(
                "{what} `{name}` is private to this module, but {owner} is `pub` and shows it to modules that cannot name it: mark `{name}` `pub`, or make {owner} private"
            ),
        );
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
    let name = ast
        .lower(item)
        .or_else(|| ast.upper(item))
        .map(|t| ast.text(t).to_string())
        .unwrap_or_default();
    let noun = match ast.kind(item) {
        Some(SyntaxKind::FnDecl | SyntaxKind::ForeignDecl) => "function",
        Some(SyntaxKind::ConstDecl) => "constant",
        Some(SyntaxKind::InterfaceDecl) => "interface",
        _ => "type",
    };
    format!("{noun} `{name}`")
}
