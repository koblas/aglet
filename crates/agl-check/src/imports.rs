//! Imports (spec section 3): what each import names, E0153, E0198, E0160
//! for an import that names a module item, and after the scope walk E0162
//! and E0154. Imports are per file (decision N-4).

use crate::Unit;
use crate::items::ItemTable;
use crate::manifest::Manifest;
use crate::modules::Package;
use crate::std_lib::{self, StdModule};
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Span, SyntaxKind};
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
    /// The last segment, the name the import binds when it binds.
    pub(crate) name: String,
    /// The whole path, as `app.quotes`.
    pub(crate) path: String,
    pub(crate) target: Target,
    /// Whether this import binds its last segment. It does not after
    /// E0153 or an E0160 against a module item.
    pub(crate) binds: bool,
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

    pub(crate) fn span_of(&self, name: &str) -> Option<Span> {
        self.by_name
            .get(name)
            .and_then(|&i| self.list.get(i))
            .map(|imp| imp.span)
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
            let target = if first == "std" {
                match segs.get(1) {
                    Some(m) if segs.len() == 2 => {
                        std_lib::module(m).map_or(Target::Unknown, Target::Std)
                    }
                    _ => Target::Unknown,
                }
            } else if first == manifest.name {
                pkg.by_path
                    .get(&path)
                    .map_or(Target::Unknown, |&m| Target::Module(m))
            } else if manifest.dependencies.iter().any(|d| d == first) {
                Target::Dependency
            } else {
                Target::Unknown
            };
            // A module of test files only is left out of builds, and none of
            // its items may be used from another module: E0801, and the
            // import binds with no target, so its uses add nothing.
            let (target, item_of) = match target {
                Target::Module(m) if pkg.is_test_module(m) && pkg.module_of.get(i) != Some(&m) => {
                    o.push(Diagnostic::error(
                        "E0801",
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
                    let item_of = names_item(manifest, pkg, tables, &segs);
                    o.push(match &item_of {
                        Some(parent) => {
                            let seg = parent.rsplit('.').next().unwrap_or_default();
                            Diagnostic::error(
                                "E0160",
                                ast.span(path_node),
                                format!(
                                    "`{path}` names the item `{last}` of module `{parent}`, not \
                                     a module; import `{parent}` and write `{seg}.{last}`"
                                ),
                            )
                        }
                        None => Diagnostic::error(
                            "E0198",
                            ast.span(path_node),
                            unknown_module_message(&path, first, &manifest.name),
                        ),
                    });
                    (Target::Unknown, item_of)
                }
                t => (t, None),
            };
            let mut binds = item_of.is_none();
            if !binds {
                // E0160 above: the import binds nothing.
            } else if let Some(&earlier) = fi.by_name.get(last) {
                binds = false;
                let mut d = Diagnostic::error(
                    "E0153",
                    span,
                    format!(
                        "`{last}` is already imported; two imports cannot bind one name, and \
                         there are no aliases"
                    ),
                );
                if let Some(first_imp) = fi.list.get(earlier) {
                    d.related.push(Related {
                        span: first_imp.span,
                        message: format!("`{last}` is bound here"),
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
            } else if let Some(item) = items.and_then(|t| t.lower.get(last)) {
                binds = false;
                let mut d = Diagnostic::error(
                    "E0160",
                    span,
                    format!(
                        "this import binds `{last}`, which is already an item of this module; \
                         rename the item"
                    ),
                );
                if item.unit == i {
                    d.related.push(Related {
                        span: item.span,
                        message: format!("`{last}` is declared here"),
                    });
                }
                o.push(d);
            }
            if binds {
                fi.by_name.insert(last.to_string(), fi.list.len());
            }
            fi.list.push(Import {
                span,
                name: last.to_string(),
                path: path.clone(),
                target,
                binds,
                used: false,
                uses: 0,
            });
        }
        all.push(fi);
    }
    all
}

/// The module whose lower-case item an import path names, as `app.pricing`
/// for `import app.pricing.lookup`.
fn names_item(
    manifest: &Manifest,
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
        Some(&first) if first == manifest.name => {
            let &m = pkg.by_path.get(&parent_path)?;
            tables
                .get(m)?
                .lower
                .contains_key(last)
                .then_some(parent_path)
        }
        _ => None,
    }
}

fn unknown_module_message(path: &str, first: &str, package: &str) -> String {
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
    } else {
        format!(
            "no module `{path}`: `{first}` is neither this package (`{package}`), `std`, nor a \
             dependency in agl.toml"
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

/// E0162 for unused imports, then E0154 over the edges that remain.
pub(crate) fn finish(
    pkg: &Package,
    units: &[Unit],
    imports: &[FileImports],
    out: &mut [Vec<Diagnostic>],
) {
    // (from module, to module, unit, span) for each used import of a module.
    let mut edges: Vec<(usize, usize, usize, Span)> = Vec::new();
    for (i, fi) in imports.iter().enumerate() {
        let (Some(u), Some(o), Some(&from)) = (units.get(i), out.get_mut(i), pkg.module_of.get(i))
        else {
            continue;
        };
        for imp in &fi.list {
            if !imp.binds || matches!(imp.target, Target::Unknown) {
                continue;
            }
            if !imp.used {
                let name = u.file.slice(imp.span);
                o.push(
                    Diagnostic::error("E0162", imp.span, format!("`{name}` is never used"))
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
        }
    }
    report_cycles(pkg, units, &edges, out);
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
            o.push(Diagnostic::error("E0154", span, message));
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
