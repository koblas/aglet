//! The index `agl query` answers from (DOC-SPEC 14, design 632): every
//! item the package, its dependencies, the prelude and std declare, each
//! use the checker resolved, and each implementation. All of it is read
//! from the checker's own tables: names are never matched by their text.
//! `agl query interval` (design 633) asks the type pass about one place
//! instead: [`interval`]. `agl query copies` (design 1000) asks the lowered
//! program: [`query_copies`].

pub(crate) mod copies;
mod find;
pub(crate) mod interval;

pub use copies::query_copies;
pub use find::Hit;
pub use interval::{Interval, QueryError, interval, parse_place};

use crate::Unit;
use crate::build::Build;
use crate::items::{Item, ItemKind};
use crate::modules::Package;
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::std_sigs::{Owner, StdDeclKind};
use crate::types::{Bound, Def, Env, Facts, Prim, Served, Tri, Ty, subst};
use crate::types::{IfaceMember, Param, Sig};
use crate::{Ask, Report, Want, std_lib};
use agl_syntax::{Child, Keyword, Span, SyntaxKind, TokenKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// What an entry is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Fn,
    Method,
    AssocFn,
    Field,
    Const,
    Type,
    Interface,
}

impl Kind {
    /// The kind as `--json` writes it.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Fn => "fn",
            Kind::Method => "method",
            Kind::AssocFn => "assoc_fn",
            Kind::Field => "field",
            Kind::Const => "const",
            Kind::Type => "type",
            Kind::Interface => "interface",
        }
    }

    /// The kind as a message names it.
    pub fn noun(self) -> &'static str {
        match self {
            Kind::Fn => "function",
            Kind::Method => "method",
            Kind::AssocFn => "associated function",
            Kind::Field => "field",
            Kind::Const => "constant",
            Kind::Type => "type",
            Kind::Interface => "interface",
        }
    }
}

/// Where an entry comes from, in the order owners are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    Prelude,
    Std,
    Package,
    Dep,
}

/// A place in a file of the package or of a dependency (QY-1): a
/// dependency's file is named by its directory relative to the root.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Loc {
    pub path: String,
    pub line: u32,
    pub col: u32,
}

impl std::fmt::Display for Loc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}:{}", self.path, self.line, self.col)
    }
}

/// An index into [`Index::items`].
pub type EntryId = usize;

/// One declared item.
#[derive(Clone, Debug)]
pub struct Entry {
    pub kind: Kind,
    /// The type or interface it is a member of.
    pub owner: Option<EntryId>,
    /// `prelude`, `std.<m>`, or the module's path.
    pub module: String,
    pub name: String,
    /// The name QY-2 matches a suffix of: `app.text.parse`,
    /// `Option.is_some`, `std.fs.File`.
    pub qualified: String,
    /// A type or interface as an owner header writes it (`Option<T>`);
    /// the name for anything else.
    pub head: String,
    /// Its declaration on one line, in the notation of `api.agli`.
    pub text: String,
    /// Its name's place; `None` for a prelude or std item.
    pub loc: Option<Loc>,
    /// Its `///` lines.
    pub doc: Vec<String>,
    pub origin: Origin,
    /// A refinement's base type.
    pub base: Option<EntryId>,
    /// For a function of a built-in implementation: its interface.
    /// `members` lists `impl I` for it, not the function.
    pub via: Option<EntryId>,
}

/// One use of an item, as the checker resolved it.
#[derive(Clone, Debug)]
pub struct Use {
    pub target: EntryId,
    /// The used name's place.
    pub loc: Loc,
    /// The function holding the use (`helper`, `Point.norm`); `None` at
    /// top level.
    pub from: Option<String>,
    /// The use is a call's callee.
    pub call: bool,
}

/// One implementation of an interface by a type.
#[derive(Clone, Debug)]
pub struct ImplRow {
    pub ty: EntryId,
    pub iface: EntryId,
    /// The type whose implementation it is: `ty`, or for a refinement the
    /// level of its base chain that has it (DOC-SPEC 6).
    pub of: EntryId,
    /// The `impl`'s place, or `of`'s for `Data` and `Json`; `None` when
    /// `of` is a prelude or std type.
    pub loc: Option<Loc>,
}

/// What `agl query` answers from.
#[derive(Debug, Default)]
pub struct Index {
    pub items: Vec<Entry>,
    pub uses: Vec<Use>,
    pub impls: Vec<ImplRow>,
    /// How each candidate fits the shape [`query_find`] was given, or why
    /// the shape does not lower; `None` without a shape.
    pub found: Option<Result<Vec<Hit>, String>>,
    /// Each name `find --in` takes, with the module path it stands for:
    /// `prelude`, `std.<m>`, the package's module paths, and each
    /// dependency's handle.
    pub modules: Vec<(String, String)>,
    /// The files left out, each with why: `src/a.agl does not parse`.
    pub skipped: Vec<String>,
}

/// The most closest candidates `find` lists (QY-7).
const MAX_CLOSEST: usize = 10;

/// What `find` answers.
#[derive(Debug, PartialEq, Eq)]
pub struct Answer {
    /// The hits are exact matches, not the closest ones.
    pub exact: bool,
    /// Each hit, with its note, in owner and then declaration order.
    pub hits: Vec<(EntryId, Option<String>)>,
}

/// The longest refinement chain [`Index::levels`] follows.
const MAX_LEVELS: usize = 64;

impl Index {
    /// The entries `name` names (QY-2): the qualified name, or a suffix of
    /// it at a `.`.
    pub fn lookup(&self, name: &str) -> Vec<EntryId> {
        let tail = format!(".{name}");
        (0..self.items.len())
            .filter(|&i| {
                self.items
                    .get(i)
                    .is_some_and(|e| e.qualified == name || e.qualified.ends_with(&tail))
            })
            .collect()
    }

    /// The members of `owner`: fields, methods, then associated
    /// functions, each in declaration order.
    pub fn members_of(&self, owner: EntryId) -> Vec<EntryId> {
        let mut out: Vec<EntryId> = (0..self.items.len())
            .filter(|&i| {
                self.items
                    .get(i)
                    .is_some_and(|e| e.owner == Some(owner) && e.via.is_none())
            })
            .collect();
        out.sort_by_key(|&i| match self.items.get(i).map(|e| e.kind) {
            Some(Kind::Field) => 0,
            Some(Kind::Method) => 1,
            Some(Kind::AssocFn) => 2,
            _ => 3,
        });
        out
    }

    /// `ty`, then each level of its refinement chain (DOC-SPEC 6).
    pub fn levels(&self, ty: EntryId) -> Vec<EntryId> {
        let mut out = vec![ty];
        let mut at = ty;
        while let Some(b) = self.items.get(at).and_then(|e| e.base) {
            if out.contains(&b) || out.len() > MAX_LEVELS {
                break;
            }
            out.push(b);
            at = b;
        }
        out
    }

    /// Where entry `id` is declared, as text: `path:line:col`, or
    /// `prelude` / `std.<m>` (QY-9).
    pub fn place(&self, id: EntryId) -> String {
        match self.items.get(id) {
            Some(Entry { loc: Some(l), .. }) => l.to_string(),
            Some(e) => e.module.clone(),
            None => String::new(),
        }
    }

    /// The header `find` lists entry `id` under: its owner type's, or its
    /// module.
    pub fn owner_head(&self, id: EntryId) -> String {
        let Some(e) = self.items.get(id) else {
            return String::new();
        };
        match e.owner.and_then(|o| self.items.get(o)) {
            Some(o) => o.head.clone(),
            None => e.module.clone(),
        }
    }

    /// The answer to `find` among the candidates of module `within`
    /// (all when `None`): the exact matches, or failing those the closest
    /// by tier (rule 5), at most [`MAX_CLOSEST`]. An error for a module
    /// `--in` does not know, or a shape that does not lower.
    pub fn find_answer(&self, within: Option<&str>) -> Result<Answer, String> {
        let hits = match &self.found {
            Some(Ok(h)) => h,
            Some(Err(m)) => return Err(m.clone()),
            None => return Err("the shape was not checked".to_string()),
        };
        let module = match within {
            Some(m) => match self.modules.iter().find(|(n, _)| n == m) {
                Some((_, path)) => Some(path.as_str()),
                None => return Err(format!("no module `{m}`")),
            },
            None => None,
        };
        let mut kept: Vec<&Hit> = hits
            .iter()
            .filter(|h| {
                module.is_none_or(|m| self.items.get(h.entry).is_some_and(|e| e.module == m))
            })
            .collect();
        let exact = kept.iter().any(|h| h.tier == 0);
        if exact {
            kept.retain(|h| h.tier == 0);
        }
        // The first entry of each module ranks its own functions among
        // the types declared in it.
        let mut first: HashMap<&str, EntryId> = HashMap::new();
        for (i, e) in self.items.iter().enumerate() {
            first.entry(e.module.as_str()).or_insert(i);
        }
        kept.sort_by_key(|h| {
            let e = self.items.get(h.entry);
            let module = e.map_or("", |e| e.module.as_str());
            let group = e
                .and_then(|e| e.owner)
                .or_else(|| first.get(module).copied())
                .unwrap_or_default();
            let origin = e.map_or(Origin::Dep, |e| e.origin);
            let member = e.is_some_and(|e| e.owner.is_some());
            (h.tier, origin, module, group, member, h.entry)
        });
        if !exact {
            kept.truncate(MAX_CLOSEST);
        }
        Ok(Answer {
            exact,
            hits: kept.iter().map(|h| (h.entry, h.note.clone())).collect(),
        })
    }
}

/// The index of the package `b` builds, with its dependencies (design
/// 632). Files that do not decode or parse are left out; diagnostics of
/// the rest do not stop it. `None` when the manifest does not load.
pub fn query_index(b: Build) -> (Report, Option<Index>) {
    let ran = crate::build::run_build(b, Want::Query, Ask::default(), None);
    (ran.report, ran.index)
}

/// The file the `find` shape is lowered in, in the root module. No
/// package file can have its name: `<` is not in a module name, and the
/// index leaves the unit out.
pub(crate) const QUERY_FILE: &str = "src/<query>.agl";

/// [`query_index`], with how each candidate fits `shape` (`agl query
/// find`, design 632) in [`Index::found`]. An error when `shape` is not
/// one.
pub fn query_find(mut b: Build, shape: &str) -> Result<(Report, Option<Index>), String> {
    let mut shape = find::Shape::parse(shape)?;
    let root = b.root_mut();
    let file = find::shape_file(&mut shape, root)?;
    root.files.push((QUERY_FILE.to_string(), file.into_bytes()));
    let mut ran = crate::build::run_build(b, Want::Query, Ask::default(), None);
    ran.report.files.retain(|f| f.file.name() != QUERY_FILE);
    Ok((ran.report, ran.index))
}

/// What the index is built from: the checker's tables after the type
/// pass.
pub(crate) struct Input<'a, 'e> {
    pub(crate) resolved: &'a [Option<Resolved>],
    pub(crate) facts: &'a [Facts],
    pub(crate) env: &'a Env<'e>,
}

/// A type as the index keys it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Prim(&'static str),
    Prelude(&'static str),
    Std(&'static str, &'static str),
    Pkg(usize, String),
}

fn def_key(d: &Def) -> Key {
    match d {
        Def::Prelude(n) => Key::Prelude(n),
        Def::Std(m, n) => Key::Std(m, n),
        Def::Pkg { module, name } => Key::Pkg(*module, name.to_string()),
    }
}

fn key_of(t: &Ty) -> Option<Key> {
    match t {
        Ty::Prim(p) => Some(Key::Prim(p.name())),
        Ty::Named(d, _) => Some(def_key(d)),
        _ => None,
    }
}

fn owner_key(o: Owner) -> Key {
    match o {
        Owner::Prim(p) => Key::Prim(p.name()),
        Owner::Prelude(n) => Key::Prelude(n),
        Owner::Std(m, n) => Key::Std(m, n),
    }
}

/// A prelude type's key by its name.
fn prelude_key(n: &'static str) -> Key {
    match Prim::from_name(n) {
        Some(p) => Key::Prim(p.name()),
        None => Key::Prelude(n),
    }
}

/// The prelude interfaces a built-in implementation may give a prelude
/// or std type, in the order rows list them; `Data` and `Json` last.
const BUILT_IN: &[&str] = &["Ord", "Show", "Add", "Sub", "Mul"];

struct Builder<'a, 'e> {
    cx: &'a Input<'a, 'e>,
    idx: Index,
    types: HashMap<Key, EntryId>,
    /// Each package declaration's entry, by unit and node.
    nodes: HashMap<(usize, u32), EntryId>,
    /// Each package type's declaration: its module, unit and node.
    decls: HashMap<EntryId, (usize, usize, u32)>,
    /// Each std member, module function and constant, by owner (a type's
    /// or a module's name) and name, as `StdFact` names them.
    std: HashMap<(&'static str, String), EntryId>,
    /// Each unit's functions, with the name a use inside one reports.
    fns: Vec<Vec<(Span, String)>>,
    /// The signature of each function, method and associated function
    /// `find` may list.
    sigs: Vec<(EntryId, Sig)>,
    /// Each member by its owner and name; the first declared wins.
    by_member: HashMap<(EntryId, String), EntryId>,
    /// The key of each type and interface entry.
    keys: HashMap<EntryId, Key>,
    /// The interfaces each item of a type serves (DOC-SPEC 6), by its unit
    /// and node.
    serves: HashMap<(usize, u32), Vec<EntryId>>,
    /// Each module's name as a query writes it: its path, with a
    /// dependency's package name replaced by the root's handle for it.
    module_names: Vec<String>,
}

/// Builds the index.
pub(crate) fn build(cx: &Input<'_, '_>) -> Index {
    let env = cx.env;
    let mut b = Builder {
        cx,
        idx: Index::default(),
        types: HashMap::new(),
        nodes: HashMap::new(),
        decls: HashMap::new(),
        std: HashMap::new(),
        fns: vec![Vec::new(); env.units.len()],
        sigs: Vec::new(),
        by_member: HashMap::new(),
        keys: HashMap::new(),
        serves: HashMap::new(),
        module_names: module_names(env.pkg),
    };
    b.std_items();
    b.package_items();
    b.bases();
    b.impls();
    b.uses();
    b.modules();
    let env = cx.env;
    let shape = env
        .units
        .iter()
        .position(|u| u.package == 0 && u.file.name() == QUERY_FILE);
    b.idx.found = shape.and_then(|unit| find::classify(env, unit, &b.sigs));
    b.idx
}

impl Builder<'_, '_> {
    fn push(&mut self, e: Entry) -> EntryId {
        let id = self.idx.items.len();
        if let Some(o) = e.owner {
            self.by_member.entry((o, e.name.clone())).or_insert(id);
        }
        self.idx.items.push(e);
        id
    }

    /// Records `id` as the entry of type or interface `key`.
    fn key_type(&mut self, key: Key, id: EntryId) {
        self.keys.insert(id, key.clone());
        self.types.insert(key, id);
    }

    fn std_entry(kind: Kind, owner: Option<EntryId>, module: &str, name: &str) -> Entry {
        Entry {
            kind,
            owner,
            module: module.to_string(),
            name: name.to_string(),
            qualified: name.to_string(),
            head: name.to_string(),
            text: String::new(),
            loc: None,
            doc: Vec::new(),
            origin: if module == "prelude" {
                Origin::Prelude
            } else {
                Origin::Std
            },
            base: None,
            via: None,
        }
    }

    /// The entry of std or prelude type `key`, made when it has none.
    fn std_type(&mut self, key: Key, kind: Kind, head: &str) -> EntryId {
        if let Some(&id) = self.types.get(&key) {
            return id;
        }
        let (module, name, qualified) = match &key {
            Key::Prim(n) | Key::Prelude(n) => ("prelude".to_string(), *n, (*n).to_string()),
            Key::Std(m, n) => (format!("std.{m}"), *n, format!("std.{m}.{n}")),
            Key::Pkg(..) => (String::new(), "", String::new()),
        };
        let mut e = Self::std_entry(kind, None, &module, name);
        e.qualified = qualified;
        e.head = head.to_string();
        e.text = format!(
            "{} {head}",
            if kind == Kind::Interface {
                "interface"
            } else {
                "type"
            }
        );
        let id = self.push(e);
        self.key_type(key, id);
        id
    }

    /// The prelude's and std's items, from the embedded files.
    fn std_items(&mut self) {
        let std = &self.cx.env.std;
        for d in &std.decls {
            let file = d
                .module
                .map_or("prelude".to_string(), |m| format!("std.{m}"));
            match (d.kind, d.owner) {
                (StdDeclKind::Head, Some(o)) => {
                    self.std_type(owner_key(o), Kind::Type, &d.name);
                }
                (StdDeclKind::Type | StdDeclKind::Interface, Some(o)) => {
                    let kind = if d.kind == StdDeclKind::Type {
                        Kind::Type
                    } else {
                        Kind::Interface
                    };
                    let id = self.std_type(owner_key(o), kind, &d.name);
                    if let Some(e) = self.idx.items.get_mut(id) {
                        e.kind = kind;
                        e.text.clone_from(&d.text);
                    }
                }
                (StdDeclKind::Method | StdDeclKind::AssocFn, Some(o)) => {
                    let owner = self.std_type(owner_key(o), Kind::Type, o.name());
                    let Some(oe) = self.idx.items.get(owner) else {
                        continue;
                    };
                    let kind = if d.kind == StdDeclKind::Method {
                        Kind::Method
                    } else {
                        Kind::AssocFn
                    };
                    let mut e = Self::std_entry(kind, Some(owner), &oe.module, &d.name);
                    e.qualified = format!("{}.{}", oe.qualified, d.name);
                    e.text.clone_from(&d.text);
                    let id = self.push(e);
                    self.std.insert((o.name(), d.name.clone()), id);
                    if let Some(sig) = std.member(&o.ty(), &d.name) {
                        self.sigs.push((id, Sig::clone(sig)));
                    }
                }
                (StdDeclKind::Function | StdDeclKind::Constant, _) => {
                    let Some(m) = d.module else { continue };
                    let kind = if d.kind == StdDeclKind::Function {
                        Kind::Fn
                    } else {
                        Kind::Const
                    };
                    let mut e = Self::std_entry(kind, None, &file, &d.name);
                    e.qualified = format!("{file}.{}", d.name);
                    e.text.clone_from(&d.text);
                    let id = self.push(e);
                    self.std.insert((m, d.name.clone()), id);
                    if let Some(sig) = std.function(m, &d.name) {
                        self.sigs.push((id, Sig::clone(sig)));
                    }
                }
                _ => {}
            }
        }
        for &n in std_lib::PRELUDE_INTERFACES {
            let owner = self.std_type(Key::Prelude(n), Kind::Interface, n);
            // Their methods, so a call through a bound has a target.
            let iface = Def::Prelude(n);
            for m in self.cx.env.iface_fn_names(&iface) {
                let IfaceMember::Fn(sig) = self.cx.env.iface_member(&iface, &m) else {
                    continue;
                };
                let mut e = Self::std_entry(Kind::Method, Some(owner), "prelude", &m);
                e.qualified = format!("{n}.{m}");
                e.text = self.sig_line(&m, &sig);
                self.push(e);
            }
        }
        // `PRELUDE_TYPES` names the interfaces too, which have theirs.
        for &n in std_lib::PRELUDE_TYPES
            .iter()
            .chain(std_lib::PRELUDE_REFINEMENTS)
        {
            self.std_type(prelude_key(n), Kind::Type, n);
        }
    }

    /// Function `name` with signature `sig` on one line, as `api.agli`
    /// writes it.
    fn sig_line(&self, name: &str, sig: &Sig) -> String {
        let show = |t: &Ty| self.cx.env.show_ty(0, t);
        let receiver = sig
            .receiver
            .iter()
            .map(|(mode, _)| format!("{}self", mode.marker()));
        let params = sig
            .params
            .iter()
            .map(|p| format!("{}{}: {}", p.mode.marker(), p.name, show(&p.ty)));
        let all: Vec<String> = receiver.chain(params).collect();
        let result = match &sig.result {
            Ty::Unit => String::new(),
            t => format!(" -> {}", show(t)),
        };
        format!("fn {name}({}){result}", all.join(", "))
    }

    /// The package's and each dependency's items; a dependency gives its
    /// `pub` ones only.
    fn package_items(&mut self) {
        let env = self.cx.env;
        for (i, u) in env.units.iter().enumerate() {
            let Some(ast) = own_ast(u) else {
                continue;
            };
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for item in ast.nodes(root) {
                self.item(u, i, ast, item);
            }
        }
        // Members, once every type has its entry.
        for (i, u) in env.units.iter().enumerate() {
            let Some(ast) = own_ast(u) else {
                continue;
            };
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for item in ast.nodes(root) {
                if ast.kind(item) == Some(SyntaxKind::FnDecl) && ast.owner(item).is_some() {
                    self.member_fn(u, i, ast, item);
                }
            }
        }
        for e in &env.impls {
            let iface = e.iface.as_ref().and_then(|d| self.types.get(&def_key(d)));
            let Some(&iface) = iface.filter(|_| !e.inert_op && e.over_base.is_none()) else {
                continue;
            };
            for it in env.items_of(e) {
                let of = self.serves.entry((it.unit, it.node)).or_default();
                if !of.contains(&iface) {
                    of.push(iface);
                }
            }
        }
        for fs in &mut self.fns {
            fs.sort_by_key(|(s, _)| s.start);
        }
    }

    /// The module's index and name, and the entry's origin, of unit `u`.
    fn module(&self, u: &Unit, i: usize) -> Option<(usize, String, Origin)> {
        let pkg = self.cx.env.pkg;
        let m = pkg.module_of.get(i).copied()?;
        let path = self.module_names.get(m)?.clone();
        let origin = if u.package == 0 {
            Origin::Package
        } else {
            Origin::Dep
        };
        Some((m, path, origin))
    }

    /// A package entry declared by `node` in unit `i`, named by token
    /// `name`.
    // reason: each argument is one field of the entry, named at the call.
    #[allow(clippy::too_many_arguments)]
    fn pkg_entry(
        &mut self,
        u: &Unit,
        i: usize,
        ast: Ast<'_>,
        node: u32,
        kind: Kind,
        owner: Option<EntryId>,
        name: u32,
        text: String,
    ) -> Option<EntryId> {
        let (_, module, origin) = self.module(u, i)?;
        let n = ast.text(name).to_string();
        let qualified = match owner.and_then(|o| self.idx.items.get(o)) {
            Some(o) => format!("{}.{n}", o.qualified),
            None => format!("{module}.{n}"),
        };
        let id = self.push(Entry {
            kind,
            owner,
            module,
            name: n.clone(),
            qualified,
            head: n,
            text,
            loc: Some(loc(self.cx.env.pkg, u, ast.token_span(name).start)),
            doc: docs(ast, node),
            origin,
            base: None,
            via: None,
        });
        self.nodes.insert((i, node), id);
        Some(id)
    }

    /// A top-level declaration.
    fn item(&mut self, u: &Unit, i: usize, ast: Ast<'_>, item: u32) {
        let public = ast.has_keyword(item, Keyword::Pub);
        let hidden = u.package != 0 && !public;
        if ast.owner(item).is_some() {
            return;
        }
        match ast.kind(item) {
            Some(SyntaxKind::FnDecl) => {
                if let Some(name) = ast.lower(item) {
                    if let Some(f) = self.fns.get_mut(i) {
                        f.push((ast.span(item), ast.text(name).to_string()));
                    }
                    if !hidden {
                        let text = sig_text(ast, item);
                        if let Some(id) =
                            self.pkg_entry(u, i, ast, item, Kind::Fn, None, name, text)
                        {
                            self.sigs.push((id, self.cx.env.sig(i, item, None)));
                        }
                    }
                }
            }
            Some(SyntaxKind::ConstDecl) if !hidden => {
                if let Some(name) = ast.lower(item) {
                    let line = ast.one_line(ast.span(item));
                    let text = line.split(" = ").next().unwrap_or_default().to_string();
                    self.pkg_entry(u, i, ast, item, Kind::Const, None, name, text);
                }
            }
            Some(SyntaxKind::TypeDecl) if !hidden => {
                let Some(name) = ast.upper(item) else {
                    return;
                };
                let text = ast.one_line(ast.span(item));
                let Some(id) = self.pkg_entry(u, i, ast, item, Kind::Type, None, name, text) else {
                    return;
                };
                self.declared_type(i, ast, item, id);
                for body in ast.nodes(item) {
                    if ast.kind(body) != Some(SyntaxKind::RecordDef) {
                        continue;
                    }
                    for f in ast.nodes(body) {
                        if ast.kind(f) != Some(SyntaxKind::Field) {
                            continue;
                        }
                        if let Some(fname) = ast.lower(f) {
                            let text = ast.one_line(ast.span(f));
                            self.pkg_entry(u, i, ast, f, Kind::Field, Some(id), fname, text);
                        }
                    }
                }
            }
            Some(SyntaxKind::InterfaceDecl) if !hidden => {
                let Some(name) = ast.upper(item) else {
                    return;
                };
                let line = ast.one_line(ast.span(item));
                let text = line.split(" {").next().unwrap_or_default().to_string();
                let Some(id) = self.pkg_entry(u, i, ast, item, Kind::Interface, None, name, text)
                else {
                    return;
                };
                self.declared_type(i, ast, item, id);
                for f in ast.nodes(item) {
                    if ast.kind(f) != Some(SyntaxKind::FnSig) {
                        continue;
                    }
                    if let Some(fname) = ast.lower(f) {
                        let text = ast.one_line(ast.span(f));
                        self.pkg_entry(u, i, ast, f, Kind::Method, Some(id), fname, text);
                    }
                }
            }
            _ => {}
        }
    }

    /// Keys type or interface entry `id`, declared by `item`, and gives
    /// it its head.
    fn declared_type(&mut self, i: usize, ast: Ast<'_>, item: u32, id: EntryId) {
        let Some(m) = self.cx.env.pkg.module_of.get(i).copied() else {
            return;
        };
        let Some(e) = self.idx.items.get_mut(id) else {
            return;
        };
        if let Some(tp) = ast.node_of(item, SyntaxKind::TypeParams) {
            e.head = format!("{}{}", e.name, ast.one_line(ast.span(tp)));
        }
        let key = Key::Pkg(m, e.name.clone());
        self.key_type(key, id);
        self.decls.insert(id, (m, i, item));
    }

    /// A function that names its type: a member of that type, and a
    /// function uses inside it report.
    fn member_fn(&mut self, u: &Unit, i: usize, ast: Ast<'_>, f: u32) {
        let (Some(name), Some(ty_name)) = (ast.lower(f), ast.owner_name(f)) else {
            return;
        };
        let n = ast.text(name);
        if let Some(fs) = self.fns.get_mut(i) {
            fs.push((ast.span(f), format!("{ty_name}.{n}")));
        }
        if u.package != 0 && !ast.has_keyword(f, Keyword::Pub) {
            return;
        }
        let env = self.cx.env;
        let module = env.pkg.module_of.get(i);
        let owner = module.and_then(|&m| self.types.get(&Key::Pkg(m, ty_name.to_string())));
        let Some(&owner) = owner else {
            return;
        };
        let kind = if crate::relied::takes_self(&ast, f) {
            Kind::Method
        } else {
            Kind::AssocFn
        };
        let text = member_text(ast, f, header_end(ast, f));
        let text = text.strip_prefix("pub ").unwrap_or(&text).to_string();
        if let Some(id) = self.pkg_entry(u, i, ast, f, kind, Some(owner), name, text) {
            self.sigs
                .push((id, env.sig(i, f, env.item_scope(i, f).as_ref())));
        }
    }

    /// The names `find --in` takes.
    fn modules(&mut self) {
        let mut out = vec![("prelude".to_string(), "prelude".to_string())];
        for m in std_lib::MODULES {
            let path = format!("std.{}", m.name);
            out.push((path.clone(), path));
        }
        let mut own: Vec<&String> = self.module_names.iter().collect();
        own.sort();
        own.dedup();
        out.extend(own.into_iter().map(|n| (n.clone(), n.clone())));
        self.idx.modules = out;
    }

    /// The type entry `id` stands for, with its own parameters.
    fn ty_of(&self, id: EntryId) -> Option<Ty> {
        if let Some(&(m, unit, node)) = self.decls.get(&id) {
            return Some(self.cx.env.decl_type(m, unit, node).0);
        }
        match self.keys.get(&id)? {
            Key::Prim(n) => Prim::from_name(n).map(Ty::Prim),
            Key::Prelude(n) => Some(Ty::prelude(n, Vec::new())),
            Key::Std(m, n) => Some(Ty::Named(Def::Std(m, n), Vec::new())),
            Key::Pkg(..) => None,
        }
    }

    /// Each refinement's base.
    fn bases(&mut self) {
        let ids: Vec<EntryId> = self.types.values().copied().collect();
        for id in ids {
            let base = self
                .ty_of(id)
                .and_then(|t| self.cx.env.refinement_base(&t))
                .and_then(|b| key_of(&b))
                .and_then(|k| self.types.get(&k).copied());
            if let Some(e) = self.idx.items.get_mut(id) {
                e.base = base.filter(|b| *b != id);
            }
        }
    }

    /// The member `name` of interface or type `owner`.
    fn member(&self, owner: EntryId, name: &str) -> Option<EntryId> {
        self.by_member.get(&(owner, name.to_string())).copied()
    }

    /// The entries a package item names: its own, and the function of each
    /// interface it serves (QD-6).
    fn item_targets(&self, it: &Item) -> Vec<EntryId> {
        let key = (it.unit, it.node);
        let mut out: Vec<EntryId> = self.nodes.get(&key).copied().into_iter().collect();
        let name = (self.cx.env.units.get(it.unit))
            .and_then(Unit::ast)
            .and_then(|ast| Some(ast.text(ast.lower(it.node)?).to_string()));
        if let Some(name) = name {
            let ifaces = self.serves.get(&key).into_iter().flatten();
            out.extend(ifaces.filter_map(|&i| self.member(i, &name)));
        }
        out
    }

    /// The entries making a value of interface type `made` from a value of
    /// type `of` names: each function of the interface, and the type's own
    /// that serves it, as a call on it would (decisions IF-7, QD-6).
    fn made_targets(&self, made: &Ty, of: &Ty) -> Vec<EntryId> {
        let Ty::Named(def, _) = made else {
            return Vec::new();
        };
        let Some(&iface) = self.types.get(&def_key(def)) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for name in self.cx.env.iface_fn_names(def) {
            out.extend(self.member(iface, &name));
            if let Some(Served::Own(it, _)) = self.cx.env.served(of, def, &name) {
                out.extend(self.nodes.get(&(it.unit, it.node)));
            }
        }
        out
    }

    /// Each use in the package's own files.
    fn uses(&mut self) {
        let env = self.cx.env;
        let mut seen: HashSet<(EntryId, u32, usize)> = HashSet::new();
        for (i, u) in env.units.iter().enumerate() {
            let (Some(ast), 0) = (own_ast(u), u.package) else {
                continue;
            };
            let callees = callees(ast);
            let mut found: Vec<(EntryId, u32)> = Vec::new();
            if let Some(Some(res)) = self.cx.resolved.get(i) {
                for f in &res.fn_uses {
                    if let Some(&id) = self.nodes.get(&(f.unit, f.node)) {
                        found.push((id, f.span.start));
                    }
                }
            }
            if let Some(facts) = self.cx.facts.get(i) {
                for (&n, it) in &facts.items {
                    let top_fn = it.owner == it.node && it.kind == ItemKind::Fn;
                    if top_fn || it.kind == ItemKind::Foreign {
                        continue;
                    }
                    if let Some(at) = name_at(ast, n) {
                        found.extend(self.item_targets(it).into_iter().map(|id| (id, at)));
                    }
                }
                for (&n, s) in &facts.std {
                    if let (Some(&id), Some(at)) =
                        (self.std.get(&(s.owner, s.name.clone())), name_at(ast, n))
                    {
                        found.push((id, at));
                    }
                }
                for (&n, (made, of)) in &facts.iface_makes {
                    if let Some(at) = name_at(ast, n) {
                        let ids = self.made_targets(made, of);
                        found.extend(ids.into_iter().map(|id| (id, at)));
                    }
                }
                for (&n, d) in &facts.dispatch {
                    let Some(at) = name_at(ast, n) else {
                        continue;
                    };
                    let iface = self.types.get(&def_key(&d.iface)).copied();
                    if let Some(id) = iface.and_then(|o| self.member(o, &d.member)) {
                        found.push((id, at));
                    }
                    // On a known type, the implementation's own entry too.
                    let own = key_of(&d.self_ty)
                        .and_then(|k| self.types.get(&k))
                        .and_then(|&t| self.member(t, &d.member))
                        .filter(|&m| {
                            iface.is_some() && self.idx.items.get(m).is_some_and(|e| e.via == iface)
                        });
                    if let Some(id) = own {
                        found.push((id, at));
                    }
                }
            }
            let fns = self.fns.get(i).map_or(&[][..], Vec::as_slice);
            for (id, at) in found {
                if !seen.insert((id, at, i)) {
                    continue;
                }
                // The innermost function starting at or before `at`.
                let k = fns.partition_point(|(s, _)| s.start <= at);
                let from = k
                    .checked_sub(1)
                    .and_then(|k| fns.get(k))
                    .filter(|(s, _)| at < s.end)
                    .map(|(_, n)| n.clone());
                self.idx.uses.push(Use {
                    target: id,
                    loc: loc(env.pkg, u, at),
                    from,
                    call: callees.contains(&at),
                });
            }
        }
    }

    /// Each type's implementations, types in owner order (QD-4): its own
    /// ([`Builder::own_rows`]), then each one a level of its base chain has
    /// and it lacks, since a refinement is judged by its base (DOC-SPEC 6).
    fn impls(&mut self) {
        let env = self.cx.env;
        let mut by_key: HashMap<Key, Vec<usize>> = HashMap::new();
        for (k, e) in env.impls.iter().enumerate() {
            if e.inert_op || e.over_base.is_some() {
                continue;
            }
            if let Some(key) = key_of(&e.target) {
                by_key.entry(key).or_default().push(k);
            }
        }
        let mut types: Vec<EntryId> = self
            .keys
            .keys()
            .copied()
            .filter(|&id| self.idx.items.get(id).is_some_and(|e| e.kind == Kind::Type))
            .collect();
        types.sort_unstable();
        let mut own: HashMap<EntryId, Vec<ImplRow>> = HashMap::new();
        for &id in &types {
            let at = self.keys.get(&id).and_then(|k| by_key.get(k));
            let rows = self.own_rows(id, at.map_or(&[][..], Vec::as_slice));
            own.insert(id, rows);
        }
        types.sort_by_cached_key(|&id| {
            let e = self.idx.items.get(id);
            (e.map(|e| e.origin), e.map(|e| e.module.clone()), id)
        });
        let mut rows = Vec::new();
        for id in types {
            let mut mine: Vec<ImplRow> = Vec::new();
            for level in self.idx.levels(id) {
                for r in own.get(&level).into_iter().flatten() {
                    if !mine.iter().any(|m| m.iface == r.iface) {
                        mine.push(ImplRow {
                            ty: id,
                            ..r.clone()
                        });
                    }
                }
            }
            rows.extend(mine);
        }
        self.idx.impls = rows;
    }

    /// Type `id`'s own implementations: the `impl`s `at` indexes into
    /// `Env::impls`, then for a prelude or std type the built-in ones,
    /// then `Data` and `Json` where the checker's judgment holds. Each
    /// built-in implementation's functions become the type's entries.
    fn own_rows(&mut self, id: EntryId, at: &[usize]) -> Vec<ImplRow> {
        let env = self.cx.env;
        let mut rows = Vec::new();
        let row = |iface: EntryId, loc: Option<Loc>| ImplRow {
            ty: id,
            iface,
            of: id,
            loc,
        };
        for e in at.iter().filter_map(|&k| env.impls.get(k)) {
            let iface = e.iface.as_ref().and_then(|d| self.types.get(&def_key(d)));
            let place = env
                .units
                .get(e.unit)
                .and_then(|u| Some((u, u.ast()?)))
                .map(|(u, ast)| loc(env.pkg, u, first_token(ast, e.node)));
            if let Some(&iface) = iface {
                rows.push(row(iface, place));
            }
        }
        let Some(ty) = self.ty_of(id) else {
            return rows;
        };
        let mut judged: Vec<&'static str> = Vec::new();
        let home = self.decls.get(&id).map(|&(m, _, _)| m);
        let decl_loc = self.decls.get(&id).and_then(|&(_, unit, node)| {
            let u = env.units.get(unit)?;
            Some(loc(env.pkg, u, first_token(u.ast()?, node)))
        });
        // Generic types get no built-in rows yet (#648).
        let generic = self.idx.items.get(id).is_some_and(|e| e.head.contains('<'));
        if home.is_none() && !generic {
            for &i in BUILT_IN {
                if env.implements(&ty, &Bound::bare(Def::Prelude(i))) == Tri::Yes {
                    judged.push(i);
                    self.built_in_fns(id, &ty, i);
                }
            }
            for &(m, n) in std_lib::STD_INTERFACES {
                let yes = env.implements(&ty, &Bound::bare(Def::Std(m, n))) == Tri::Yes;
                if let (true, Some(&iface)) = (yes, self.types.get(&Key::Std(m, n))) {
                    rows.push(row(iface, None));
                }
            }
        }
        if home.is_some() || !generic {
            if env.is_data(&ty) == Tri::Yes {
                judged.push("Data");
            }
            if env.is_json(&ty, home) == Tri::Yes {
                judged.push("Json");
            }
        }
        for i in judged {
            if let Some(&iface) = self.types.get(&Key::Prelude(i)) {
                rows.push(row(iface, decl_loc.clone()));
            }
        }
        rows
    }

    /// The functions of prelude or std type `id`'s (`ty`'s) built-in
    /// implementation of `iface`, as entries of the type with `Self` put
    /// in, each a `find` candidate. A name the type already has is its own.
    fn built_in_fns(&mut self, id: EntryId, ty: &Ty, iface: &'static str) {
        let env = self.cx.env;
        let def = Def::Prelude(iface);
        let Some(&via) = self.types.get(&Key::Prelude(iface)) else {
            return;
        };
        let Some(owner) = self.idx.items.get(id) else {
            return;
        };
        let (module, qualified) = (owner.module.clone(), owner.qualified.clone());
        for m in env.iface_fn_names(&def) {
            if self.member(id, &m).is_some() {
                continue;
            }
            let IfaceMember::Fn(sig) = env.iface_member(&def, &m) else {
                continue;
            };
            let Some(me) = sig.tparams.last().cloned() else {
                continue;
            };
            let put = |t: &Ty| subst(t, &|p| (*p == me).then(|| ty.clone()), 0);
            let sig = Sig {
                params: sig
                    .params
                    .iter()
                    .map(|p| Param {
                        ty: put(&p.ty),
                        ..p.clone()
                    })
                    .collect(),
                result: put(&sig.result),
                tparams: sig.tparams.iter().filter(|p| **p != me).cloned().collect(),
                receiver: sig.receiver.as_ref().map(|(mode, t)| (*mode, put(t))),
            };
            let mut e = Self::std_entry(Kind::Method, Some(id), &module, &m);
            e.qualified = format!("{qualified}.{m}");
            e.text = self.sig_line(&m, &sig);
            e.via = Some(via);
            let entry = self.push(e);
            self.sigs.push((entry, sig));
        }
    }
}

/// Each module's name as a query writes it: its path, with a
/// dependency's package name replaced by the root's handle for it (a
/// dependency only another one reaches keeps its name).
fn module_names(pkg: &Package) -> Vec<String> {
    let handle = |p: usize| {
        let root = pkg.members.first()?;
        let mut hs: Vec<&String> = root
            .handles
            .iter()
            .filter(|(_, t)| **t == Some(p))
            .map(|(h, _)| h)
            .collect();
        hs.sort();
        hs.first().map(|h| (*h).clone())
    };
    pkg.modules
        .iter()
        .map(|m| {
            let Some(member) = pkg.members.get(m.package).filter(|_| m.package != 0) else {
                return m.path.clone();
            };
            match (handle(m.package), m.path.strip_prefix(member.name.as_str())) {
                (Some(h), Some(rest)) => format!("{h}{rest}"),
                _ => m.path.clone(),
            }
        })
        .collect()
}

/// The tree of unit `u` when it is a file of the program: not a doc
/// example's, nor the `find` shape's.
fn own_ast(u: &Unit) -> Option<Ast<'_>> {
    let shape = u.package == 0 && u.file.name() == QUERY_FILE;
    u.ast().filter(|_| u.synthetic.is_none() && !shape)
}

/// The place of byte `offset` of unit `u`'s file.
fn loc(pkg: &Package, u: &Unit, offset: u32) -> Loc {
    let lc = u.file.line_col(offset);
    let path = match pkg.members.get(u.package) {
        Some(m) if u.package != 0 => format!("{}/{}", m.dir, u.file.name()),
        _ => u.file.name().to_string(),
    };
    Loc {
        path,
        line: lc.line,
        col: lc.col,
    }
}

/// The start of node `n`'s first token that is not a comment or a line
/// end.
fn first_token(ast: Ast<'_>, n: u32) -> u32 {
    for c in ast.children(n) {
        match c {
            Child::Token(t) => match ast.token(*t).map(|k| k.kind) {
                Some(TokenKind::DocComment | TokenKind::Comment | TokenKind::Newline) => {}
                _ => return ast.token_span(*t).start,
            },
            Child::Node(m) => return ast.span(*m).start,
        }
    }
    ast.span(n).start
}

/// The `///` lines that lead declaration `n`.
fn docs(ast: Ast<'_>, n: u32) -> Vec<String> {
    let mut out = Vec::new();
    for c in ast.children(n) {
        let Child::Token(t) = c else {
            break;
        };
        match ast.token(*t).map(|k| k.kind) {
            Some(TokenKind::DocComment) => out.push(ast.text(*t).trim_end().to_string()),
            Some(TokenKind::Newline | TokenKind::Comment) => {}
            _ => break,
        }
    }
    out
}

/// A function's header on one line, without its body.
fn sig_text(ast: Ast<'_>, n: u32) -> String {
    let start = ast.span(n).start;
    let end = header_end(ast, n);
    tight(&ast.one_line(Span { start, end }))
}

/// Where function `n`'s header ends: at its body, when it has one.
fn header_end(ast: Ast<'_>, n: u32) -> u32 {
    ast.node_of(n, SyntaxKind::Block)
        .map_or(ast.span(n).end, |b| ast.span(b).start)
}

/// A header written over several lines, on one.
fn tight(text: &str) -> String {
    text.replace("( ", "(")
        .replace(", )", ")")
        .replace(" )", ")")
}

/// Member `n` up to `end` on one line, listed under its type (DOC-SPEC 13):
/// a method as `fn name(self)`, an associated function as `Type.name()`. An
/// item with no owner is as written.
pub(crate) fn member_text(ast: Ast<'_>, n: u32, end: u32) -> String {
    let start = ast.span(n).start;
    let (Some(owner), Some(name)) = (ast.owner(n), ast.lower(n)) else {
        return tight(&ast.one_line(Span { start, end }));
    };
    let before = ast.one_line(Span {
        start,
        end: ast.span(owner).start,
    });
    let after = tight(&ast.one_line(Span {
        start: ast.token_span(name).start,
        end,
    }));
    if crate::relied::takes_self(&ast, n) {
        return format!("{} {after}", before.trim_end());
    }
    let ty = ast.owner_name(n).unwrap_or_default();
    let before = before.trim_end();
    match before.strip_suffix("fn").unwrap_or(before) {
        "" => format!("{ty}.{after}"),
        attrs => format!("{} {ty}.{after}", attrs.trim_end()),
    }
}

/// The start of the name a use node names ([`named`]).
fn name_at(ast: Ast<'_>, n: u32) -> Option<u32> {
    named(ast, n).map(|(_, t)| ast.token_span(t).start)
}

/// The `NameExpr` or `FieldExpr` that use node `n` is or wraps, and the
/// token that names the item: its name, or its member.
pub(crate) fn named(ast: Ast<'_>, n: u32) -> Option<(u32, u32)> {
    let mut at = n;
    for _ in 0..8 {
        match ast.kind(at) {
            Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr) => {
                let t = ast
                    .tokens(at)
                    .filter(|&t| {
                        matches!(
                            ast.token(t).map(|k| k.kind),
                            Some(TokenKind::Lower | TokenKind::Upper)
                        )
                    })
                    .last()?;
                return Some((at, t));
            }
            _ => at = ast.nodes(at).next()?,
        }
    }
    None
}

/// The start of each call's callee name in the file.
fn callees(ast: Ast<'_>) -> HashSet<u32> {
    let mut out = HashSet::new();
    let Some(root) = ast.tree().root() else {
        return out;
    };
    for ev in ast.tree().preorder_from(root) {
        if let WalkEvent::Enter(n) = ev
            && ast.kind(n) == Some(SyntaxKind::CallExpr)
            && let Some(at) = ast.nodes(n).next().and_then(|c| name_at(ast, c))
        {
            out.insert(at);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PackageSource;
    use std::collections::HashMap;

    fn index(src: &str) -> Index {
        let ran = crate::run_program(
            PackageSource {
                manifest: b"[package]\nname = \"app\"\n".to_vec(),
                files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
            },
            HashMap::new(),
            Vec::new(),
            Want::Query,
            crate::Ask::default(),
            Some(Vec::new()),
            None,
        );
        ran.index.expect("the manifest loads")
    }

    fn names(idx: &Index, ids: &[EntryId]) -> Vec<String> {
        ids.iter()
            .map(|&i| idx.items[i].qualified.clone())
            .collect()
    }

    /// QY-2: a suffix matches only at a `.`; `tally` is not `retally`.
    #[test]
    fn a_name_matches_a_suffix_at_a_dot() {
        let idx = index("module app\n\nfn tally() -> Int { 1 }\n\nfn retally() -> Int { 2 }\n");
        assert_eq!(names(&idx, &idx.lookup("tally")), ["app.tally"]);
        assert_eq!(names(&idx, &idx.lookup("app.retally")), ["app.retally"]);
        assert!(idx.lookup("ally").is_empty());
    }

    /// The fastest of two runs of `want` over `n` types, impls and
    /// functions in one file.
    fn fastest(n: usize, want: Want) -> std::time::Duration {
        let one = |i: usize| {
            format!(
                "type R{i} = {{ x: Int, y: Int }}\n\npub fn R{i}.s(self) -> Int {{ \
                 self.x + self.y }}\n\nfn f{i}(a: Int) -> Int {{\n  let s = \
                 a.min(3).max(4).abs()\n  f0(s) + s\n}}\n\n"
            )
        };
        let src = format!("module app\n\n{}", (0..n).map(one).collect::<String>());
        (0..2)
            .map(|_| {
                let pkg = PackageSource {
                    manifest: b"[package]\nname = \"app\"\n".to_vec(),
                    files: vec![("src/main.agl".to_string(), src.clone().into_bytes())],
                };
                let start = std::time::Instant::now();
                let _ = crate::run_program(
                    pkg,
                    HashMap::new(),
                    Vec::new(),
                    want,
                    crate::Ask::default(),
                    Some(Vec::new()),
                    None,
                );
                start.elapsed()
            })
            .min()
            .unwrap_or_default()
    }

    /// Building the index costs about as much as the check it runs on:
    /// no lookup in it walks every entry or every token per item.
    #[test]
    fn the_index_builds_in_about_the_time_of_a_check() {
        let check = fastest(2400, Want::Check);
        let query = fastest(2400, Want::Query);
        let ratio = query.as_secs_f64() / check.as_secs_f64().max(1e-6);
        assert!(
            ratio < 2.5,
            "the query took {ratio:.1}x the check ({check:?} -> {query:?})"
        );
    }

    /// A header written over several lines is listed on one.
    #[test]
    fn a_long_header_is_one_line() {
        let idx = index("module app\n\nfn add(\n  a: Int,\n  b: Int,\n) -> Int {\n  a + b\n}\n");
        let id = idx.lookup("app.add")[0];
        assert_eq!(idx.items[id].text, "fn add(a: Int, b: Int) -> Int");
    }

    /// A file that does not parse is left out; the rest is indexed.
    #[test]
    fn a_file_that_does_not_parse_is_left_out() {
        let ran = crate::run_program(
            PackageSource {
                manifest: b"[package]\nname = \"app\"\n".to_vec(),
                files: vec![
                    (
                        "src/main.agl".to_string(),
                        b"module app\n\nfn one() -> Int { 1 }\n".to_vec(),
                    ),
                    (
                        "src/bad/bad.agl".to_string(),
                        b"module app.bad\n\nfn broken( {\n".to_vec(),
                    ),
                ],
            },
            HashMap::new(),
            Vec::new(),
            Want::Query,
            crate::Ask::default(),
            Some(Vec::new()),
            None,
        );
        let idx = ran.index.expect("the manifest loads");
        assert_eq!(names(&idx, &idx.lookup("one")), ["app.one"]);
        assert!(idx.lookup("broken").is_empty());
    }
}
