//! What `agl fix` does with an old `impl` block (DOC-SPEC 5 and 6: a method
//! is a top-level item that names its type, and an `impl` is one line).
//!
//! The parser reports each block. This pass gives each report a safe fix, or
//! the reason why there is none. It runs over the whole program, as a name
//! may be taken in another file, and the interface may be another module's.

use crate::modules::{self, Member, Package};
use crate::relied::takes_self;
use crate::syntax::Ast;
use crate::types::{PRELUDE_IFACE_METHODS, StdSigs, std_method_level};
use crate::{Unit, std_lib};
use agl_syntax::diag::{Edit, Fix};
use agl_syntax::{
    Applicability, Diagnostic, Keyword, Punct, Severity, Span, SyntaxKind, Token, TokenKind,
    WalkEvent,
};
use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

/// The parser's report of an old block.
const CODE: &str = "syntax-impl-block-forbidden";

/// How many levels of a refinement chain are read: more than a legal chain
/// has, so a cycle of bases ends.
const MAX_LEVELS: usize = 64;

/// Adds the fix, or the reason there is none, to each report of an old block
/// in the package being checked. `units` are the program's, dependencies
/// included, and `members` its packages.
pub(crate) fn rewrite(units: &mut [Unit], members: &[Member]) {
    let own = |u: &&Unit| u.package == 0;
    let blocked = |d: &Diagnostic| d.code == CODE;
    if !units
        .iter()
        .filter(own)
        .any(|u| u.diagnostics.iter().any(blocked))
    {
        return;
    }
    // A clean file's own report, that it is not in canonical form, is no
    // syntax error.
    let other = units.iter().filter(own).any(|u| {
        (u.parsed.as_ref()).is_none_or(|p| {
            (p.diagnostics.iter()).any(|d| d.severity == Severity::Error && !blocked(d))
        })
    });
    let results: Vec<Outcome> = {
        let cx = Cx::new(units, modules::build(members.to_vec(), units));
        (cx.blocks.iter().enumerate())
            .map(|(i, b)| Outcome {
                unit: b.unit,
                at: b.keyword,
                fix: if other {
                    Err("another syntax error in the package comes first".to_string())
                } else {
                    cx.refusal(i, b).map_or_else(|| Ok(cx.fix(b)), Err)
                },
            })
            .collect()
    };
    for r in results {
        let diags = units.get_mut(r.unit).map(|u| &mut u.diagnostics);
        let Some(d) = diags
            .into_iter()
            .flatten()
            .find(|d| blocked(d) && d.span.start == r.at)
        else {
            continue;
        };
        match r.fix {
            Ok(fix) => d.fixes.push(fix),
            Err(why) => {
                d.message.push_str("; `agl fix` leaves this block: ");
                d.message.push_str(&why);
            }
        }
    }
}

/// What the pass decided for the block whose `impl` is at byte `at`.
struct Outcome {
    unit: usize,
    at: u32,
    fix: Result<Fix, String>,
}

/// One old block.
struct Block<'a> {
    ast: Ast<'a>,
    unit: usize,
    module: usize,
    node: u32,
    /// Where its `impl` starts.
    keyword: u32,
    open: Span,
    close: Span,
    /// Its `TypeParams`, each name with its text and bounds.
    params: Vec<(&'a str, String)>,
    /// The interface's node, for `impl I for T`.
    iface: Option<u32>,
    target: u32,
    /// The target's name when it is one plain name, as `Pair` in `Pair<T>`.
    name: Option<&'a str>,
    /// Its functions and constants.
    members: Vec<u32>,
    /// Its header on one line, with no comments.
    header: String,
}

/// A function or constant of a type.
struct Item<'a> {
    name: &'a str,
    /// Takes `self`.
    method: bool,
    unit: usize,
    /// Its old block, or `None` when it already names its type.
    block: Option<usize>,
}

/// A type or interface of the program: its module and name.
type Key<'a> = (usize, &'a str);

/// A type of the prelude, or of the std module named first.
type StdName<'a> = (Option<&'a str>, &'a str);

/// What a type or interface name stands for.
enum Named<'a> {
    /// A declaration of the program: its module, name, file and node.
    Decl(usize, &'a str, usize, u32),
    Prelude(&'a str),
    /// A std module's type or interface.
    Std(&'a str, &'a str),
    /// Another package's, which is not read here.
    Elsewhere,
    Unknown,
}

struct Cx<'a> {
    units: &'a [Unit],
    pkg: Package,
    blocks: Vec<Block<'a>>,
    /// The first type or interface of each name: its file and node.
    types: HashMap<Key<'a>, (usize, u32)>,
    /// The items of each type, by module and name.
    items: HashMap<Key<'a>, Vec<Item<'a>>>,
    /// For each type, the refinements above it that have items, sorted.
    above: HashMap<Key<'a>, Vec<Key<'a>>>,
    std: OnceCell<StdSigs>,
}

impl<'a> Cx<'a> {
    fn new(units: &'a [Unit], pkg: Package) -> Cx<'a> {
        let mut cx = Cx {
            units,
            pkg,
            blocks: Vec::new(),
            types: HashMap::new(),
            items: HashMap::new(),
            above: HashMap::new(),
            std: OnceCell::new(),
        };
        for (unit, u) in units.iter().enumerate() {
            let module = cx.pkg.module_of.get(unit).copied();
            let (Some(ast), Some(module)) = (u.ast(), module) else {
                continue;
            };
            for n in ast.tree().root().into_iter().flat_map(|r| ast.nodes(r)) {
                cx.item(&ast, unit, module, n, u.package == 0);
            }
        }
        let mut keys: Vec<Key<'a>> = cx.items.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            for base in cx.bases(key.0, key.1).0 {
                cx.above.entry(base).or_default().push(key);
            }
        }
        cx
    }

    /// Records top-level item `n`.
    fn item(&mut self, ast: &Ast<'a>, unit: usize, module: usize, n: u32, own: bool) {
        match ast.kind(n) {
            Some(SyntaxKind::TypeDecl | SyntaxKind::InterfaceDecl | SyntaxKind::ForeignDecl) => {
                if let Some(t) = ast.upper(n) {
                    self.types.entry((module, ast.text(t))).or_insert((unit, n));
                }
            }
            Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl) => {
                let owner = ast
                    .node_of(n, SyntaxKind::Owner)
                    .filter(|&o| ast.qualifier(o).is_none())
                    .and_then(|o| ast.upper(o));
                if let Some(t) = owner {
                    self.member(ast, unit, (module, ast.text(t)), n, None);
                }
            }
            Some(SyntaxKind::ImplDecl) if own => {
                let Some(b) = block(ast, unit, module, n) else {
                    return;
                };
                if let Some(name) = b.name {
                    for &m in &b.members {
                        self.member(ast, unit, (module, name), m, Some(self.blocks.len()));
                    }
                }
                self.blocks.push(b);
            }
            _ => {}
        }
    }

    fn member(&mut self, ast: &Ast<'a>, unit: usize, ty: Key<'a>, n: u32, block: Option<usize>) {
        let Some(name) = ast.lower(n).map(|t| ast.text(t)) else {
            return;
        };
        self.items.entry(ty).or_default().push(Item {
            name,
            method: takes_self(ast, n),
            unit,
            block,
        });
    }

    fn std(&self) -> &StdSigs {
        self.std.get_or_init(StdSigs::load)
    }

    fn ast(&self, unit: usize) -> Option<Ast<'a>> {
        self.units.get(unit).and_then(Unit::ast)
    }

    fn is_pub(&self, unit: usize, n: u32) -> bool {
        self.ast(unit)
            .is_some_and(|ast| ast.has_keyword(n, Keyword::Pub))
    }

    /// What the path or bound `n` names, in a file of `module`.
    fn resolve(&self, ast: &Ast<'a>, unit: usize, module: usize, n: u32) -> Named<'a> {
        let Some(name) = ast.upper(n).map(|t| ast.text(t)) else {
            return Named::Unknown;
        };
        let decl = |m: usize| {
            let &(u, d) = self.types.get(&(m, name))?;
            Some(Named::Decl(m, name, u, d))
        };
        let Some(q) = ast.qualifier(n).map(|q| ast.text(q)) else {
            return decl(module).unwrap_or(if std_lib::in_prelude(name) {
                Named::Prelude(name)
            } else {
                Named::Unknown
            });
        };
        let Some(path) = import(ast, q) else {
            return Named::Unknown;
        };
        if let Some(("std", m)) = path.split_once('.') {
            return std_lib::module(m).map_or(Named::Unknown, |m| Named::Std(m.name, name));
        }
        let package = self.units.get(unit).map_or(0, |u| u.package);
        match self.pkg.resolve(package, &path) {
            Some(m) => decl(m).unwrap_or(Named::Unknown),
            None => Named::Elsewhere,
        }
    }

    /// The refinement levels under type `name` of `module`: those the
    /// program declares, nearest first, then the prelude or std type the
    /// chain ends at, as its module and name.
    fn bases(&self, module: usize, name: &'a str) -> (Vec<Key<'a>>, Option<StdName<'a>>) {
        let mut levels: Vec<Key<'a>> = Vec::new();
        let mut at = (module, name);
        while levels.len() < MAX_LEVELS {
            let Some(&(unit, n)) = self.types.get(&at) else {
                break;
            };
            let Some(ast) = self.ast(unit) else { break };
            let Some(base) = ast.refined(n) else { break };
            match self.resolve(&ast, unit, at.0, base) {
                Named::Decl(m, t, ..) if (m, t) != (module, name) => {
                    levels.push((m, t));
                    at = (m, t);
                }
                Named::Prelude(t) => return (levels, Some((None, t))),
                Named::Std(m, t) => return (levels, Some((Some(m), t))),
                _ => break,
            }
        }
        (levels, None)
    }

    /// Why the rewrite leaves block `b`, the `i`th, if it does.
    fn refusal(&self, i: usize, b: &Block<'a>) -> Option<String> {
        let iface = b.iface.map(|n| self.resolve(&b.ast, b.unit, b.module, n));
        if let Some(Named::Prelude(n @ ("Data" | "Json"))) = iface {
            return Some(format!(
                "the compiler implements `{n}` for every type that can have it, so the block goes"
            ));
        }
        // With no member there is no owner to write.
        if b.members.is_empty() {
            return None;
        }
        self.owner_refusal(b)
            .or_else(|| self.member_refusal(b, iface.as_ref()?))
            .or_else(|| constant_refusal(b))
            .or_else(|| self.name_refusal(i, b))
            .or_else(|| self.exposed(b, iface.as_ref()))
    }

    /// Why the type of `b` cannot be a method's owner.
    fn owner_refusal(&self, b: &Block<'a>) -> Option<String> {
        let shown = b.ast.one_line(b.ast.span(b.target));
        let is_param = |n: &str| b.params.iter().any(|(p, _)| *p == n);
        if b.name.is_some_and(is_param) {
            return Some(format!(
                "`{shown}` is a type parameter, and a method belongs to one type: put it on a \
                 newtype, `type Name<{shown}> = new {shown}`"
            ));
        }
        let declared = b.name.and_then(|n| self.types.get(&(b.module, n)));
        let Some(&(unit, decl)) = declared else {
            let named = self.resolve(&b.ast, b.unit, b.module, b.ast.unparen(b.target));
            let no_type = match named {
                Named::Unknown => true,
                Named::Prelude(n) => !std_lib::PRELUDE_TYPES.contains(&n),
                _ => false,
            };
            if b.name.is_some() && no_type {
                return Some(format!(
                    "there is no type `{shown}` here to give a method: declare it, or correct \
                     the name"
                ));
            }
            return Some(format!(
                "`{shown}` is not a type of this module, so it takes no method here: wrap it in \
                 a newtype, `type Name = new {shown}`"
            ));
        };
        if (self.ast(unit)).is_some_and(|a| a.kind(decl) == Some(SyntaxKind::InterfaceDecl)) {
            return Some(format!(
                "`{shown}` is an interface, and a method belongs to a type"
            ));
        }
        let mut seen = HashSet::new();
        for arg in b.ast.type_args(b.ast.unparen(b.target)) {
            let one = param_name(&b.ast, arg).filter(|n| is_param(n));
            if !one.is_some_and(|n| seen.insert(n)) {
                return Some(format!(
                    "`{shown}` is not the type for every argument: a method is on the type with \
                     its parameters, each one different"
                ));
            }
        }
        let (unused, _) = b.params.iter().find(|(p, _)| !seen.contains(p))?;
        Some(format!(
            "`{shown}` does not use the parameter `{unused}`, which a method could then not name"
        ))
    }

    /// Why a member of `b` cannot serve interface `iface`.
    fn member_refusal(&self, b: &Block<'a>, iface: &Named<'a>) -> Option<String> {
        let shown = b.iface.map(|n| b.ast.one_line(b.ast.span(n)))?;
        // The functions of the interface, and its laws.
        let (fns, laws): (Vec<String>, Vec<String>) = match *iface {
            Named::Decl(_, _, unit, n) => {
                let ast = self.ast(unit)?;
                if ast.kind(n) != Some(SyntaxKind::InterfaceDecl) {
                    return None;
                }
                let of = |k: SyntaxKind| {
                    ast.nodes(n)
                        .filter(|&m| ast.kind(m) == Some(k))
                        .filter_map(|m| ast.lower(m).map(|t| ast.text(t).to_string()))
                        .collect()
                };
                (of(SyntaxKind::FnSig), of(SyntaxKind::LawDecl))
            }
            Named::Prelude(n) => {
                let (_, fns) = PRELUDE_IFACE_METHODS.iter().find(|(i, _)| *i == n)?;
                (fns.iter().map(|m| (*m).to_string()).collect(), Vec::new())
            }
            Named::Std(m, n) => {
                let fns = self.std().iface(m, n)?;
                (fns.iter().map(|(f, _)| f.clone()).collect(), Vec::new())
            }
            Named::Elsewhere | Named::Unknown => return None,
        };
        b.members.iter().find_map(|&m| {
            let name = b.ast.lower(m).map(|t| b.ast.text(t))?;
            let has = |l: &[String]| l.iter().any(|f| f == name);
            if has(&laws) {
                Some(format!(
                    "`{name}` is a law of `{shown}`, which no type writes"
                ))
            } else if has(&fns) && b.ast.kind(m) == Some(SyntaxKind::FnDecl) {
                None
            } else {
                Some(format!("`{shown}` declares no function `{name}`"))
            }
        })
    }

    /// Why a member of `b` would share its name with another item of the
    /// type, or with a method at another level of a refinement chain.
    fn name_refusal(&self, i: usize, b: &Block<'a>) -> Option<String> {
        let ty = b.name?;
        let (levels, outside) = self.bases(b.module, ty);
        let refinement = self
            .types
            .get(&(b.module, ty))
            .and_then(|&(u, n)| self.ast(u)?.refined(n));
        let of = |key: &Key<'a>| self.items.get(key).into_iter().flatten();
        for &m in &b.members {
            let Some(name) = b.ast.lower(m).map(|t| b.ast.text(t)) else {
                continue;
            };
            let same = of(&(b.module, ty)).filter(|it| it.name == name);
            if let Some(it) = same.clone().find(|it| it.block != Some(i)) {
                return Some(format!(
                    "`{name}` is also in {}, and a type has one item of each name",
                    self.place(b, it, ty)
                ));
            }
            // The member itself is one of them.
            if same.count() > 1 {
                return Some(format!(
                    "`{name}` is in it twice, and a type has one item of each name"
                ));
            }
            if name == "of" && refinement.is_some() {
                return Some(format!("`{ty}.of` is built in, as for every refinement"));
            }
            if !takes_self(&b.ast, m) {
                continue;
            }
            for level in &levels {
                if let Some(it) = of(level).find(|it| it.method && it.name == name) {
                    return Some(format!(
                        "`{name}` is also a method of `{}`, a base of `{ty}`, in {}",
                        level.1,
                        self.place(b, it, level.1)
                    ));
                }
            }
            if let Some((sm, base)) = outside
                && let Some(level) = std_method_level(self.std(), sm, base, name)
            {
                return Some(format!(
                    "`{name}` is also a method of `{level}`, a base of `{ty}`"
                ));
            }
            for key in self.above.get(&(b.module, ty)).into_iter().flatten() {
                if let Some(it) = of(key).find(|it| it.method && it.name == name) {
                    return Some(format!(
                        "`{name}` is also a method of `{}`, a refinement of `{ty}`, in {}",
                        key.1,
                        self.place(b, it, key.1)
                    ));
                }
            }
        }
        None
    }

    /// Where `it`, an item of type `ty`, is, as a phrase for the report of
    /// block `b`.
    fn place(&self, b: &Block<'a>, it: &Item<'a>, ty: &str) -> String {
        let place = match it.block {
            Some(o) => match self.blocks.get(o) {
                Some(o) if o.header == b.header => format!("another `{}`", o.header),
                Some(o) => format!("`{}`", o.header),
                None => String::new(),
            },
            None => format!("`{ty}.{}`", it.name),
        };
        match self.units.get(it.unit) {
            Some(u) if it.unit != b.unit => format!("{place} of `{}`", u.file.name()),
            _ => place,
        }
    }

    /// Whether the functions of `b` become `pub`: its interface and its type
    /// both are.
    fn serves_pub(&self, b: &Block<'a>, iface: &Named<'a>) -> bool {
        let iface = match *iface {
            Named::Decl(_, _, unit, n) => self.is_pub(unit, n),
            // One another module can name is `pub`.
            Named::Prelude(_) | Named::Std(..) | Named::Elsewhere => true,
            Named::Unknown => false,
        };
        let ty = b.name.and_then(|n| self.types.get(&(b.module, n)));
        iface && ty.is_some_and(|&(u, n)| self.is_pub(u, n))
    }

    /// Why a function of `b` that is `pub`, or becomes it, may not be: it
    /// shows a private type or interface of the module. The signature of a
    /// member of a plain block was judged as it stood, so there only the
    /// block's bounds are new to it.
    fn exposed(&self, b: &Block<'a>, iface: Option<&Named<'a>>) -> Option<String> {
        let shown = match iface {
            Some(i) => self.serves_pub(b, i),
            None => (b.name.and_then(|n| self.types.get(&(b.module, n))))
                .is_some_and(|&(u, n)| self.is_pub(u, n)),
        };
        if !shown {
            return None;
        }
        let ast = &b.ast;
        let header = ast.node_of(b.node, SyntaxKind::TypeParams);
        for &m in &b.members {
            if iface.is_none() && !self.is_pub(b.unit, m) {
                continue;
            }
            let own = ast.node_of(m, SyntaxKind::TypeParams);
            let mut params: Vec<&str> = b.params.iter().map(|(p, _)| *p).collect();
            params.extend(own.iter().flat_map(|&p| type_params(ast, p)).map(|p| p.0));
            let signature = ast.nodes(m).filter(|&c| {
                iface.is_some()
                    && ast.kind(c).is_some_and(|k| {
                        k.is_type() || matches!(k, SyntaxKind::TypeParams | SyntaxKind::ParamList)
                    })
            });
            for n in header
                .into_iter()
                .chain(signature)
                .flat_map(|c| below(ast, c))
            {
                if !matches!(ast.kind(n), Some(SyntaxKind::PathType | SyntaxKind::Bound))
                    || ast.qualifier(n).is_some()
                {
                    continue;
                }
                let Some(name) = ast.upper(n).map(|t| ast.text(t)) else {
                    continue;
                };
                let private = !params.contains(&name)
                    && (self.types.get(&(b.module, name)))
                        .is_some_and(|&(u, d)| !self.is_pub(u, d));
                if private {
                    let member = ast.lower(m).map_or("", |t| ast.text(t));
                    return Some(if iface.is_some() {
                        format!(
                            "`{member}` has to be `pub`, as its interface and its type are, and \
                             `{name}` in its signature is private"
                        )
                    } else {
                        format!(
                            "`{member}` is `pub`, and its signature would show `{name}`, which is \
                             private: make `{name}` `pub`, or `{member}` private"
                        )
                    });
                }
            }
        }
        None
    }

    /// The fix of block `b`: small edits, so that comments, attributes and
    /// doc comments stay where they are.
    fn fix(&self, b: &Block<'a>) -> Fix {
        let iface = b.iface.map(|n| self.resolve(&b.ast, b.unit, b.module, n));
        let public = iface.is_some_and(|i| self.serves_pub(b, &i));
        let title = match (b.iface, b.members.is_empty()) {
            (None, true) => "delete the empty block",
            (Some(_), true) => "write the `impl` on one line",
            (None, false) => "write its members as top-level items",
            (Some(_), false) => "write its methods as top-level items, then the `impl` line",
        };
        Fix {
            title: title.to_string(),
            applicability: Applicability::Safe,
            edits: edits(b, public),
        }
    }
}

/// The old block at `ImplDecl` `n`: `None` for a line with no `{ … }`.
fn block<'a>(ast: &Ast<'a>, unit: usize, module: usize, n: u32) -> Option<Block<'a>> {
    let token = |k: TokenKind| {
        let mut all = ast
            .tokens(n)
            .filter(move |&t| ast.token(t).is_some_and(|x| x.kind == k));
        let first = all.next();
        (first, all.last().or(first))
    };
    let keyword = ast.token_span(token(TokenKind::Keyword(Keyword::Impl)).0?);
    let open = ast.token_span(token(TokenKind::Punct(Punct::LBrace)).0?);
    let close = ast.token_span(token(TokenKind::Punct(Punct::RBrace)).1?);
    let types: Vec<u32> = ast
        .nodes(n)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .collect();
    let named = ast.has_keyword(n, Keyword::For);
    let target = *types.last()?;
    let path = ast.unparen(target);
    let is_path = ast.kind(path) == Some(SyntaxKind::PathType) && ast.qualifier(path).is_none();
    let end = ast.span(target).end;
    Some(Block {
        ast: *ast,
        unit,
        module,
        node: n,
        keyword: keyword.start,
        open,
        close,
        params: ast
            .node_of(n, SyntaxKind::TypeParams)
            .map(|p| type_params(ast, p))
            .unwrap_or_default(),
        iface: types.first().copied().filter(|_| named),
        target,
        name: ast.upper(path).filter(|_| is_path).map(|t| ast.text(t)),
        members: ast
            .nodes(n)
            .filter(|&c| {
                matches!(
                    ast.kind(c),
                    Some(SyntaxKind::FnDecl | SyntaxKind::ConstDecl)
                )
            })
            .collect(),
        header: ast.one_line(Span::new(keyword.start as usize, end as usize)),
    })
}

/// The name of a type that is a lone name.
fn param_name<'a>(ast: &Ast<'a>, n: u32) -> Option<&'a str> {
    let n = ast.unparen(n);
    if ast.kind(n) != Some(SyntaxKind::PathType) || ast.nodes(n).next().is_some() {
        return None;
    }
    (ast.qualifier(n).is_none())
        .then(|| ast.upper(n))?
        .map(|t| ast.text(t))
}

/// The parameters of `TypeParams` `n`: each name, and its text with bounds.
fn type_params<'a>(ast: &Ast<'a>, n: u32) -> Vec<(&'a str, String)> {
    ast.nodes(n)
        .filter_map(|p| {
            let name = ast.upper(p).map(|t| ast.text(t))?;
            Some((name, ast.one_line(ast.span(p))))
        })
        .collect()
}

/// `n` and the nodes in it.
fn below<'a>(ast: &Ast<'a>, n: u32) -> impl Iterator<Item = u32> + 'a {
    ast.tree().preorder_from(n).filter_map(|e| match e {
        WalkEvent::Enter(m) => Some(m),
        _ => None,
    })
}

/// The dotted path of the import the file calls `name`.
fn import(ast: &Ast<'_>, name: &str) -> Option<String> {
    let root = ast.tree().root()?;
    ast.nodes(root)
        .filter(|&d| ast.kind(d) == Some(SyntaxKind::ImportDecl))
        .find_map(|d| {
            let path: String = ast
                .tokens(ast.node_of(d, SyntaxKind::ModPath)?)
                .map(|t| ast.text(t))
                .collect();
            let alias = ast.lower(d).map(|t| ast.text(t));
            let called = alias.or_else(|| path.rsplit('.').next())?;
            (called == name).then_some(path)
        })
}

/// Why a constant of generic block `b` cannot name its type alone: the
/// owner of a constant has no parameters.
fn constant_refusal(b: &Block<'_>) -> Option<String> {
    let ast = &b.ast;
    if b.params.is_empty() {
        return None;
    }
    let constants = b
        .members
        .iter()
        .filter(|&&m| ast.kind(m) == Some(SyntaxKind::ConstDecl));
    for &m in constants {
        let named = ast.tree().preorder_from(m).find_map(|e| {
            let WalkEvent::Token(t) = e else { return None };
            let text = ast.text(t);
            let is = match ast.token(t)?.kind {
                TokenKind::Keyword(Keyword::SelfType) => true,
                TokenKind::Upper => b.params.iter().any(|(p, _)| *p == text),
                _ => false,
            };
            is.then_some(text)
        });
        if let (Some(used), Some(t)) = (named, ast.lower(m)) {
            return Some(format!(
                "the constant `{}` uses `{used}`, and the type of a constant is named with no \
                 parameters",
                ast.text(t)
            ));
        }
    }
    None
}

/// Where the line of byte `at` starts.
fn line_start(src: &str, at: usize) -> usize {
    src.get(..at)
        .and_then(|s| s.rfind('\n'))
        .map_or(0, |i| i + 1)
}

/// The byte after the spaces at `at`.
fn past_spaces(src: &str, at: usize) -> usize {
    let rest = src.get(at..).unwrap_or_default();
    at + (rest.len() - rest.trim_start_matches(' ').len())
}

/// The edits that take block `b` apart, its functions `pub` when `public`.
/// None overlaps another, nor an edit of another block.
fn edits(b: &Block<'_>, public: bool) -> Vec<Edit> {
    let ast = &b.ast;
    let src = ast.src;
    let at = b.keyword as usize;
    let (open, close) = (b.open.end as usize, b.close.start as usize);
    let end = b.close.end as usize;
    let edit = |from: usize, to: usize, replace: String| Edit {
        span: Span::new(from, to),
        replace,
    };
    let after = |i: usize| src.get(i..).unwrap_or_default();
    let line = b.iface.map(|_| b.header.clone());
    // Its first token, and the tokens on.
    let tokens = &ast.parsed.tokens;
    let first = tokens.partition_point(|t| t.span.start < b.keyword);
    let tokens = tokens.split_at_checked(first).unwrap_or_default();
    // The comments inside the header go above it.
    let comments = (tokens.1.iter())
        .take_while(|t| t.span.start < b.open.start)
        .filter(|t| t.kind == TokenKind::Comment);
    let mut kept = String::new();
    for c in comments {
        kept.push_str(src.get(c.span.range()).unwrap_or_default().trim_end());
        kept.push('\n');
    }
    let mut out = Vec::new();

    if b.members.is_empty() && line.is_none() {
        // Its doc comments would document the next item.
        let trivia = |t: &&Token| {
            use TokenKind::{Comment, DocComment, Newline};
            matches!(t.kind, Comment | DocComment | Newline)
        };
        let docs = tokens.0.iter().rev().take_while(trivia);
        for d in docs.filter(|t| t.kind == TokenKind::DocComment) {
            let i = d.span.start as usize;
            out.push(edit(i, i + 1, String::new()));
        }
    }
    let empty = src
        .get(open..close)
        .is_some_and(|s| s.trim().is_empty() && b.members.is_empty());
    if empty {
        let rest = past_spaces(src, end);
        let ends_line = after(rest).is_empty() || after(rest).starts_with('\n');
        match line {
            Some(l) => out.push(edit(at, end, kept + &l)),
            None if kept.is_empty() && ends_line => {
                // The whole line, with the blank line above it.
                let to = src.len().min(rest + 1);
                let above = src.get(..at).is_some_and(|s| s.ends_with("\n\n"));
                let lone = above && (after(to).is_empty() || after(to).starts_with('\n'));
                out.push(edit(at - usize::from(lone), to, String::new()));
            }
            None if ends_line => out.push(edit(at, end, kept.trim_end().to_string())),
            None => out.push(edit(at, rest, kept)),
        }
        return out;
    }

    // The header, through the spaces after `{`.
    let body = past_spaces(src, open);
    let several = b.members.len() > 1;
    if after(body).starts_with('\n') {
        // A comment above the block speaks for all of its members: a blank
        // line keeps it from the first.
        let above = src.get(..at).and_then(|s| s.strip_suffix('\n'));
        let comment = above.is_some_and(|s| {
            let l = s.rsplit('\n').next().unwrap_or_default().trim_start();
            l.starts_with("//") && !l.starts_with("///")
        });
        let gap = several && (comment || !kept.is_empty());
        out.push(edit(at, body + usize::from(!gap), kept));
    } else {
        out.push(edit(at, body, kept));
        if several && after(body).starts_with("//") {
            let i = body + after(body).find('\n').unwrap_or(0);
            out.push(edit(i, i, "\n".to_string()));
        }
    }

    // Each member's owner, and its `pub`.
    let args = ast.type_args(ast.unparen(b.target));
    let args: Vec<&str> = args
        .iter()
        .filter_map(|&a| param_name(ast, a))
        .filter_map(|a| b.params.iter().find(|(p, _)| *p == a))
        .map(|(_, text)| text.as_str())
        .collect();
    let name = b.name.unwrap_or_default();
    for &m in &b.members {
        let function = ast.kind(m) == Some(SyntaxKind::FnDecl);
        let keyword = ast
            .tokens(m)
            .find(|&t| (ast.token(t)).is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::Fn)));
        if let Some(k) = keyword
            && public
            && !ast.has_keyword(m, Keyword::Pub)
        {
            let i = ast.token_span(k).start as usize;
            out.push(edit(i, i, "pub ".to_string()));
        }
        if let Some(t) = ast.lower(m) {
            let i = ast.token_span(t).start as usize;
            let owner = if function && !args.is_empty() {
                format!("{name}<{}>.", args.join(", "))
            } else {
                format!("{name}.")
            };
            out.push(edit(i, i, owner));
        }
    }

    // The lines inside, one indent to the left. The text of a string is not
    // layout, so a line that starts inside one stays.
    let close_line = line_start(src, close);
    let alone = close_line >= open && past_spaces(src, close_line) == close;
    let stop = if alone { close_line } else { close };
    let strings = strings(b);
    let mut p = open;
    while let Some(i) = src.get(p..stop).and_then(|s| s.find('\n')) {
        p += i + 1;
        let text = strings.partition_point(|s| (s.start as usize) < p);
        let inside = (text.checked_sub(1))
            .and_then(|k| strings.get(k))
            .is_some_and(|s| p < s.end as usize);
        let n = (past_spaces(src, p) - p).min(2);
        if p < stop && n > 0 && !inside {
            out.push(edit(p, p + n, String::new()));
        }
    }

    // The `}`, which the `impl` line takes the place of.
    let rest = past_spaces(src, end);
    out.push(match (line, alone) {
        (Some(l), true) if b.members.is_empty() => edit(close_line, end, l),
        (Some(l), true) => edit(close_line, end, format!("\n{l}")),
        (None, true) if after(rest).starts_with('\n') => edit(close_line, rest + 1, String::new()),
        (None, true) => edit(close_line, rest, String::new()),
        (line, false) => {
            let from = src.get(..close).unwrap_or_default().trim_end_matches(' ');
            let line = line.map_or(String::new(), |l| format!("\n\n{l}"));
            edit(from.len().max(body), end, line)
        }
    });
    out
}

/// The text literals of block `b` that are in no other, in order.
fn strings(b: &Block<'_>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    for &m in &b.members {
        for n in below(&b.ast, m) {
            let span = b.ast.span(n);
            if b.ast.kind(n) == Some(SyntaxKind::StringLit)
                && out.last().is_none_or(|l| l.end <= span.start)
            {
                out.push(span);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests;
