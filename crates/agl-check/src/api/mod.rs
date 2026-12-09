//! Interface files (spec sections 3 and 14; design 026): `agl api` writes
//! one `api.agli` per module under `src/`, listing every `pub` item as a
//! declaration with no body, in sorted order, with its contracts, its
//! attributes and the derived `reaches`, `traps` and `foreign` lines.
//!
//! Layout comes from the formatter, run on a synthetic declaration whose
//! body is empty, so a body never moves an interface file's text. The
//! exception is a `@deprecated` function whose body another module could
//! put in place of a call (DOC-SPEC 5, "Deprecation"): its body is shown,
//! after the derived lines.

pub mod diff;
pub(crate) mod graph;
pub(crate) mod wire;

use crate::Unit;
use crate::deprecate::Deprecations;
use crate::imports::FileImports;
use crate::modules::Package;
use crate::syntax::Ast;
use crate::types::Env;
use agl_syntax::diag::Edit;
use agl_syntax::{
    Applicability, Diagnostic, Keyword, Punct, SourceFile, Span, SyntaxKind, TokenKind, WalkEvent,
    fmt,
};
use graph::Graph;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// One interface file: its package-relative path and its text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApiFile {
    /// `src/api.agli` for the root module, `src/quotes/api.agli` below it.
    pub path: String,
    pub text: String,
}

/// The capability types of spec section 8, the ones a `reaches` line lists.
pub(crate) const CAPABILITIES: &[&str] = &[
    "Io", "Clock", "Net", "Fs", "Rand", "Env", "Proc", "Console", "Log", "Group",
];

/// One entry and where it sorts: by type (or item) name, then by rank
/// within a type's group, then by member name.
struct Entry {
    group: String,
    rank: u8,
    name: String,
    text: String,
}

/// The interface file of every module under `src/`, in module order.
/// `wire` is [`wire::reached`]'s: each module's types on the wire.
pub(crate) fn render(
    pkg: &Package,
    units: &[Unit],
    imports: &[FileImports],
    graph: &Graph,
    wire: &BTreeMap<usize, BTreeSet<String>>,
    deps: &Deprecations,
    internal: &mut Vec<String>,
) -> Vec<ApiFile> {
    // A module's canonical qualifier: its package-wide alias, which E0159
    // makes unique, or else its last segment.
    let mut canon: HashMap<&str, &str> = HashMap::new();
    for imp in imports.iter().flat_map(|f| &f.list) {
        if imp.alias.is_some() {
            canon.insert(&imp.path, &imp.name);
        }
    }
    let resources = package_resources(pkg, units);
    let mut out = Vec::new();
    for (m, module) in pkg.modules.iter().enumerate() {
        let Some(dir) = module
            .files
            .iter()
            .filter_map(|&f| units.get(f))
            .map(|u| u.file.name())
            .find(|p| p.starts_with("src/"))
            .and_then(|p| p.rsplit_once('/').map(|(d, _)| d.to_string()))
        else {
            continue;
        };
        let mut entries = Vec::new();
        let mut wire_entries = Vec::new();
        for &f in &module.files {
            if pkg.is_test(f) {
                continue;
            }
            let Some(ast) = units.get(f).and_then(Unit::ast) else {
                continue;
            };
            let mut quals = HashMap::new();
            for imp in imports
                .get(f)
                .map(|i| i.list.as_slice())
                .unwrap_or_default()
            {
                if imp.binds {
                    let c = canon.get(imp.path.as_str()).copied().unwrap_or(&imp.last);
                    quals.insert(imp.name.clone(), (imp.path.clone(), c.to_string()));
                }
            }
            let r = Renderer {
                ast,
                unit: f,
                graph,
                module: &module.path,
                local_types: local_types(module.files.iter().filter_map(|&u| units.get(u))),
                resources: &resources,
                quals,
                qual_tokens: qualifier_tokens(ast),
                faults: RefCell::new(Vec::new()),
                deps,
            };
            r.items(&mut entries);
            if let Some(w) = wire.get(&m) {
                r.wire_items(w, &mut wire_entries);
            }
            let file = units.get(f).map(|u| u.file.name()).unwrap_or_default();
            for m in r.faults.into_inner() {
                internal.push(format!("{file}: api: {m}"));
            }
        }
        entries.sort_by(|a, b| (&a.group, a.rank, &a.name).cmp(&(&b.group, b.rank, &b.name)));
        wire_entries.sort_by(|a, b| a.group.cmp(&b.group));
        let mut text = format!("module {}\n", module.path);
        for e in entries {
            text.push('\n');
            text.push_str(&e.text);
            text.push('\n');
        }
        if !wire_entries.is_empty() {
            text.push_str("\nwire\n");
        }
        for e in wire_entries {
            text.push('\n');
            text.push_str(&e.text);
            text.push('\n');
        }
        out.push(ApiFile {
            path: format!("{dir}/api.agli"),
            text,
        });
    }
    out
}

/// One significant token, and whether the source had a gap before it.
#[derive(Clone)]
struct Piece {
    text: String,
    gap: bool,
}

struct Renderer<'a, 'g> {
    ast: Ast<'a>,
    unit: usize,
    graph: &'g Graph,
    /// The module's path.
    module: &'g str,
    /// The types and interfaces the module declares.
    /// The module's types and interfaces, each with whether it is `pub`.
    local_types: HashMap<String, bool>,
    /// Every resource type the package declares, by module path and name.
    resources: &'g HashSet<(String, String)>,
    /// Each qualifier the file binds: the module path and the canonical
    /// qualifier for it.
    quals: HashMap<String, (String, String)>,
    /// The qualifier tokens of the file's written types and bounds,
    /// which print canonically.
    qual_tokens: HashSet<u32>,
    /// Layout steps that could not be done (API-D4): each is a renderer
    /// bug, reported as an internal error rather than written as a
    /// different file.
    faults: RefCell<Vec<String>>,
    /// The package's deprecated functions, whose bodies may be shown.
    deps: &'g Deprecations,
}

/// The types and interfaces the files declare, each with whether it is
/// `pub`.
fn local_types<'u>(units: impl Iterator<Item = &'u Unit>) -> HashMap<String, bool> {
    let mut out = HashMap::new();
    for ast in units.filter_map(Unit::ast) {
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for d in ast.nodes(root) {
            if matches!(
                ast.kind(d),
                Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl | SyntaxKind::ForeignDecl)
            ) && let Some(u) = ast.upper(d)
            {
                out.insert(ast.text(u).to_string(), ast.has_keyword(d, Keyword::Pub));
            }
        }
    }
    out
}

/// Every resource type the package declares, `foreign` ones included, by
/// module path and name.
fn package_resources(pkg: &Package, units: &[Unit]) -> HashSet<(String, String)> {
    let mut out = HashSet::new();
    for module in &pkg.modules {
        for ast in module.files.iter().filter_map(|&f| units.get(f)?.ast()) {
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for d in ast.nodes(root) {
                if matches!(
                    ast.kind(d),
                    Some(SyntaxKind::TypeDecl | SyntaxKind::ForeignDecl)
                ) && ast.has_keyword(d, Keyword::Resource)
                    && let Some(u) = ast.upper(d)
                {
                    out.insert((module.path.clone(), ast.text(u).to_string()));
                }
            }
        }
    }
    out
}

/// The module qualifier tokens of every written type and bound of a
/// file.
fn qualifier_tokens(ast: Ast<'_>) -> HashSet<u32> {
    ast.tree()
        .preorder()
        .filter_map(|ev| match ev {
            WalkEvent::Enter(n)
                if matches!(ast.kind(n), Some(SyntaxKind::PathType | SyntaxKind::Bound)) =>
            {
                ast.qualifier(n)
            }
            _ => None,
        })
        .collect()
}

impl Renderer<'_, '_> {
    fn items(&self, out: &mut Vec<Entry>) {
        let ast = self.ast;
        let Some(root) = ast.tree().root() else {
            return;
        };
        for n in ast.nodes(root) {
            let public = ast.has_keyword(n, Keyword::Pub);
            match ast.kind(n) {
                Some(SyntaxKind::FnDecl) if public => {
                    let name = self.lower_name(n);
                    let text = self.function(n, None);
                    out.push(self.documented(n, entry(&name, 0, "", text)));
                }
                Some(SyntaxKind::ForeignDecl) if public => {
                    let is_fn = ast.has_keyword(n, Keyword::Fn);
                    let name = if is_fn {
                        self.lower_name(n)
                    } else {
                        self.upper_name(n)
                    };
                    let mut text = self.layout(&join(&self.pieces(n, &[])), "");
                    if is_fn {
                        text.push_str(&self.derived(n, "  ", None));
                    }
                    out.push(self.documented(n, entry(&name, 0, "", text)));
                }
                Some(SyntaxKind::ConstDecl) if public => {
                    let name = self.lower_name(n);
                    let head = self.until(n, Punct::Eq);
                    out.push(
                        self.documented(n, entry(&name, 0, "", self.layout(&join(&head), " = 0"))),
                    );
                }
                Some(SyntaxKind::TypeDecl) if public => {
                    let name = self.upper_name(n);
                    let text = if ast.has_keyword(n, Keyword::Opaque) {
                        join(&self.until(n, Punct::Eq))
                    } else {
                        self.layout(&join(&self.pieces(n, &[])), "")
                    };
                    out.push(self.documented(n, entry(&name, 0, "", text)));
                }
                Some(SyntaxKind::InterfaceDecl) if public => {
                    out.push(
                        self.documented(n, entry(&self.upper_name(n), 0, "", self.interface(n))),
                    );
                }
                Some(SyntaxKind::ImplDecl) => self.impl_entries(n, out),
                _ => {}
            }
        }
    }

    /// The `wire` block's entries of this file (design 167): each type
    /// named in `wire` that the entries do not print in full, private or
    /// `pub opaque`, as its whole declaration printed as a `pub type`
    /// entry is: its leading `///` lines kept, its fields' and variants'
    /// dropped, so a doc edit leaves the layout as it was.
    fn wire_items(&self, wire: &BTreeSet<String>, out: &mut Vec<Entry>) {
        let ast = self.ast;
        let Some(root) = ast.tree().root() else {
            return;
        };
        for n in ast.nodes(root) {
            if ast.kind(n) != Some(SyntaxKind::TypeDecl) {
                continue;
            }
            let name = self.upper_name(n);
            let shown = ast.has_keyword(n, Keyword::Pub) && !ast.has_keyword(n, Keyword::Opaque);
            if shown || !wire.contains(&name) {
                continue;
            }
            let text = self.layout(&join(&self.pieces(n, &[])), "");
            out.push(self.documented(n, entry(&name, 0, "", text)));
        }
    }

    /// [`format_decl`], with a refusal recorded as a fault (API-D4) and the
    /// declaration kept as written.
    fn layout(&self, src: &str, tail: &str) -> String {
        format_decl(src, tail).unwrap_or_else(|m| {
            self.fault(m);
            src.to_string()
        })
    }

    fn fault(&self, m: String) {
        self.faults.borrow_mut().push(m);
    }

    /// A function's header and clauses, then its derived lines. With
    /// `owner`, an associated function is written `Owner.name(…)` and a
    /// method `fn name(self…)` (spec section 13's notation).
    fn function(&self, n: u32, owner: Option<&str>) -> String {
        let ast = self.ast;
        let mut ps = self.header(n);
        let mut rename = None;
        if let Some(owner) = owner {
            ps.retain(|p| p.text != "pub");
            if let Some(first) = ps.first_mut() {
                first.gap = false;
            }
            let method = ast
                .node_of(n, SyntaxKind::ParamList)
                .and_then(|l| ast.nodes(l).next())
                .is_some_and(|p| ast.has_keyword(p, Keyword::SelfValue));
            if !method {
                // Padded so the header is as wide as `Owner.name`.
                let name = self.lower_name(n);
                let pad = "x".repeat((owner.len() + 1).saturating_sub(3));
                if let Some(p) = ps.iter_mut().find(|p| p.text == name) {
                    p.text = format!("{pad}{name}");
                }
                rename = Some((format!("fn {pad}{name}"), format!("{owner}.{name}")));
            }
        }
        let head = join(&ps);
        let mut text = self.layout(&format!("{head} {{}}"), " {}");
        let derived = self.derived(n, "  ", owner);
        let body = self.shown_body(n).and_then(|b| {
            let whole = self.layout(&format!("{head} {b}"), "");
            let rest = whole.strip_prefix(&text).map(str::to_string);
            if rest.is_none() {
                self.fault(format!("`{whole}` does not start with its header `{text}`"));
            }
            rest
        });
        if let Some((from, to)) = rename {
            match text.strip_prefix(&from) {
                Some(rest) => text = format!("{to}{rest}"),
                None => self.fault(format!("`{to}`: the header does not start `{from}`")),
            }
        }
        text.push_str(&derived);
        if let Some(body) = body {
            // After derived lines the body opens on its own line, as it
            // does after written clauses.
            match body.strip_prefix(' ') {
                Some(b) if !derived.is_empty() => {
                    text.push('\n');
                    text.push_str(b);
                }
                _ => text.push_str(&body),
            }
        }
        text
    }

    /// The source of function `n`'s body when `api.agli` shows it: the
    /// function is `@deprecated` and a call from another module can be
    /// given its body (DOC-SPEC 5, "Deprecation"). As everywhere in the
    /// file (DOC-SPEC 4), comments are dropped (a comment alone on its line
    /// with its line) and another module's items take their canonical
    /// qualifier.
    fn shown_body(&self, n: u32) -> Option<String> {
        let dep = self.deps.by_decl.get(&(self.unit, n))?.as_ref()?;
        if !dep.migration.as_ref()?.shown_outside() {
            return None;
        }
        let ast = self.ast;
        let src = ast.src;
        let block = ast.node_of(n, SyntaxKind::Block)?;
        let span = ast.span(block);
        // (start, end, replacement), in source order.
        let mut edits: Vec<(usize, usize, String)> = Vec::new();
        let canon = |q: u32| {
            let (_, c) = self.quals.get(ast.text(q))?;
            (c != ast.text(q)).then(|| {
                let s = ast.token_span(q);
                (s.start as usize, s.end as usize, c.clone())
            })
        };
        for ev in ast.tree().preorder_from(block) {
            match ev {
                WalkEvent::Token(t)
                    if ast.token(t).is_some_and(|k| k.kind == TokenKind::Comment) =>
                {
                    let s = ast.token_span(t);
                    let (start, end) = (s.start as usize, s.end as usize);
                    let line = src.get(..start)?.rfind('\n').map_or(0, |i| i + 1);
                    let before = src.get(line..start)?;
                    if before.trim().is_empty() && src.get(end..end + 1) == Some("\n") {
                        edits.push((line, end + 1, String::new()));
                    } else {
                        edits.push((line + before.trim_end().len(), end, String::new()));
                    }
                }
                WalkEvent::Enter(e) => {
                    let q = match ast.kind(e) {
                        Some(SyntaxKind::FieldExpr) => ast
                            .nodes(e)
                            .next()
                            .filter(|&b| ast.kind(b) == Some(SyntaxKind::NameExpr))
                            .and_then(|b| ast.lower(b)),
                        Some(SyntaxKind::PathType | SyntaxKind::CtorPat) => ast.qualifier(e),
                        _ => None,
                    };
                    edits.extend(q.and_then(canon));
                }
                _ => {}
            }
        }
        edits.sort_by_key(|e| e.0);
        let mut out = String::new();
        let mut at = span.start as usize;
        for (start, end, with) in edits {
            out.push_str(src.get(at..start)?);
            out.push_str(&with);
            at = end;
        }
        out.push_str(src.get(at..span.end as usize)?);
        Some(out)
    }

    /// The capability std type `qual.name` holds (`rand.Secure` holds
    /// `Rand`, decision RN-9), with `qual` the file's qualifier or its
    /// canonical spelling.
    fn held(&self, qual: &str, name: &str) -> Option<&'static str> {
        let (path, _) = self
            .quals
            .get(qual)
            .or_else(|| self.quals.values().find(|(_, c)| c == qual))?;
        crate::std_lib::holds_capability(path.strip_prefix("std.")?, name)
    }

    /// The interface-file name of type `name`, qualified by `qual` as the
    /// file writes it, when it is a resource type.
    fn resource(&self, qual: Option<&str>, name: &str) -> Option<String> {
        let Some(q) = qual else {
            let local = (self.module.to_string(), name.to_string());
            return self.resources.contains(&local).then(|| name.to_string());
        };
        let (path, canon) = self
            .quals
            .get(q)
            .or_else(|| self.quals.values().find(|(_, c)| c == q))?;
        let found = match path.strip_prefix("std.") {
            Some(m) => crate::types::STD_RESOURCES.contains(&(m, name)),
            None => self.resources.contains(&(path.clone(), name.to_string())),
        };
        found.then(|| format!("{canon}.{name}"))
    }

    /// Pushes the head of every resource type written in type `t`: through
    /// type arguments and tuples, not into function types (decision SL-30).
    fn resources_in(&self, t: u32, out: &mut Vec<String>) {
        let ast = self.ast;
        match ast.kind(t) {
            Some(SyntaxKind::FnType) => return,
            Some(SyntaxKind::PathType) => {
                if let Some(u) = ast.upper(t)
                    && let Some(r) =
                        self.resource(ast.qualifier(t).map(|q| ast.text(q)), ast.text(u))
                {
                    out.push(r);
                }
            }
            _ => {}
        }
        for c in ast.nodes(t) {
            self.resources_in(c, out);
        }
    }

    /// The `reaches`, `traps` and `foreign` lines of function `n`, each
    /// on its own line after a newline.
    /// `receiver` is the type `self` has, when the function is in an impl.
    fn derived(&self, n: u32, indent: &str, receiver: Option<&str>) -> String {
        let ast = self.ast;
        let mut caps: Vec<String> = Vec::new();
        if let Some(list) = ast.node_of(n, SyntaxKind::ParamList) {
            for p in ast.nodes(list) {
                if ast.has_keyword(p, Keyword::SelfValue)
                    && let Some(r) = receiver
                {
                    if let Some(c) = CAPABILITIES.iter().find(|c| **c == r) {
                        caps.push(c.to_string());
                    }
                    // A method of a resource type reaches it (decision
                    // SL-30). `r` is the impl's type with no arguments.
                    let (q, name) = r.split_once('.').map_or((None, r), |(q, x)| (Some(q), x));
                    if let Some(res) = self.resource(q, name) {
                        caps.push(res);
                    }
                    // `impl I for rand.Secure`: the receiver holds `Rand`.
                    if let Some((q, name)) = r.split_once('.')
                        && let Some(c) = self.held(q, name)
                    {
                        caps.push(c.to_string());
                    }
                }
                let ty = ast
                    .nodes(p)
                    .find(|&t| ast.kind(t) == Some(SyntaxKind::PathType));
                let name = ty
                    .filter(|&t| ast.qualifier(t).is_none())
                    .and_then(|t| ast.upper(t))
                    .map(|t| ast.text(t));
                if let Some(c) = name.and_then(|x| CAPABILITIES.iter().find(|c| **c == x)) {
                    caps.push(c.to_string());
                }
                // A std type that holds a capability reaches it: a
                // `rand.Secure` parameter reaches `Rand` (decision RN-9).
                if let Some(t) = ty
                    && let Some(q) = ast.qualifier(t)
                    && let Some(u) = ast.upper(t)
                    && let Some(c) = self.held(ast.text(q), ast.text(u))
                {
                    caps.push(c.to_string());
                }
                if let Some(t) = ast
                    .nodes(p)
                    .find(|&t| ast.kind(t).is_some_and(SyntaxKind::is_type))
                {
                    self.resources_in(t, &mut caps);
                }
            }
        }
        caps.sort_unstable();
        caps.dedup();
        let mut s = String::new();
        if !caps.is_empty() {
            s.push_str(&format!("\n{indent}reaches {}", caps.join(", ")));
        }
        let facts = self.graph.of((self.unit, n));
        let traps = facts.traps();
        if !traps.is_empty() {
            s.push_str(&format!("\n{indent}traps {}", traps.join(", ")));
        }
        if facts.foreign {
            s.push_str(&format!("\n{indent}foreign"));
        }
        s
    }

    fn interface(&self, n: u32) -> String {
        let ast = self.ast;
        let head = self.until(n, Punct::LBrace);
        let mut members = Vec::new();
        let mut laws = 0;
        for m in ast.nodes(n) {
            match ast.kind(m) {
                Some(SyntaxKind::FnSig) => {
                    members.push(format!(
                        "{}{}",
                        self.docs(m, ""),
                        join(&self.pieces(m, &[]))
                    ));
                }
                Some(SyntaxKind::LawDecl) => {
                    laws += 1;
                    members.push(format!(
                        "{}{} {{}}",
                        self.docs(m, ""),
                        join(&self.header(m))
                    ));
                }
                _ => {}
            }
        }
        let src = format!("{} {{\n{}\n}}", join(&head), members.join("\n"));
        let text = self.layout(&src, "");
        // Only a law's placeholder body ends a line with ` {}`; a comment
        // may end that way too, and keeps its text.
        let placeholder = |l: &str| l.ends_with(" {}") && !l.trim_start().starts_with("//");
        let bodies = text.lines().filter(|l| placeholder(l)).count();
        if bodies != laws {
            self.fault(format!(
                "interface `{}`: {bodies} placeholder bodies for {laws} laws",
                self.upper_name(n)
            ));
        }
        text.lines()
            .map(|l| match l.strip_suffix(" {}") {
                Some(head) if placeholder(l) => head,
                _ => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The entries an `impl` contributes: the `pub` members of an inherent
    /// impl of a `pub` type, or one line for `impl I for T` when the
    /// interface and the type are both visible outside the module.
    fn impl_entries(&self, n: u32, out: &mut Vec<Entry>) {
        let ast = self.ast;
        let types: Vec<u32> = ast
            .nodes(n)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .collect();
        let has_for = ast.has_keyword(n, Keyword::For);
        let target = if has_for { types.get(1) } else { types.first() };
        let Some(&target) = target else { return };
        let Some(tname) = self.type_name(target) else {
            return;
        };
        let head = self.until(n, Punct::LBrace);
        if has_for {
            let Some(&iface) = types.first() else { return };
            if !self.visible_type(iface) {
                return;
            }
            // A blanket impl (`impl<T: Show> Describe for T`) sorts with its
            // interface; any other with its type, when that is visible.
            let blanket = Env::tparam_names(&ast, n).contains(&tname);
            // A method's receiver is of the impl's type: `impl Fetch for Net`,
            // `impl Describe for rand.Secure`.
            let qualified = match ast.qualifier(target) {
                Some(q) => format!("{}.{tname}", ast.text(q)),
                None => tname.clone(),
            };
            let receiver = (!blanket).then_some(qualified.as_str());
            let group = if blanket {
                self.type_name(iface).unwrap_or_default()
            } else if self.visible_type(target) {
                tname.clone()
            } else {
                return;
            };
            out.push(self.documented(
                n,
                entry(&group, 3, &join(&head), self.impl_block(n, &head, receiver)),
            ));
            return;
        }
        if !self.visible_type(target) {
            return;
        }
        if ast.node_of(n, SyntaxKind::TypeParams).is_some() {
            out.push(self.documented(n, entry(&tname, 1, &join(&head), join(&head))));
        }
        for m in ast.nodes(n) {
            if !ast.has_keyword(m, Keyword::Pub) {
                continue;
            }
            match ast.kind(m) {
                Some(SyntaxKind::FnDecl) => {
                    let name = self.lower_name(m);
                    out.push(
                        self.documented(m, entry(&tname, 2, &name, self.function(m, Some(&tname)))),
                    );
                }
                Some(SyntaxKind::ConstDecl) => {
                    let name = self.lower_name(m);
                    let mut ps = self.until(m, Punct::Eq);
                    ps.retain(|p| p.text != "pub" && p.text != "let");
                    let text = format!("{tname}.{}", join(&ps).trim_start());
                    out.push(self.documented(m, entry(&tname, 2, &name, text)));
                }
                _ => {}
            }
        }
    }

    /// An `impl I for T` as a block: its header, then each function with
    /// its clauses and derived lines, sorted by name.
    fn impl_block(&self, n: u32, head: &[Piece], receiver: Option<&str>) -> String {
        let ast = self.ast;
        let mut fns: Vec<(String, u32)> = ast
            .nodes(n)
            .filter(|&m| ast.kind(m) == Some(SyntaxKind::FnDecl))
            .map(|m| (self.lower_name(m), m))
            .collect();
        fns.sort();
        let header = join(head);
        // The formatted header, which may wrap over several lines.
        let head_text = self.layout(&format!("{header} {{}}"), " {}");
        let head_lines = head_text.lines().count();
        let mut text = format!("{head_text} {{");
        for (_, m) in fns {
            let sig = join(&self.header(m));
            let src = format!("{header} {{\n{sig} {{}}\n}}");
            let formatted = self.layout(&src, "");
            let inner: Vec<&str> = formatted
                .lines()
                .skip(head_lines)
                .filter(|l| *l != "}" && l.trim() != "{}")
                .map(|l| l.strip_suffix(" {}").unwrap_or(l))
                .collect();
            text.push('\n');
            text.push_str(&self.docs(m, "  "));
            text.push_str(&inner.join("\n"));
            text.push_str(&self.derived(m, "    ", receiver));
        }
        text.push_str("\n}");
        text
    }

    /// The `///` lines that lead declaration `n`, each indented and ended
    /// by a newline (spec section 3: interface files keep doc comments).
    fn docs(&self, n: u32, indent: &str) -> String {
        let ast = self.ast;
        let mut s = String::new();
        for c in ast.tree().children(n) {
            let agl_syntax::Child::Token(t) = c else {
                break;
            };
            match ast.token(*t).map(|k| k.kind) {
                Some(TokenKind::DocComment) => {
                    s.push_str(indent);
                    s.push_str(ast.text(*t).trim_end());
                    s.push('\n');
                }
                Some(TokenKind::Newline | TokenKind::Comment) => {}
                _ => break,
            }
        }
        s
    }

    /// `e` with the doc comments of declaration `n` before its text.
    fn documented(&self, n: u32, mut e: Entry) -> Entry {
        e.text = format!("{}{}", self.docs(n, ""), e.text);
        e
    }

    /// The bare name of a written type, as `Money` for `Money<T>`.
    fn type_name(&self, t: u32) -> Option<String> {
        let ast = self.ast;
        if ast.kind(t) != Some(SyntaxKind::PathType) {
            return None;
        }
        ast.upper(t).map(|u| ast.text(u).to_string())
    }

    /// Whether a written type is visible outside this module: qualified
    /// (another module's, which exports it), a prelude type, or a `pub`
    /// type of this file's module.
    fn visible_type(&self, t: u32) -> bool {
        if self.ast.qualifier(t).is_some() {
            return true;
        }
        let Some(name) = self.type_name(t) else {
            return false;
        };
        // A type of any file of the module by whether it is `pub`; any
        // other (prelude, imported, a type parameter) is visible.
        self.local_types.get(&name).copied().unwrap_or(true)
    }

    fn lower_name(&self, n: u32) -> String {
        self.ast
            .lower(n)
            .map(|t| self.ast.text(t).to_string())
            .unwrap_or_default()
    }

    fn upper_name(&self, n: u32) -> String {
        self.ast
            .upper(n)
            .map(|t| self.ast.text(t).to_string())
            .unwrap_or_default()
    }

    /// The significant tokens of `n` before its first direct `stop` token.
    fn until(&self, n: u32, stop: Punct) -> Vec<Piece> {
        let ast = self.ast;
        let stop_at = ast
            .tokens(n)
            .find(|&t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(stop)));
        self.walk(n, &[], stop_at)
    }

    /// The significant tokens of declaration `n` before its own body. A
    /// block inside a clause (`requires if a { b } else { c }`) is kept.
    fn header(&self, n: u32) -> Vec<Piece> {
        let ast = self.ast;
        let open = ast
            .node_of(n, SyntaxKind::Block)
            .and_then(|b| ast.tokens(b).next());
        self.walk(n, &[], open)
    }

    /// The significant tokens of `n`, leaving out the subtrees of the
    /// given kinds, with every union's members sorted (IMP-10).
    fn pieces(&self, n: u32, skip: &[SyntaxKind]) -> Vec<Piece> {
        self.walk(n, skip, None)
    }

    /// [`Renderer::pieces`], ending before token `stop` when given.
    fn walk(&self, n: u32, skip: &[SyntaxKind], stop: Option<u32>) -> Vec<Piece> {
        let ast = self.ast;
        let mut ps: Vec<Piece> = Vec::new();
        let mut prev = None;
        let mut skipping: Option<u32> = None;
        // Each open union: where it starts and its members' ranges. A
        // union is sorted when it is left, after the unions inside it.
        let mut unions: HashMap<u32, (usize, Vec<(usize, usize)>)> = HashMap::new();
        let mut member_of: HashMap<u32, u32> = HashMap::new();
        let mut member_start: HashMap<u32, usize> = HashMap::new();
        for ev in ast.tree().preorder_from(n) {
            match ev {
                WalkEvent::Enter(m) => {
                    if skipping.is_some() {
                        continue;
                    }
                    if m != n && ast.kind(m).is_some_and(|k| skip.contains(&k)) {
                        skipping = Some(m);
                        continue;
                    }
                    if member_of.contains_key(&m) {
                        member_start.insert(m, ps.len());
                    }
                    if ast.kind(m) == Some(SyntaxKind::UnionType) {
                        unions.insert(m, (ps.len(), Vec::new()));
                        member_of.extend(ast.nodes(m).map(|c| (c, m)));
                    }
                }
                WalkEvent::Leave(m) => {
                    if skipping.is_some() {
                        if skipping == Some(m) {
                            skipping = None;
                        }
                        continue;
                    }
                    if let Some((start, members)) = unions.remove(&m) {
                        sort_union(&mut ps, start, &members, &|m| self.qualified(m));
                    }
                    if let (Some(u), Some(start)) = (member_of.get(&m), member_start.remove(&m))
                        && let Some((_, members)) = unions.get_mut(u)
                    {
                        members.push((start, ps.len()));
                    }
                }
                WalkEvent::Token(t) => {
                    if Some(t) == stop {
                        break;
                    }
                    if skipping.is_some() {
                        continue;
                    }
                    if let Some(p) = self.piece(t, prev) {
                        ps.push(p);
                        prev = Some(t);
                    }
                }
            }
        }
        ps
    }

    /// A union member's sort key (IMP-10): its qualified name, as
    /// `app.billing.Error`; a type of this module under the module's path;
    /// a prelude type by its bare name.
    fn qualified(&self, member: &[Piece]) -> String {
        let text = join(member);
        if let (Some(q), Some(dot)) = (member.first(), member.get(1))
            && dot.text == "."
            && let Some((path, _)) = self.quals.values().find(|(_, c)| *c == q.text)
        {
            return format!("{path}{}", text.get(q.text.len()..).unwrap_or_default());
        }
        let head: String = text
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if self.local_types.contains_key(&head) {
            return format!("{}.{text}", self.module);
        }
        text
    }

    /// Token `t` as a piece, or `None` for trivia. `prev` is the token
    /// before it, for the gap.
    fn piece(&self, t: u32, prev: Option<u32>) -> Option<Piece> {
        let ast = self.ast;
        let tok = ast.token(t)?;
        if matches!(
            tok.kind,
            TokenKind::Newline | TokenKind::Comment | TokenKind::DocComment
        ) {
            return None;
        }
        let gap = prev
            .and_then(|p| ast.token(p))
            .is_some_and(|p| p.span.end < tok.span.start);
        let mut text = ast
            .src
            .get(tok.span.range())
            .unwrap_or_default()
            .to_string();
        if self.qual_tokens.contains(&t)
            && let Some((_, c)) = self.quals.get(&text)
        {
            text.clone_from(c);
        }
        Some(Piece { text, gap })
    }
}

/// Rewrites the union that starts at `ps[start]` and ends at the end of
/// `ps`, whose members span `members`, with the members sorted by text
/// and joined by ` | `.
fn sort_union(
    ps: &mut Vec<Piece>,
    start: usize,
    members: &[(usize, usize)],
    key: &dyn Fn(&[Piece]) -> String,
) {
    let end = ps.len();
    let mut ms: Vec<Vec<Piece>> = members
        .iter()
        .filter_map(|&(a, b)| ps.get(a..b).map(<[Piece]>::to_vec))
        .collect();
    if ms.len() < 2 || end > ps.len() || start > end {
        return;
    }
    ms.sort_by_cached_key(|m| key(m));
    let lead = ps.get(start).is_some_and(|p| p.gap);
    let mut out: Vec<Piece> = Vec::new();
    for (i, mut m) in ms.into_iter().enumerate() {
        if i > 0 {
            out.push(Piece {
                text: "|".to_string(),
                gap: true,
            });
        }
        if let Some(first) = m.first_mut() {
            first.gap = if i == 0 { lead } else { true };
        }
        out.extend(m);
    }
    ps.splice(start..end, out);
}

/// The pieces as source text.
fn join(ps: &[Piece]) -> String {
    let mut s = String::new();
    for (i, p) in ps.iter().enumerate() {
        if i > 0 && p.gap {
            s.push(' ');
        }
        s.push_str(&p.text);
    }
    s
}

/// Formats one synthetic declaration `src` (completed by `tail`, a
/// placeholder the declaration needs to parse) and removes the
/// placeholder again. `Err` says why it could not: the formatter refused
/// the declaration, or its output does not end with the placeholder.
fn format_decl(src: &str, tail: &str) -> Result<String, String> {
    let with_tail = if tail.is_empty() || src.ends_with(tail) {
        src.to_string()
    } else {
        format!("{src}{tail}")
    };
    let file = format!("module m\n\n{with_tail}\n");
    let body = match fmt::format(&file) {
        Ok(f) => f
            .strip_prefix("module m\n\n")
            .map(|s| s.trim_end().to_string())
            .ok_or_else(|| format!("the formatter moved the module line of `{with_tail}`"))?,
        Err(e) => return Err(format!("the formatter refused `{with_tail}`: {e:?}")),
    };
    let trimmed = tail.trim_start();
    if trimmed.is_empty() {
        return Ok(body);
    }
    if let Some(b) = body.strip_suffix(&format!("\n{trimmed}")) {
        return Ok(b.to_string());
    }
    body.strip_suffix(tail)
        .map(str::to_string)
        .ok_or_else(|| format!("`{body}` does not end with `{tail}`"))
}

fn entry(group: &str, rank: u8, name: &str, text: String) -> Entry {
    Entry {
        group: group.to_string(),
        rank,
        name: name.to_string(),
        text,
    }
}

/// Why a committed interface file fails `agl api --check`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stale {
    /// It differs from what `agl api` would write.
    Changed,
    /// A module has no interface file.
    Missing,
    /// No module is in its directory.
    Orphan,
}

impl Stale {
    pub fn as_str(self) -> &'static str {
        match self {
            Stale::Changed => "stale",
            Stale::Missing => "missing",
            Stale::Orphan => "not a module",
        }
    }
}

/// `agl api --check` (spec section 3): one E0930 for each committed file
/// in `existing` that is stale, missing or not in a module, as one report
/// per such file, by path. The fix of a stale or missing file writes what
/// `agl api` would; a file in no module has none that an edit can express,
/// and its message says that `agl api` removes it.
pub fn check(expected: &[ApiFile], existing: &[ApiFile]) -> Vec<crate::FileReport> {
    let mut out = Vec::new();
    for (path, why) in stale(expected, existing) {
        let old = existing
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.text.clone())
            .unwrap_or_default();
        let new = expected
            .iter()
            .find(|f| f.path == path)
            .map(|f| f.text.as_str());
        let file = SourceFile::new(&path, old.clone());
        let whole = Span::new(0, old.len());
        let d = match (why, new) {
            (Stale::Changed, Some(new)) => {
                let at = first_difference(&old, new);
                Diagnostic::error(
                    "package-interface-stale",
                    at,
                    format!(
                        "`{path}` is stale: it no longer matches the module's public interface"
                    ),
                )
                .with_fix(
                    RUN_API,
                    Applicability::Safe,
                    vec![Edit {
                        span: whole,
                        replace: new.to_string(),
                    }],
                )
            }
            (Stale::Missing, Some(new)) => Diagnostic::error(
                "package-interface-missing",
                whole,
                format!("`{path}` is missing: every module under `src/` has an interface file"),
            )
            .with_fix(
                RUN_API,
                Applicability::Safe,
                vec![Edit {
                    span: whole,
                    replace: new.to_string(),
                }],
            ),
            _ => Diagnostic::error(
                "package-interface-misplaced",
                first_line(&old),
                format!(
                    "`{path}` is not in a module: no `.agl` file is in its directory; run `agl api`, which removes it"
                ),
            ),
        };
        out.push(crate::FileReport {
            file,
            diagnostics: vec![d],
        });
    }
    out
}

/// The title of E0930's fix.
const RUN_API: &str = "run `agl api`";

/// The span of the first line of `old` that differs from `new`.
fn first_difference(old: &str, new: &str) -> Span {
    let mut start = 0usize;
    let mut olds = old.split_inclusive('\n');
    let mut news = new.split_inclusive('\n');
    loop {
        match (olds.next(), news.next()) {
            (Some(a), Some(b)) if a == b => start += a.len(),
            (Some(a), _) => {
                let end = start + a.trim_end_matches('\n').len();
                return span_of(start, end);
            }
            (None, _) => return span_of(start, start),
        }
    }
}

/// The span of the first line of `text`.
fn first_line(text: &str) -> Span {
    span_of(0, text.lines().next().map_or(0, str::len))
}

fn span_of(start: usize, end: usize) -> Span {
    Span::new(start, end)
}

/// The committed files `existing` that do not match `expected`, by path,
/// sorted: a changed file, a missing one, and one left in a directory that
/// holds no module.
pub fn stale(expected: &[ApiFile], existing: &[ApiFile]) -> Vec<(String, Stale)> {
    let mut out = Vec::new();
    for e in expected {
        match existing.iter().find(|f| f.path == e.path) {
            None => out.push((e.path.clone(), Stale::Missing)),
            Some(f) if f.text != e.text => out.push((e.path.clone(), Stale::Changed)),
            Some(_) => {}
        }
    }
    for f in existing {
        if !expected.iter().any(|e| e.path == f.path) {
            out.push((f.path.clone(), Stale::Orphan));
        }
    }
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::format_decl;

    #[test]
    fn format_decl_removes_the_placeholder() {
        assert_eq!(
            format_decl("fn f(a: Int) {}", " {}").as_deref(),
            Ok("fn f(a: Int)")
        );
    }

    /// A declaration the formatter refuses is an error, not text written
    /// as it came (API-D4).
    #[test]
    fn format_decl_reports_a_refused_declaration() {
        let e = format_decl("fn f(", " {}").unwrap_err();
        assert!(e.contains("refused"), "{e}");
    }
}
