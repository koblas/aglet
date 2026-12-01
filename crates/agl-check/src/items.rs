//! Module item tables (spec section 3): the lower-case items every file of a
//! module sees, and the constructors with their field counts. E0152.

use crate::Unit;
use crate::modules::Package;
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ItemKind {
    Fn,
    Const,
    Foreign,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Item {
    pub(crate) unit: usize,
    pub(crate) span: Span,
    pub(crate) kind: ItemKind,
}

#[derive(Default)]
pub(crate) struct ItemTable {
    /// Top-level `fn`, `let` constants and `foreign fn`, by name. The first
    /// declaration wins; duplicates are slice 007's.
    pub(crate) lower: HashMap<String, Item>,
    /// Variants, record types and newtypes, by name, with their field count.
    pub(crate) ctors: HashMap<String, usize>,
}

/// One table per module, in module order. Reports E0152 into `out`.
pub(crate) fn build(pkg: &Package, units: &[Unit], out: &mut [Vec<Diagnostic>]) -> Vec<ItemTable> {
    let mut tables: Vec<ItemTable> = pkg.modules.iter().map(|_| ItemTable::default()).collect();
    for (m, module) in pkg.modules.iter().enumerate() {
        let Some(table) = tables.get_mut(m) else {
            continue;
        };
        // The first variant of each name, as (unit, span).
        let mut variants: HashMap<String, (usize, Span)> = HashMap::new();
        for &i in &module.files {
            let Some(ast) = units.get(i).and_then(Unit::ast) else {
                continue;
            };
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for n in ast.nodes(root) {
                match ast.kind(n) {
                    Some(SyntaxKind::FnDecl) => add_lower(table, &ast, n, i, ItemKind::Fn),
                    Some(SyntaxKind::ConstDecl) => add_lower(table, &ast, n, i, ItemKind::Const),
                    Some(SyntaxKind::ForeignDecl) if ast.has_keyword(n, Keyword::Fn) => {
                        add_lower(table, &ast, n, i, ItemKind::Foreign);
                    }
                    Some(SyntaxKind::TypeDecl) => {
                        let name = ast.upper(n).map(|t| ast.text(t).to_string());
                        for def in ast.nodes(n) {
                            match ast.kind(def) {
                                Some(SyntaxKind::RecordDef) => {
                                    if let Some(name) = &name {
                                        table.ctors.insert(name.clone(), count_fields(&ast, def));
                                    }
                                }
                                Some(SyntaxKind::NewtypeDef | SyntaxKind::RefineDef) => {
                                    if let Some(name) = &name {
                                        table.ctors.insert(name.clone(), 1);
                                    }
                                }
                                Some(SyntaxKind::SumDef) => {
                                    for v in ast.nodes(def) {
                                        if ast.kind(v) != Some(SyntaxKind::Variant) {
                                            continue;
                                        }
                                        let Some(t) = ast.upper(v) else { continue };
                                        let vname = ast.text(t).to_string();
                                        let span = ast.token_span(t);
                                        match variants.get(&vname) {
                                            Some(&(first_unit, first_span)) => {
                                                let mut d = Diagnostic::error(
                                                    "E0152",
                                                    span,
                                                    duplicate_message(
                                                        &vname,
                                                        &module.path,
                                                        first_unit == i,
                                                        units.get(first_unit),
                                                    ),
                                                );
                                                if first_unit == i {
                                                    d.related.push(agl_syntax::diag::Related {
                                                        span: first_span,
                                                        message: format!(
                                                            "`{vname}` is first declared here"
                                                        ),
                                                    });
                                                }
                                                if let Some(o) = out.get_mut(i) {
                                                    o.push(d);
                                                }
                                            }
                                            None => {
                                                variants.insert(vname.clone(), (i, span));
                                                table.ctors.insert(vname, count_fields(&ast, v));
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    tables
}

fn duplicate_message(name: &str, module: &str, same_file: bool, first: Option<&Unit>) -> String {
    let place = match (same_file, first) {
        (false, Some(u)) => format!(" (first declared in {})", u.file.name()),
        _ => String::new(),
    };
    format!(
        "variant `{name}` is already declared in module `{module}`{place}; variant names are \
         unique within a module"
    )
}

fn add_lower(
    table: &mut ItemTable,
    ast: &crate::syntax::Ast<'_>,
    n: u32,
    unit: usize,
    kind: ItemKind,
) {
    let Some(t) = ast.lower(n) else { return };
    table.lower.entry(ast.text(t).to_string()).or_insert(Item {
        unit,
        span: ast.token_span(t),
        kind,
    });
}

fn count_fields(ast: &crate::syntax::Ast<'_>, n: u32) -> usize {
    ast.nodes(n)
        .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
        .count()
}
