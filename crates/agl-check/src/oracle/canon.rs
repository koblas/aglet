//! Canonical text: a piece of syntax as a string that layout and comments
//! do not change, with the package items it names kept apart, so that two
//! revisions of it compare by what they say (design 1092).

use super::diff::Names;
use crate::items::{Item, ItemKind};
use crate::syntax::Ast;
use crate::types::{Def, Env, Facts, Ty, write_ty};
use agl_syntax::{Punct, SyntaxKind, TokenKind, WalkEvent};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

/// What a [`Canon`]'s text holds for a name of the item itself, and for a
/// name of [`Canon::items`]. Any other token starts with its length.
const OWN: &str = " ^";
const ITEM: &str = " @";

/// A piece of syntax: the kinds and tokens of its nodes, and the package
/// items it names, in order.
#[derive(Clone, Debug, Default)]
pub struct Canon {
    text: String,
    items: Vec<Ref>,
}

/// A name that means a package item, of a dependency too.
#[derive(Clone, Debug)]
pub(super) struct Ref {
    /// The qualified name of the item; of the type, for a variant.
    key: Rc<str>,
    /// The name as written, or the import it is written through.
    word: Rc<str>,
    qualified: bool,
}

impl Ref {
    /// What its word stands for, as `util = app.x.util`.
    fn shown(&self) -> String {
        let Ref { key, word, .. } = self;
        match key.rsplit_once('.') {
            Some((module, _)) if self.qualified => format!("{word} = {module}"),
            Some((_, name)) if *name == **word => format!("{word} = {key}"),
            _ => format!("{word} = {key}.{word}"),
        }
    }
}

impl Canon {
    /// Whether `new`, of the later revision, says the same, an item that
    /// has another name there included.
    pub(super) fn same(&self, new: &Canon, names: &Names<'_>) -> bool {
        self.text == new.text
            && self.items.len() == new.items.len()
            && (self.items.iter().zip(&new.items)).all(|(o, n)| names.of(&o.key) == &*n.key)
    }

    /// Its text, and its items as `of` gives them.
    pub(super) fn with<'a, K>(&'a self, of: impl Fn(&'a str) -> K) -> (&'a str, Vec<K>) {
        (&self.text, self.items.iter().map(|r| of(&r.key)).collect())
    }

    /// What each word stands for that means another item than in `other`,
    /// where `same` compares an item of this with one of `other`.
    pub(super) fn apart(&self, other: &Canon, same: impl Fn(&str, &str) -> bool) -> Vec<String> {
        let paired = self.text == other.text;
        let mut out = Vec::new();
        for (i, r) in self.items.iter().enumerate() {
            let twin = other.items.get(i).filter(|_| paired);
            if twin.is_none_or(|o| !same(&r.key, &o.key)) {
                let shown = r.shown();
                if !out.contains(&shown) {
                    out.push(shown);
                }
            }
        }
        out
    }
}

/// A use of a package item in a file.
struct Use {
    item: Ref,
    /// The variant named, when it is not its type's name.
    variant: Option<Rc<str>>,
    /// Where the item is declared, when it is a constant.
    constant: Option<DeclId>,
}

/// A declaration: its unit and node.
pub(super) type DeclId = (usize, u32);

/// The uses of package items in one file, and the names it declares.
#[derive(Default)]
pub(super) struct Uses {
    /// The expressions that are an item's name, qualified or not.
    exprs: HashMap<u32, Use>,
    /// Any other name of one: a type's, a pattern's, a method's, and the
    /// name in a declaration.
    tokens: HashMap<u32, Use>,
    /// The qualifiers of those, with their dots.
    dropped: HashSet<u32>,
}

/// Reads the [`Uses`] of each file, and gives each item its qualified name
/// once.
pub(super) struct Reader<'a> {
    env: &'a Env<'a>,
    keys: RefCell<HashMap<DeclId, Rc<str>>>,
}

/// What an upper-case name is looked up as.
#[derive(Clone, Copy, PartialEq)]
enum Upper {
    Type,
    Ctor,
    Either,
}

impl<'a> Reader<'a> {
    pub(super) fn new(env: &'a Env<'a>) -> Self {
        Reader {
            env,
            keys: RefCell::default(),
        }
    }

    /// The qualified name of what `decl` declares, `app.quotes.total` or
    /// `app.Cart.add`.
    pub(super) fn key(&self, decl: DeclId) -> Rc<str> {
        if let Some(k) = self.keys.borrow().get(&decl) {
            return Rc::clone(k);
        }
        let (unit, n) = decl;
        let module = self.env.module_of(unit);
        let module = module.and_then(|m| self.env.pkg.modules.get(m));
        let mut key = module.map_or("", |m| m.path.as_str()).to_string();
        if let Some(ast) = self.env.ast(unit) {
            let own = declared_name(&ast, n).map(|t| ast.text(t));
            for name in ast.owner_name(n).into_iter().chain(own) {
                key.push('.');
                key.push_str(name);
            }
        }
        let key: Rc<str> = Rc::from(key);
        self.keys.borrow_mut().insert(decl, Rc::clone(&key));
        key
    }

    /// The use of `it` by `name`, through import `qual` when there is one.
    fn used(&self, it: &Item, name: &str, qual: Option<&str>) -> Use {
        let ctor = it.kind == ItemKind::Ctor;
        let key = self.key((it.unit, if ctor { it.owner } else { it.node }));
        let own_name = key.rsplit('.').next() == Some(name);
        Use {
            variant: (ctor && !own_name).then(|| Rc::from(name)),
            constant: (it.kind == ItemKind::Const).then_some((it.unit, it.node)),
            item: Ref {
                key,
                word: Rc::from(qual.unwrap_or(name)),
                qualified: qual.is_some(),
            },
        }
    }

    /// The module-level item that `name` of `unit` is, through import
    /// `qual` when there is one.
    fn look(&self, unit: usize, qual: Option<&str>, name: &str, as_: Upper) -> Option<Use> {
        let module = match qual {
            None => self.env.module_of(unit)?,
            Some(q) => match self.env.import(unit, q)? {
                crate::imports::Target::Module(m) => m,
                _ => return None,
            },
        };
        let table = self.env.table(module)?;
        let (types, ctors) = (table.types.get(name), table.ctors.get(name));
        let found = match as_ {
            Upper::Type => types,
            Upper::Ctor => ctors,
            Upper::Either => types.or(ctors).or_else(|| table.lower.get(name)),
        };
        found.map(|it| self.used(it, name, qual))
    }

    /// The uses in file `unit`, where `local` tells an expression that
    /// names no item.
    pub(super) fn uses(&self, unit: usize, facts: &Facts, local: &dyn Fn(u32) -> bool) -> Uses {
        let mut out = Uses::default();
        let Some(ast) = self.env.ast(unit) else {
            return out;
        };
        // The imports that qualified names start with.
        let mut quals: HashSet<u32> = HashSet::new();
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else { continue };
            match ast.kind(n) {
                Some(k @ (SyntaxKind::PathType | SyntaxKind::Bound | SyntaxKind::CtorPat)) => {
                    let as_ = if k == SyntaxKind::CtorPat {
                        Upper::Ctor
                    } else {
                        Upper::Type
                    };
                    let qual = ast.qualifier(n);
                    if let Some(t) = ast.upper(n)
                        && let Some(u) =
                            self.look(unit, qual.map(|q| ast.text(q)), ast.text(t), as_)
                    {
                        out.tokens.insert(t, u);
                        if qual.is_some() {
                            out.dropped.extend(ast.tokens(n).take_while(|&x| x != t));
                        }
                    }
                }
                Some(SyntaxKind::Owner) => {
                    if let Some(t) = ast.upper(n)
                        && let Some(u) = self.look(unit, None, ast.text(t), Upper::Type)
                    {
                        out.tokens.insert(t, u);
                    }
                }
                Some(SyntaxKind::NameExpr) if !quals.contains(&n) && !local(n) => {
                    let name = ast.lower(n).or_else(|| ast.upper(n));
                    let found =
                        name.and_then(|t| self.look(unit, None, ast.text(t), Upper::Either));
                    out.exprs.extend(found.map(|u| (n, u)));
                }
                Some(SyntaxKind::FieldExpr) => {
                    let base = (ast.nodes(n).next())
                        .filter(|&b| ast.kind(b) == Some(SyntaxKind::NameExpr) && !local(b));
                    if let Some(b) = base
                        && let Some(q) = ast.lower(b)
                        && let Some((_, t)) = crate::query::named(ast, n)
                        && let Some(u) =
                            self.look(unit, Some(ast.text(q)), ast.text(t), Upper::Either)
                    {
                        out.exprs.insert(n, u);
                        quals.insert(b);
                    }
                }
                Some(
                    SyntaxKind::FnDecl
                    | SyntaxKind::ForeignDecl
                    | SyntaxKind::ConstDecl
                    | SyntaxKind::TypeDecl
                    | SyntaxKind::InterfaceDecl,
                ) => {
                    if let Some(t) = declared_name(&ast, n) {
                        out.declared(t, self.key((unit, n)));
                    }
                    // A law's name is its interface's and its own.
                    for l in ast.nodes(n) {
                        if ast.kind(l) == Some(SyntaxKind::LawDecl)
                            && let Some(t) = ast.lower(l)
                        {
                            let key = format!("{}.{}", self.key((unit, n)), ast.text(t));
                            out.declared(t, Rc::from(key));
                        }
                    }
                }
                _ => {}
            }
        }
        let member = |n: u32| {
            crate::query::named(ast, n).filter(|(e, _)| ast.kind(*e) == Some(SyntaxKind::FieldExpr))
        };
        for (&n, it) in &facts.items {
            if let Some((e, t)) = member(n)
                && !out.exprs.contains_key(&e)
            {
                out.tokens.insert(t, self.used(it, ast.text(t), None));
            }
        }
        // A member called through an interface is that interface's.
        for (&n, d) in &facts.dispatch {
            if let (Some((_, t)), Def::Pkg { module, name }) = (member(n), &d.iface)
                && let Some(it) = self.env.table(*module).and_then(|tb| tb.types.get(&**name))
            {
                let of = Use {
                    variant: Some(Rc::from(ast.text(t))),
                    ..self.used(it, ast.text(t), None)
                };
                out.tokens.entry(t).or_insert(of);
            }
        }
        out
    }

    /// Types `ts` as the checker settled them in `unit`, after `head`.
    pub(super) fn types(&self, unit: usize, head: &str, ts: &[&Ty]) -> Canon {
        let items = RefCell::new(Vec::new());
        let name = |d: &Def| {
            let shown = self.env.def_name(unit, d);
            let Def::Pkg { module, name } = d else {
                return shown;
            };
            let Some((u, n)) = self.env.type_decl(*module, name) else {
                return shown;
            };
            let qual = shown.split_once('.').map(|(q, _)| q);
            items.borrow_mut().push(Ref {
                key: self.key((u, n)),
                word: Rc::from(qual.unwrap_or(&shown)),
                qualified: qual.is_some(),
            });
            ITEM.to_string()
        };
        let mut text = head.to_string();
        for t in ts {
            text.push_str(", ");
            write_ty(&mut text, t, &|_| None, &name, 0);
        }
        Canon {
            text,
            items: items.into_inner(),
        }
    }
}

/// The name in declaration `n`. The lower-case word of a capability type is
/// the word `capability`.
fn declared_name(ast: &Ast<'_>, n: u32) -> Option<u32> {
    (ast.lower(n).filter(|_| !ast.capability_type(n))).or_else(|| ast.upper(n))
}

impl Uses {
    fn declared(&mut self, t: u32, key: Rc<str>) {
        let item = Ref {
            word: Rc::clone(&key),
            key,
            qualified: false,
        };
        let of = Use {
            item,
            variant: None,
            constant: None,
        };
        self.tokens.insert(t, of);
    }

    /// The package constants that node `n` names.
    pub(super) fn constants(&self, ast: &Ast<'_>, n: u32) -> Vec<DeclId> {
        let mut out: Vec<DeclId> = (ast.tree().preorder_from(n))
            .filter_map(|ev| match ev {
                WalkEvent::Enter(c) => self.exprs.get(&c),
                WalkEvent::Token(t) => self.tokens.get(&t),
                WalkEvent::Leave(_) => None,
            })
            .filter_map(|u| u.constant)
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// The kinds and the tokens of node `n`, without comments, line breaks and
/// trailing commas; a name of an item of `own` is a blank. Each token is
/// written with its length, so no two pieces of syntax share a text.
pub(super) fn canon(ast: &Ast<'_>, n: u32, uses: &Uses, own: &[&str]) -> Canon {
    let mut out = Canon::default();
    let mut comma = false;
    // The expression that one use stands for.
    let mut inside = None;
    for ev in ast.tree().preorder_from(n) {
        if let Some(c) = inside {
            if matches!(ev, WalkEvent::Leave(x) if x == c) {
                inside = None;
            }
            continue;
        }
        let (used, text) = match ev {
            WalkEvent::Enter(c) => match (uses.exprs.get(&c), ast.kind(c)) {
                (Some(u), _) => {
                    inside = Some(c);
                    (Some(u), "")
                }
                (None, kind) => {
                    if let Some(k) = kind {
                        // reason: writing to a `String` cannot fail.
                        let _ = write!(out.text, "({k:?}");
                    }
                    continue;
                }
            },
            WalkEvent::Leave(_) => {
                out.text.push(')');
                continue;
            }
            WalkEvent::Token(t) => {
                let Some(tok) = ast.token(t).filter(|_| !uses.dropped.contains(&t)) else {
                    continue;
                };
                match tok.kind {
                    TokenKind::Comment
                    | TokenKind::DocComment
                    | TokenKind::Newline
                    | TokenKind::Eof => continue,
                    TokenKind::Punct(Punct::Comma) => {
                        comma = true;
                        continue;
                    }
                    _ => {}
                }
                let text = match &tok.value {
                    // A block string's own span holds its indentation.
                    Some(v) if tok.kind == TokenKind::StrPart => v.as_str(),
                    _ => ast.text(t),
                };
                (uses.tokens.get(&t), text)
            }
        };
        // A comma before a closing bracket is layout.
        if std::mem::take(&mut comma) && !matches!(text, ")" | "]" | "}" | ">") {
            out.text.push(',');
        }
        let text = match used {
            None => text,
            Some(u) => {
                if own.contains(&&*u.item.key) {
                    out.text.push_str(OWN);
                } else {
                    out.text.push_str(ITEM);
                    out.items.push(u.item.clone());
                }
                match &u.variant {
                    None => continue,
                    Some(v) => v,
                }
            }
        };
        // reason: writing to a `String` cannot fail.
        let _ = write!(out.text, " {}:{text}", text.len());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_syntax::parse_file;

    /// The canonical text of the last function of `src`.
    fn of(src: &str) -> Canon {
        let parsed = parse_file(src);
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let ast = Ast {
            src,
            parsed: &parsed,
        };
        let root = ast.tree().root().expect("a root");
        let f = ast.nodes(root).last().expect("an item");
        canon(&ast, f, &Uses::default(), &[])
    }

    #[test]
    fn layout_and_comments_do_not_count() {
        let a = of("module m\n\nfn f(a: Int, b: Int) -> Int {\n  g([a, b], a)\n}\n");
        let b = of(
            "module m\n\n/// Doc.\nfn f(\n  a: Int,\n  b: Int,\n) -> Int {\n  // Why.\n  g([\n    a,\n    b,\n  ], a)\n}\n",
        );
        assert_eq!(a.text, b.text);
    }

    #[test]
    fn tokens_and_their_grouping_count() {
        let of = |e: &str| of(&format!("module m\n\nfn f() -> Int {{\n  {e}\n}}\n")).text;
        assert_ne!(of("g(a, b)"), of("g(b, a)"));
        assert_ne!(of("g(\"a\", \"b\")"), of("g(\"a 1:b\")"));
        assert_ne!(of("(a + b) * c"), of("a + b * c"));
    }
}
