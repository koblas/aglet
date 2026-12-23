//! `@deprecated` functions (DOC-SPEC 5, "Deprecation"): the table of every
//! deprecated function of the package, with its message. The uses are
//! reported by the scope walk and the type pass from this table.

use crate::Unit;
use crate::imports::FileImports;
use crate::inline::{self, BodyCx, Generic, Migration};
use crate::items::ItemTable;
use crate::modules::Package;
use crate::relied::{Relied, iface_span, takes_self};
use crate::syntax::Ast;
use crate::types::std_sigs::StdSigs;
use agl_syntax::{Diagnostic, Keyword, SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A function or method of a package module: (module, type, name).
pub(crate) type FnKey = (usize, Option<String>, String);

/// What a use of a deprecated function reports.
#[derive(Clone, Debug, Default)]
pub(crate) struct Deprecation {
    /// The text of `@deprecated("...")`, unquoted.
    pub(crate) message: Option<String>,
    /// The body as a migration, when it is one expression.
    pub(crate) migration: Option<Rc<Migration>>,
}

/// Every deprecated function of the package.
#[derive(Default)]
pub(crate) struct Deprecations {
    pub(crate) map: HashMap<FnKey, Deprecation>,
    /// Every deprecated function by its declaration (unit, `FnDecl`),
    /// methods included, for the type pass's method calls (design 012).
    /// `None` for one that an `impl` line relies on, whose attribute is
    /// rejected (MD-1), so its uses are not reported.
    pub(crate) by_decl: HashMap<(usize, u32), Option<Deprecation>>,
    /// The keyed functions that take `self`: a `T.m` path to one is the
    /// type pass's E0199 (MB-8), not an E0170 (decision MD-4).
    pub(crate) methods: HashSet<FnKey>,
    /// Every deprecated type, by (module, name) (decision AT-1).
    pub(crate) types: HashMap<(usize, String), Deprecation>,
    /// The `let` names inline fixes have taken, per function (AT-6).
    pub(crate) names: inline::Names,
    /// What is context-typed by name (AT-11b).
    pub(crate) generic: inline::Generic,
}

/// Collects every `@deprecated` function, and reports
/// `name-impl-deprecation-forbidden` for one that an `impl` line relies on.
pub(crate) fn build(
    pkg: &Package,
    units: &[Unit],
    tables: &[ItemTable],
    imports: &[FileImports],
    std: &StdSigs,
    relied: &Relied,
    out: &mut [Vec<Diagnostic>],
) -> Deprecations {
    let mut deps = Deprecations::default();
    let hidden = hidden_members(pkg, units, tables);
    // Only a migration reads these; a build with no `@deprecated` text has
    // none (a false hit only builds them).
    let has_deprecated = units
        .iter()
        .any(|u| u.ast().is_some_and(|a| a.src.contains("deprecated")));
    let generic = if has_deprecated {
        let (fns, mut assoc) = generic_fns(units);
        for (ty, names) in std.unfixed_assoc() {
            assoc.entry(ty.to_string()).or_default().extend(names);
        }
        Generic {
            variants: generic_variants(units),
            fns,
            std_fns: std.unfixed_fns(),
            assoc,
        }
    } else {
        Generic::default()
    };
    let empty_table = ItemTable::default();
    let empty_imports = FileImports::default();
    let empty_hidden = HashSet::new();
    for (unit, u) in units.iter().enumerate() {
        let (Some(ast), Some(&m)) = (u.ast(), pkg.module_of.get(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let cx = BodyCx {
            module: m,
            table: tables.get(m).unwrap_or(&empty_table),
            imports: imports.get(unit).unwrap_or(&empty_imports),
            hidden: hidden.get(m).unwrap_or(&empty_hidden),
            generic: &generic,
        };
        let deprecated = |ast: &Ast<'_>, m, n, ty| deprecated(ast, m, n, ty, &cx);
        for n in ast.nodes(root) {
            match ast.kind(n) {
                Some(SyntaxKind::FnDecl) => {
                    let ty = ast.owner_name(n).map(str::to_string);
                    let Some((key, dep)) = deprecated(&ast, m, n, ty) else {
                        continue;
                    };
                    // Callers reach a function that an `impl` line relies on
                    // through the interface too (operators, bounds,
                    // interpolation), where no migration applies (decision
                    // MD-1).
                    if !relied.lines(unit, n).is_empty() {
                        impl_deprecation(units, relied, (unit, n), &key, out);
                        deps.by_decl.insert((unit, n), None);
                        continue;
                    }
                    if takes_self(&ast, n) {
                        deps.methods.insert(key.clone());
                    }
                    deps.by_decl.insert((unit, n), Some(dep.clone()));
                    deps.map.insert(key, dep);
                }
                Some(SyntaxKind::TypeDecl) => {
                    if let (Some(t), Some(attr)) = (ast.upper(n), ast.attribute(n, "deprecated")) {
                        let dep = Deprecation {
                            message: message(&ast, attr),
                            migration: None,
                        };
                        deps.types.insert((m, ast.text(t).to_string()), dep);
                    }
                }
                _ => {}
            }
        }
    }
    deps.generic = generic;
    deps
}

/// `name-impl-deprecation-forbidden` for deprecated function `it`, which
/// `impl` lines rely on: once at its attribute, and at each line of another
/// package.
fn impl_deprecation(
    units: &[Unit],
    relied: &Relied,
    it: (usize, u32),
    key: &FnKey,
    out: &mut [Vec<Diagnostic>],
) {
    let name = match &key.1 {
        Some(ty) => format!("{ty}.{}", key.2),
        None => key.2.clone(),
    };
    let mut push = |unit: usize, span, fix: &str| {
        if let Some(o) = out.get_mut(unit) {
            o.push(Diagnostic::error(
                "name-impl-deprecation-forbidden",
                span,
                format!(
                    "an `impl` relies on `{name}`, so it cannot be deprecated: callers also reach \
                     it through the interface, where no migration applies; {fix}"
                ),
            ));
        }
    };
    let (here, lines) = relied.sites(units, it);
    if here
        && let Some(ast) = units.get(it.0).and_then(Unit::ast)
        && let Some(a) = ast.attribute(it.1, "deprecated")
    {
        push(it.0, ast.span(a), "remove the attribute");
    }
    for l in lines {
        if let Some(ast) = units.get(l.unit).and_then(Unit::ast) {
            let fix = "remove this `impl`, or wrap the type in a newtype with a method of its own";
            push(l.unit, iface_span(&ast, l.node), fix);
        }
    }
}

/// The key and message of `decl` when it carries `@deprecated`.
fn deprecated(
    ast: &Ast<'_>,
    module: usize,
    decl: u32,
    ty: Option<String>,
    cx: &BodyCx<'_>,
) -> Option<(FnKey, Deprecation)> {
    let name = ast.lower(decl)?;
    let attr = ast.attribute(decl, "deprecated")?;
    Some((
        (module, ty, ast.text(name).to_string()),
        Deprecation {
            message: message(ast, attr),
            migration: inline::migration(ast, decl, cx).map(Rc::new),
        },
    ))
}

/// The variants of every sum type that declares type parameters, by name
/// alone: a name shared with another type's variant counts too, so a fix
/// is only ever withheld by it (AT-11).
fn generic_variants(units: &[Unit]) -> HashSet<String> {
    let mut out = HashSet::new();
    for u in units {
        let Some(ast) = u.ast() else { continue };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for n in ast.nodes(root) {
            if ast.kind(n) != Some(SyntaxKind::TypeDecl)
                || ast.node_of(n, SyntaxKind::TypeParams).is_none()
            {
                continue;
            }
            let Some(def) = ast.node_of(n, SyntaxKind::SumDef) else {
                continue;
            };
            for v in ast.nodes(def) {
                if ast.kind(v) == Some(SyntaxKind::Variant)
                    && let Some(t) = ast.upper(v)
                {
                    out.insert(ast.text(t).to_string());
                }
            }
        }
    }
    out
}

/// The functions of the build's packages that declare a type parameter
/// their parameter list does not fix, by name alone, as
/// `generic_variants` (AT-11b): the free ones, then the associated ones
/// (no `self`), by type name, counting the owner's type parameters
/// (`fn Box<T>.make() -> Box<T>`).
fn generic_fns(units: &[Unit]) -> (HashSet<String>, HashMap<String, HashSet<String>>) {
    let mut free = HashSet::new();
    let mut assoc: HashMap<String, HashSet<String>> = HashMap::new();
    for u in units {
        let Some(ast) = u.ast() else { continue };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for n in ast.nodes(root) {
            if ast.kind(n) != Some(SyntaxKind::FnDecl)
                || !inline::unfixed_type_param(&ast, n, ast.owner(n))
            {
                continue;
            }
            let Some(name) = ast.lower(n).map(|t| ast.text(t).to_string()) else {
                continue;
            };
            match ast.owner_name(n) {
                None => {
                    free.insert(name);
                }
                Some(ty) if !takes_self(&ast, n) => {
                    assoc.entry(ty.to_string()).or_default().insert(name);
                }
                Some(_) => {}
            }
        }
    }
    (free, assoc)
}

/// Per module, the names of the fields and methods other modules cannot
/// reach: the fields of a private or `opaque` type, and private methods.
fn hidden_members(pkg: &Package, units: &[Unit], tables: &[ItemTable]) -> Vec<HashSet<String>> {
    let mut out: Vec<HashSet<String>> = vec![HashSet::new(); pkg.modules.len()];
    for (m, table) in tables.iter().enumerate() {
        if let Some(set) = out.get_mut(m) {
            for ms in table.methods.values() {
                set.extend(
                    ms.iter()
                        .filter(|(_, it)| !it.public)
                        .map(|(n, _)| n.clone()),
                );
            }
        }
    }
    for (unit, u) in units.iter().enumerate() {
        let (Some(ast), Some(set)) = (
            u.ast(),
            pkg.module_of.get(unit).and_then(|&m| out.get_mut(m)),
        ) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for n in ast.nodes(root) {
            let shown = ast.has_keyword(n, Keyword::Pub) && !ast.has_keyword(n, Keyword::Opaque);
            if ast.kind(n) != Some(SyntaxKind::TypeDecl) || shown {
                continue;
            }
            for rec in ast.nodes(n) {
                for f in ast.nodes(rec) {
                    if ast.kind(f) == Some(SyntaxKind::Field)
                        && let Some(t) = ast.lower(f)
                    {
                        set.insert(ast.text(t).to_string());
                    }
                }
            }
        }
    }
    out
}

/// The message of `@deprecated("...")`, unquoted.
fn message(ast: &Ast<'_>, attr: u32) -> Option<String> {
    ast.node_of(attr, SyntaxKind::AttrArg)
        .and_then(|arg| ast.node_of(arg, SyntaxKind::StringLit))
        .map(|lit| {
            ast.tokens(lit)
                .filter(|&t| ast.token(t).is_some_and(|k| k.kind == TokenKind::StrPart))
                .map(|t| {
                    ast.token(t)
                        .and_then(|k| k.value.clone())
                        .unwrap_or_else(|| ast.text(t).to_string())
                })
                .collect::<String>()
        })
}
