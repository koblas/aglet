//! Imports (spec section 3): what each import names, E0153, E0198, E0160
//! for an import that names a module item, and after the scope walk E0162,
//! E0158, E0159 and E0154. Imports are per file (decision N-4).

use crate::Unit;
use crate::items::ItemTable;
use crate::manifest::Manifest;
use crate::modules::Package;
use crate::std_lib::{self, StdModule};
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Span, SyntaxKind, TokenKind};
use std::collections::HashMap;

#[derive(Clone, Copy)]
pub(crate) enum Target {
    /// A module of this package, by index.
    Module(usize),
    Std(&'static StdModule),
    Dependency,
    /// E0198 was reported, or E0801 for a module of test files only. The
    /// name still binds, so its uses cascade no further.
    Unknown,
}

pub(crate) struct Import {
    pub(crate) span: Span,
    /// The qualifier the import binds when it binds: its alias, or else
    /// the last segment of its path.
    pub(crate) name: String,
    /// The last segment of the path.
    pub(crate) last: String,
    /// The alias token's span, for `import p as q`.
    pub(crate) alias: Option<Span>,
    /// From the end of the path to the end of the alias: ` as q`.
    pub(crate) alias_cut: Option<Span>,
    /// The whole path, as `app.quotes`.
    pub(crate) path: String,
    pub(crate) target: Target,
    /// Whether this import binds its last segment. It does not after
    /// E0153 or E0160.
    pub(crate) binds: bool,
    /// Whether the last segment is an item of the importing module, so the
    /// plain import would clash (E0153) and an alias is needed.
    pub(crate) last_is_item: bool,
    pub(crate) used: bool,
    /// How many names in the file go through this import.
    pub(crate) uses: usize,
}

#[derive(Default)]
pub(crate) struct FileImports {
    pub(crate) list: Vec<Import>,
    /// The binding imports, by last segment.
    pub(crate) by_name: HashMap<String, usize>,
}

impl FileImports {
    /// Marks the import bound to `name` used, and says whether there is one.
    pub(crate) fn use_name(&mut self, name: &str) -> bool {
        match self.by_name.get(name).and_then(|&i| self.list.get_mut(i)) {
            Some(imp) => {
                imp.used = true;
                imp.uses += 1;
                true
            }
            None => false,
        }
    }
}

/// Resolves every file's imports, reporting into `out`.
pub(crate) fn resolve(
    manifest: &Manifest,
    pkg: &Package,
    tables: &[ItemTable],
    units: &[Unit],
    out: &mut [Vec<Diagnostic>],
) -> Vec<FileImports> {
    let mut all = Vec::with_capacity(units.len());
    for (i, u) in units.iter().enumerate() {
        let mut fi = FileImports::default();
        let (Some(ast), Some(o)) = (u.ast(), out.get_mut(i)) else {
            all.push(fi);
            continue;
        };
        let Some(root) = ast.tree().root() else {
            all.push(fi);
            continue;
        };
        let items = pkg.module_of.get(i).and_then(|&m| tables.get(m));
        for decl in ast.nodes(root) {
            if ast.kind(decl) != Some(SyntaxKind::ImportDecl) {
                continue;
            }
            let Some(path_node) = ast.node_of(decl, SyntaxKind::ModPath) else {
                continue;
            };
            let segs: Vec<&str> = ast
                .tokens(path_node)
                .map(|t| ast.text(t))
                .filter(|s| *s != ".")
                .collect();
            let path = segs.join(".");
            let (Some(&first), Some(&last)) = (segs.first(), segs.last()) else {
                continue;
            };
            let span = ast.span(decl);
            // `as` and the alias are the import's own tokens, after the path.
            let alias = ast
                .tokens(decl)
                .filter(|&t| ast.token(t).is_some_and(|k| k.kind == TokenKind::Lower))
                .last();
            let bound = alias.map_or(last, |t| ast.text(t));
            let target = if first == "std" {
                match segs.get(1) {
                    Some(m) if segs.len() == 2 => {
                        std_lib::module(m).map_or(Target::Unknown, Target::Std)
                    }
                    _ => Target::Unknown,
                }
            } else {
                // The package's own modules, and those of a dependency that
                // loaded, are real; a handle whose package did not load is
                // an opaque dependency (decisions N-11, LK-10).
                let member = pkg.members.get(u.package);
                match member.and_then(|m| m.handles.get(first)) {
                    Some(None) => Target::Dependency,
                    _ => pkg
                        .resolve(u.package, &path)
                        .map_or(Target::Unknown, Target::Module),
                }
            };
            // A module of test files only is left out of builds, and none of
            // its items may be used from another module: E0801, and the
            // import binds with no target, so its uses add nothing.
            let (target, item_of) = match target {
                Target::Module(m) if pkg.is_test_module(m) && pkg.module_of.get(i) != Some(&m) => {
                    o.push(Diagnostic::error(
                        "test-module-import-forbidden",
                        ast.span(path_node),
                        format!(
                            "`{path}` holds only test files, which builds leave out: no other \
                             module may import it"
                        ),
                    ));
                    (Target::Unknown, None)
                }
                // An import names a module; one that names a module's item
                // is E0160 and binds nothing (spec section 7).
                Target::Unknown => {
                    let item_of = names_item(manifest, u.package, pkg, tables, &segs);
                    o.push(match &item_of {
                        Some(parent) => {
                            let seg = parent.rsplit('.').next().unwrap_or_default();
                            Diagnostic::error(
                                "import-item-forbidden",
                                ast.span(path_node),
                                format!(
                                    "`{path}` names the item `{last}` of module `{parent}`, not \
                                     a module; import `{parent}` and write `{seg}.{last}`"
                                ),
                            )
                        }
                        None => Diagnostic::error(
                            "import-module-unknown",
                            ast.span(path_node),
                            unknown_module_message(&path, first, manifest),
                        ),
                    });
                    (Target::Unknown, item_of)
                }
                t => (t, None),
            };
            let last_is_item = items.is_some_and(|t| t.lower.contains_key(last));
            let mut binds = item_of.is_none();
            if !binds {
                // E0160 above: the import binds nothing.
            } else if let Some(earlier) = fi.list.iter().find(|e| e.path == path && e.binds) {
                // The same module twice, whatever the aliases: one import.
                binds = false;
                let mut d = Diagnostic::error(
                    "import-module-duplicate",
                    span,
                    format!("`{path}` is already imported in this file"),
                );
                d.related.push(Related {
                    span: earlier.span,
                    message: format!("`{path}` is imported here"),
                });
                if ast.src.get(earlier.span.range()) == ast.src.get(span.range()) {
                    d = d.with_fix(
                        "remove the repeated import",
                        Applicability::Safe,
                        vec![delete_line(ast.src, span)],
                    );
                }
                o.push(d);
            } else if let Some(&earlier) = fi.by_name.get(bound) {
                binds = false;
                let advice = if alias.is_some() {
                    "choose another alias".to_string()
                } else {
                    alias_advice("one of them", &path, &segs)
                };
                let mut d = Diagnostic::error(
                    "import-qualifier-duplicate",
                    span,
                    format!(
                        "`{bound}` is already imported; two imports cannot bind one name, so \
                         {advice}"
                    ),
                );
                if let Some(first_imp) = fi.list.get(earlier) {
                    d.related.push(Related {
                        span: first_imp.span,
                        message: format!("`{bound}` is bound here"),
                    });
                    let same = ast.src.get(first_imp.span.range()) == ast.src.get(span.range());
                    if same {
                        d = d.with_fix(
                            "remove the repeated import",
                            Applicability::Safe,
                            vec![delete_line(ast.src, span)],
                        );
                    }
                }
                o.push(d);
            } else if let Some(item) = items.and_then(|t| t.lower.get(bound)) {
                // E0153 (ruling #618): a qualifier and a module item are two
                // module-level meanings of one name in one scope.
                binds = false;
                let advice = if alias.is_none() {
                    alias_advice("the import", &path, &segs)
                } else if !last_is_item && !fi.by_name.contains_key(last) {
                    format!("remove the alias: the plain `{last}` clashes with nothing")
                } else {
                    "choose another alias".to_string()
                };
                let mut d = Diagnostic::error(
                    "import-qualifier-duplicate",
                    span,
                    format!(
                        "`{bound}` is already an item of this module; an import cannot bind \
                         it too, so {advice}"
                    ),
                );
                if item.unit == i {
                    d.related.push(Related {
                        span: item.span,
                        message: format!("`{bound}` is declared here"),
                    });
                }
                o.push(d);
            }
            if binds {
                fi.by_name.insert(bound.to_string(), fi.list.len());
            }
            fi.list.push(Import {
                span,
                name: bound.to_string(),
                last: last.to_string(),
                alias: alias.map(|t| ast.token_span(t)),
                alias_cut: alias.map(|t| {
                    Span::new(
                        ast.span(path_node).end as usize,
                        ast.token_span(t).end as usize,
                    )
                }),
                path: path.clone(),
                target,
                binds,
                last_is_item,
                used: false,
                uses: 0,
            });
        }
        all.push(fi);
    }
    all
}

/// The advice to give `who` an alias, suggesting the path's last two
/// segments joined. A one-segment path has no such alias, and suggesting its
/// own name would clash again, so it gets the advice alone.
fn alias_advice(who: &str, path: &str, segs: &[&str]) -> String {
    match segs {
        [.., a, b] => format!("give {who} an alias, as `import {path} as {a}_{b}`"),
        _ => format!("give {who} an alias"),
    }
}

/// The module whose lower-case item an import path names, as `app.pricing`
/// for `import app.pricing.lookup`.
fn names_item(
    manifest: &Manifest,
    package: usize,
    pkg: &Package,
    tables: &[ItemTable],
    segs: &[&str],
) -> Option<String> {
    let (&last, parent) = segs.split_last()?;
    let parent_path = parent.join(".");
    match parent.first() {
        Some(&"std") if parent.len() == 2 => {
            let sm = std_lib::module(parent.get(1)?)?;
            (sm.closed && sm.values.contains(&last)).then_some(parent_path)
        }
        Some(&first) if first == manifest.name || pkg.resolve(package, first).is_some() => {
            let m = pkg.resolve(package, &parent_path)?;
            tables
                .get(m)?
                .lower
                .contains_key(last)
                .then_some(parent_path)
        }
        _ => None,
    }
}

fn unknown_module_message(path: &str, first: &str, manifest: &Manifest) -> String {
    let package = manifest.name.as_str();
    if first == "std" {
        format!(
            "`{path}` is not a standard library module; they are {}",
            std_lib::MODULES
                .iter()
                .map(|m| format!("`std.{}`", m.name))
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else if first == package {
        // `src/spec/` is reserved, so `app.spec…` is only ever under `spec/`.
        let segs: Vec<&str> = path.split('.').skip(1).collect();
        let root = if segs.first() == Some(&"spec") {
            ""
        } else {
            "src/"
        };
        format!(
            "no module `{path}`: there is no `.agl` file in `{root}{}/`",
            segs.join("/")
        )
    } else if manifest.dependencies.iter().any(|d| d.handle == first) {
        // A loaded dependency without that module; an unloaded handle never
        // reaches here (its imports are `Target::Dependency`).
        let segs: Vec<&str> = path.split('.').skip(1).collect();
        format!(
            "no module `{path}`: dependency `{first}` has no `.agl` file in its `src/{}/`",
            segs.join("/")
        )
    } else {
        let handles = if manifest.dependencies.is_empty() {
            "agl.toml declares none".to_string()
        } else {
            let mut names: Vec<String> = manifest
                .dependencies
                .iter()
                .map(|d| format!("`{}`", d.handle))
                .collect();
            names.sort();
            format!("agl.toml declares {}", names.join(", "))
        };
        format!(
            "no module `{path}`: `{first}` is not `std`, this package (`{package}`), or a \
             dependency handle; {handles}"
        )
    }
}

/// An edit that deletes the line holding `span`, and the blank line after
/// it when the line is alone between two blank lines.
pub(crate) fn delete_line(src: &str, span: Span) -> Edit {
    let start = src
        .get(..span.start as usize)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1);
    let mut end = src
        .get(span.end as usize..)
        .and_then(|s| s.find('\n'))
        .map_or(src.len(), |i| span.end as usize + i + 1);
    let before_blank = src.get(..start).is_some_and(|s| s.ends_with("\n\n"));
    let after_blank = src.get(end..).is_some_and(|s| s.starts_with('\n'));
    if before_blank && after_blank {
        end += 1;
    }
    Edit {
        span: Span::new(start, end),
        replace: String::new(),
    }
}

/// E0162 for unused imports, E0158 for an alias with no clash, E0159 for a
/// module's second alias, then E0154 over the edges that remain. An import
/// gets at most one of the first three, in that order.
pub(crate) fn finish(
    pkg: &Package,
    tables: &[ItemTable],
    units: &[Unit],
    imports: &[FileImports],
    out: &mut [Vec<Diagnostic>],
) {
    // (from module, to module, unit, span) for each used import of a module.
    let mut edges: Vec<(usize, usize, usize, Span)> = Vec::new();
    // Per module path, the first alias in the package: (name, unit, offset).
    let mut aliases: Vec<(usize, &Import)> = Vec::new();
    for (i, fi) in imports.iter().enumerate() {
        let (Some(u), Some(o), Some(&from)) = (units.get(i), out.get_mut(i), pkg.module_of.get(i))
        else {
            continue;
        };
        // A unit of doc-comment examples repeats its original's imports,
        // whose uses it has already lent the original.
        if u.synthetic.is_some() {
            continue;
        }
        // The file's words, read once and only when an alias needs them.
        let mut words: Option<FileWords> = None;
        for (at, imp) in fi.list.iter().enumerate() {
            if !imp.binds || matches!(imp.target, Target::Unknown) {
                continue;
            }
            if !imp.used {
                let name = u.file.slice(imp.span);
                o.push(
                    Diagnostic::error(
                        "import-name-unused",
                        imp.span,
                        format!("`{name}` is never used"),
                    )
                    .with_fix(
                        "remove the import",
                        Applicability::Safe,
                        vec![delete_line(u.file.text(), imp.span)],
                    ),
                );
                continue;
            }
            if let Target::Module(to) = imp.target {
                edges.push((from, to, i, imp.span));
            }
            let Some(alias) = imp.alias else { continue };
            // A module imported twice in this file is E0153's alone.
            let twice = fi
                .list
                .iter()
                .enumerate()
                .any(|(j, o)| j != at && o.path == imp.path);
            if twice {
                continue;
            }
            // An alias that settles a clash with a module item is needed.
            if imp.last_is_item || !needless_alias(fi, at) {
                aliases.push((i, imp));
                continue;
            }
            // E0158: the fix drops the alias and writes the plain name at
            // every use, unless that name is already taken in the file.
            let message = if imp.name == imp.last {
                format!(
                    "`{}` already binds `{}`; the alias repeats it",
                    imp.path, imp.last
                )
            } else {
                format!(
                    "no other import of this file binds `{}`, so `{}` needs no alias",
                    imp.last, imp.path
                )
            };
            let mut d = Diagnostic::error("import-alias-redundant", alias, message);
            let words = words.get_or_insert_with(|| FileWords::of(u));
            let taken = imp.name != imp.last && words.taken(&imp.last);
            if !taken {
                let mut edits = vec![Edit {
                    span: imp.alias_cut.unwrap_or(alias),
                    replace: String::new(),
                }];
                edits.extend(words.rename(&imp.name, &imp.last));
                d = d.with_fix(
                    format!("remove the alias and write `{}`", imp.last),
                    Applicability::Safe,
                    edits,
                );
            }
            o.push(d);
        }
    }
    report_second_aliases(pkg, tables, units, imports, &aliases, out);
    report_cycles(pkg, units, &edges, out);
}

/// Whether the alias of import `at` is E0158 (decision PK-1): an alias is
/// legal only where the plain import would clash, that is where another
/// import of the file binds its last segment. When several imports ending
/// in one segment are all aliased, the first is reported and the rest
/// stand: once its alias is gone, each of them clashes. Only imports that
/// bind a known, used module, imported once in the file, reach this check.
fn needless_alias(fi: &FileImports, at: usize) -> bool {
    let Some(imp) = fi.list.get(at) else {
        return false;
    };
    let others = || fi.list.iter().enumerate().filter(move |&(j, _)| j != at);
    if imp.name == imp.last {
        return true;
    }
    if others().any(|(_, o)| o.binds && o.name == imp.last) {
        return false;
    }
    // An earlier aliased import of the group is the one reported.
    !others().any(|(j, o)| {
        j < at
            && o.binds
            && o.used
            && !matches!(o.target, Target::Unknown)
            && o.last == imp.last
            && o.alias.is_some()
    })
}

/// E0159, both forms (decision PK-3), in (path, offset) order:
///
/// - A module under two aliases. The first alias is the module's, and each
///   other is reported with a fix that writes the first one instead. The fix
///   is withheld when that name is already an item of the file's module, a
///   name another import of the file binds, or any other word of the file.
/// - One alias for two modules. The first module is the alias's; an alias
///   for another module is reported, with no fix.
///
/// An import gets at most one, the first form when both hold. A reported
/// alias claims neither its module nor its name, so each fix writes an alias
/// that names only its own module.
fn report_second_aliases(
    pkg: &Package,
    tables: &[ItemTable],
    units: &[Unit],
    imports: &[FileImports],
    aliases: &[(usize, &Import)],
    out: &mut [Vec<Diagnostic>],
) {
    // Module path → (its alias, unit); alias → (its module path, unit).
    let mut first: HashMap<&str, (&str, usize)> = HashMap::new();
    let mut named: HashMap<&str, (&str, usize)> = HashMap::new();
    let mut words: HashMap<usize, FileWords> = HashMap::new();
    let in_unit = |unit: usize| {
        units
            .get(unit)
            .map_or_else(String::new, |f| format!(" in `{}`", f.file.name()))
    };
    for &(unit, imp) in aliases {
        let (Some(u), Some(o), Some(alias)) = (units.get(unit), out.get_mut(unit), imp.alias)
        else {
            continue;
        };
        let Some(&(name, at)) = first.get(imp.path.as_str()) else {
            if let Some(&(path, at)) = named.get(imp.name.as_str()) {
                o.push(Diagnostic::error(
                    "import-alias-ambiguous",
                    alias,
                    format!(
                        "`{}` already names `{path}`{}; an alias names at most one module \
                         across a package",
                        imp.name,
                        in_unit(at)
                    ),
                ));
                continue;
            }
            first.insert(&imp.path, (&imp.name, unit));
            named.insert(&imp.name, (&imp.path, unit));
            continue;
        };
        if name == imp.name {
            continue;
        }
        let elsewhere = in_unit(at);
        let mut d = Diagnostic::error(
            "import-alias-duplicate",
            alias,
            format!(
                "`{}` is already imported as `{name}`{elsewhere}; a module has at most one \
                 alias across a package",
                imp.path
            ),
        );
        let item = pkg
            .module_of
            .get(unit)
            .and_then(|&m| tables.get(m))
            .is_some_and(|t| t.lower.contains_key(name));
        let bound = imports
            .get(unit)
            .is_some_and(|fi| fi.by_name.contains_key(name));
        let words = words.entry(unit).or_insert_with(|| FileWords::of(u));
        if !item && !bound && !words.taken(name) {
            let mut edits = vec![Edit {
                span: alias,
                replace: name.to_string(),
            }];
            edits.extend(words.rename(&imp.name, name));
            d = d.with_fix(format!("write `{name}`"), Applicability::Safe, edits);
        }
        o.push(d);
    }
}

/// A file's significant tokens outside its imports, as (span, kind, text),
/// read once for the alias fixes.
struct FileWords {
    tokens: Vec<(Span, TokenKind, String)>,
}

impl FileWords {
    fn of(u: &Unit) -> FileWords {
        let Some(ast) = u.ast() else {
            return FileWords { tokens: Vec::new() };
        };
        let imports: Vec<Span> = ast.tree().root().map_or_else(Vec::new, |root| {
            ast.nodes(root)
                .filter(|&n| ast.kind(n) == Some(SyntaxKind::ImportDecl))
                .map(|n| ast.span(n))
                .collect()
        });
        let tokens = ast
            .parsed
            .tokens
            .iter()
            .filter(|t| {
                !matches!(
                    t.kind,
                    TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
                ) && !imports
                    .iter()
                    .any(|s| s.start <= t.span.start && t.span.end <= s.end)
            })
            .map(|t| {
                let text = ast.src.get(t.span.range()).unwrap_or_default();
                (t.span, t.kind, text.to_string())
            })
            .collect();
        FileWords { tokens }
    }

    /// Whether `name` is written as a lower-case token: a local, an item or
    /// a qualifier.
    fn taken(&self, name: &str) -> bool {
        self.tokens
            .iter()
            .any(|(_, k, t)| *k == TokenKind::Lower && t == name)
    }

    /// Edits that rename every use of the qualifier `from` to `to`: each
    /// `from` token that is not a member (after `.`) and is followed by
    /// `.`. A local or an item cannot share a qualifier's name (E0160), so
    /// every such token is a qualifier.
    fn rename(&self, from: &str, to: &str) -> Vec<Edit> {
        let dot = TokenKind::Punct(agl_syntax::Punct::Dot);
        let kind = |k: usize| self.tokens.get(k).map(|(_, kind, _)| *kind);
        self.tokens
            .iter()
            .enumerate()
            .filter(|&(k, (_, kind_k, text))| {
                *kind_k == TokenKind::Lower
                    && text == from
                    && kind(k + 1) == Some(dot)
                    && k.checked_sub(1).and_then(kind) != Some(dot)
            })
            .map(|(_, (span, _, _))| Edit {
                span: *span,
                replace: to.to_string(),
            })
            .collect()
    }
}

/// One E0154 per strongly connected component that has an edge, at its
/// edge with the smallest (path, offset). Units are sorted by path, so the
/// unit index orders paths.
fn report_cycles(
    pkg: &Package,
    units: &[Unit],
    edges: &[(usize, usize, usize, Span)],
    out: &mut [Vec<Diagnostic>],
) {
    let n = pkg.modules.len();
    let mut succ: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b, _, _) in edges {
        if let Some(s) = succ.get_mut(a) {
            s.push(b);
        }
    }
    let comp = components(&succ);
    // Per component on a cycle: (unit, span, module) of its first edge.
    let mut first_edge: HashMap<usize, (usize, Span, usize)> = HashMap::new();
    for &(a, b, unit, span) in edges {
        let (Some(&ca), Some(&cb)) = (comp.get(a), comp.get(b)) else {
            continue;
        };
        if ca != cb {
            continue;
        }
        let better = first_edge
            .get(&ca)
            .is_none_or(|&(u, s, _)| (unit, span.start) < (u, s.start));
        if better {
            first_edge.insert(ca, (unit, span, a));
        }
    }
    let mut members: HashMap<usize, Vec<&str>> = HashMap::new();
    for (k, &c) in comp.iter().enumerate() {
        if first_edge.contains_key(&c)
            && let Some(m) = pkg.modules.get(k)
        {
            members.entry(c).or_default().push(m.path.as_str());
        }
    }
    let mut found: Vec<_> = first_edge.into_iter().collect();
    found.sort_by_key(|&(_, (unit, span, _))| (unit, span.start));
    for (c, (unit, span, a)) in found {
        let names = members.get(&c).map(Vec::as_slice).unwrap_or_default();
        let here = pkg.modules.get(a).map_or("", |m| m.path.as_str());
        let message = if names.len() <= 1 {
            format!("module `{here}` imports itself")
        } else {
            format!(
                "import cycle among modules {}; the import graph must be acyclic",
                names
                    .iter()
                    .map(|m| format!("`{m}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        if units.get(unit).is_some()
            && let Some(o) = out.get_mut(unit)
        {
            o.push(Diagnostic::error("import-cycle-forbidden", span, message));
        }
    }
}

/// The strongly connected component of each node, by Tarjan's algorithm
/// with an explicit stack, in time linear in nodes and edges.
fn components(succ: &[Vec<usize>]) -> Vec<usize> {
    const UNSEEN: usize = usize::MAX;
    let n = succ.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0usize; n];
    let mut on_stack = vec![false; n];
    let mut comp = vec![UNSEEN; n];
    let mut stack: Vec<usize> = Vec::new();
    let mut next_index = 0;
    let mut next_comp = 0;
    for root in 0..n {
        if index.get(root) != Some(&UNSEEN) {
            continue;
        }
        // (node, position of the next successor to visit)
        let mut work: Vec<(usize, usize)> = vec![(root, 0)];
        while let Some(&mut (v, ref mut pos)) = work.last_mut() {
            if *pos == 0 && index.get(v) == Some(&UNSEEN) {
                if let (Some(i), Some(l), Some(o)) =
                    (index.get_mut(v), low.get_mut(v), on_stack.get_mut(v))
                {
                    *i = next_index;
                    *l = next_index;
                    *o = true;
                }
                next_index += 1;
                stack.push(v);
            }
            let next = succ.get(v).and_then(|s| s.get(*pos)).copied();
            *pos += 1;
            match next {
                Some(w) if index.get(w) == Some(&UNSEEN) => work.push((w, 0)),
                Some(w) => {
                    if on_stack.get(w) == Some(&true) {
                        let iw = index.get(w).copied().unwrap_or(UNSEEN);
                        if let Some(l) = low.get_mut(v) {
                            *l = (*l).min(iw);
                        }
                    }
                }
                None => {
                    work.pop();
                    let lv = low.get(v).copied().unwrap_or(0);
                    if let Some(&(parent, _)) = work.last()
                        && let Some(lp) = low.get_mut(parent)
                    {
                        *lp = (*lp).min(lv);
                    }
                    if Some(&lv) == index.get(v) {
                        while let Some(w) = stack.pop() {
                            if let Some(o) = on_stack.get_mut(w) {
                                *o = false;
                            }
                            if let Some(c) = comp.get_mut(w) {
                                *c = next_comp;
                            }
                            if w == v {
                                break;
                            }
                        }
                        next_comp += 1;
                    }
                }
            }
        }
    }
    comp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn components_group_cycles_only() {
        // 0 -> 1 -> 2 -> 1, 3 -> 3, 4 alone
        let succ = vec![vec![1], vec![2], vec![1], vec![3], vec![]];
        let c = components(&succ);
        assert_eq!(c.get(1), c.get(2));
        assert_ne!(c.first(), c.get(1));
        assert_ne!(c.get(3), c.get(4));
        assert_ne!(c.first(), c.get(4));
    }

    #[test]
    fn components_handle_long_chains() {
        let n = 100_000;
        let succ: Vec<Vec<usize>> = (0..n).map(|i| vec![(i + 1) % n]).collect();
        let c = components(&succ);
        assert!(c.iter().all(|&x| Some(&x) == c.first()));
    }
}
