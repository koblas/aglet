//! The methods and associated functions that `impl` lines rely on: an
//! interface fixes their signatures, and a caller reaches them through it.
//! Found by name alone, so passes that run before types are known read it.

use crate::Unit;
use crate::imports::{FileImports, Target};
use crate::items::{ImplFor, Item, ItemKind, ItemTable};
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::Ast;
use crate::types::std_sigs::StdSigs;
use crate::types::{Def, PRELUDE_IFACE_METHODS};
use agl_ir::MAX_REFINEMENT_LEVELS;
use agl_syntax::{Keyword, Span, SyntaxKind};
use std::collections::HashMap;
use std::rc::Rc;

/// One `impl` line that relies on an item, and its interface.
#[derive(Clone, Debug)]
pub(crate) struct Reliance {
    pub(crate) line: ImplFor,
    pub(crate) iface: Def,
}

/// The items `impl` lines rely on, by unit and node, each with its lines in
/// package order.
#[derive(Default)]
pub(crate) struct Relied(HashMap<(usize, u32), Vec<Reliance>>);

impl Relied {
    /// The lines that rely on the item at `node` of `unit`.
    pub(crate) fn lines(&self, unit: usize, node: u32) -> &[Reliance] {
        self.0.get(&(unit, node)).map_or(&[], Vec::as_slice)
    }

    /// Where a rule that a relied-on item breaks is reported: at the item
    /// (`true`) when a line of its own package relies on it, and at each
    /// line of another package, which can only change the line.
    pub(crate) fn sites(&self, units: &[Unit], it: (usize, u32)) -> (bool, Vec<ImplFor>) {
        let package = |u: usize| units.get(u).map(|u| u.package);
        let (own, others): (Vec<&Reliance>, Vec<&Reliance>) = self
            .lines(it.0, it.1)
            .iter()
            .partition(|r| package(r.line.unit) == package(it.0));
        (!own.is_empty(), others.iter().map(|r| r.line).collect())
    }
}

/// The interface an `impl` line names, as written, or the whole line.
pub(crate) fn iface_span(ast: &Ast<'_>, line: u32) -> Span {
    ast.nodes(line)
        .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .map_or_else(|| ast.span(line), |c| ast.span(c))
}

/// Finds what each `impl` line of the build relies on.
pub(crate) fn build(
    pkg: &Package,
    units: &[Unit],
    tables: &[ItemTable],
    imports: &[FileImports],
    std: &StdSigs,
) -> Relied {
    let names = Names {
        pkg,
        units,
        tables,
        imports,
        std,
    };
    let mut out = Relied::default();
    for line in tables.iter().flat_map(|t| &t.impls) {
        let Some((iface, target)) = names.line(line) else {
            continue;
        };
        for (member, method) in names.declared(&iface) {
            if let Some(it) = names.serves(&target, &member, method) {
                out.0.entry((it.unit, it.node)).or_default().push(Reliance {
                    line: *line,
                    iface: iface.clone(),
                });
            }
        }
    }
    out
}

struct Names<'a> {
    pkg: &'a Package,
    units: &'a [Unit],
    tables: &'a [ItemTable],
    imports: &'a [FileImports],
    std: &'a StdSigs,
}

impl<'a> Names<'a> {
    fn ast(&self, unit: usize) -> Option<Ast<'a>> {
        self.units.get(unit)?.ast()
    }

    /// The interface and the target's head, when both have a name.
    fn line(&self, line: &ImplFor) -> Option<(Def, Def)> {
        let ast = self.ast(line.unit)?;
        let mut types = ast
            .nodes(line.node)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type));
        let iface = types.next()?;
        let target = types.next()?;
        Some((
            self.named(line.unit, line.node, iface)?,
            self.named(line.unit, line.node, target)?,
        ))
    }

    /// What type `n` names, in parentheses or not, unless it is a parameter
    /// of `owner`.
    fn named(&self, unit: usize, owner: u32, n: u32) -> Option<Def> {
        let ast = self.ast(unit)?;
        let n = ast.unparen(n);
        if ast.kind(n) != Some(SyntaxKind::PathType) {
            return None;
        }
        let name = ast.text(ast.upper(n)?);
        let pkg = |module: usize| {
            self.tables
                .get(module)?
                .types
                .contains_key(name)
                .then(|| Def::Pkg {
                    module,
                    name: Rc::from(name),
                })
        };
        if let Some(q) = ast.qualifier(n) {
            let imports = self.imports.get(unit)?;
            let at = *imports.by_name.get(ast.text(q))?;
            return match imports.list.get(at)?.target {
                Target::Module(m) => pkg(m),
                Target::Std(sm) => std_lib::STD_INTERFACES
                    .iter()
                    .find(|(m, i)| *m == sm.name && *i == name)
                    .map(|(m, i)| Def::Std(m, i)),
                _ => None,
            };
        }
        if crate::types::Env::tparam_names(&ast, owner)
            .iter()
            .any(|p| p == name)
        {
            return None;
        }
        pkg(*self.pkg.module_of.get(unit)?).or_else(|| {
            PRELUDE_IFACE_METHODS
                .iter()
                .find(|(i, _)| *i == name)
                .map(|(i, _)| Def::Prelude(i))
        })
    }

    /// The functions interface `iface` declares, each with whether it has a
    /// receiver.
    fn declared(&self, iface: &Def) -> Vec<(String, bool)> {
        match iface {
            Def::Prelude(i) => PRELUDE_IFACE_METHODS
                .iter()
                .filter(|(n, _)| n == i)
                .flat_map(|(_, ms)| ms.iter().map(|m| ((*m).to_string(), true)))
                .collect(),
            Def::Std(m, i) => (self.std.iface(m, i).into_iter().flatten())
                .map(|(n, s)| (n.clone(), s.receiver.is_some()))
                .collect(),
            Def::Pkg { module, name } => {
                let decl = self.tables.get(*module).and_then(|t| t.types.get(&**name));
                let Some((it, ast)) = decl.and_then(|it| Some((it, self.ast(it.unit)?))) else {
                    return Vec::new();
                };
                ast.nodes(it.node)
                    .filter(|&f| ast.kind(f) == Some(SyntaxKind::FnSig))
                    .filter_map(|f| {
                        Some((ast.text(ast.lower(f)?).to_string(), takes_self(&ast, f)))
                    })
                    .collect()
            }
        }
    }

    /// The package's item that gives `target` the function `member`: a
    /// method from the nearest level of its refinement chain, an associated
    /// function from its own.
    fn serves(&self, target: &Def, member: &str, method: bool) -> Option<Item> {
        let mut at = target.clone();
        for _ in 0..=MAX_REFINEMENT_LEVELS {
            let Def::Pkg { module, name } = &at else {
                return None;
            };
            let table = self.tables.get(*module)?;
            let own = table
                .methods
                .get(&**name)
                .and_then(|ms| ms.get(member))
                .filter(|it| {
                    it.kind == ItemKind::Fn
                        && self
                            .ast(it.unit)
                            .is_some_and(|a| takes_self(&a, it.node) == method)
                });
            if own.is_some() || !method {
                return own.copied();
            }
            let decl = table.types.get(&**name)?;
            let base = self.ast(decl.unit)?.refined(decl.node)?;
            at = self.named(decl.unit, decl.node, base)?;
        }
        None
    }
}

/// Whether function `f` has a receiver.
pub(crate) fn takes_self(ast: &Ast<'_>, f: u32) -> bool {
    ast.node_of(f, SyntaxKind::ParamList).is_some_and(|ps| {
        ast.nodes(ps)
            .any(|p| ast.has_keyword(p, Keyword::SelfValue))
    })
}
