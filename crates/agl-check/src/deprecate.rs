//! `deprecated use` clauses (spec section 5, "Deprecation"): what each
//! clause's path names, and E0171 when that replacement is unusable. The
//! uses of a deprecated function (E0170) are reported by the scope walk,
//! from the table built here.

use crate::Unit;
use crate::imports::{FileImports, Target};
use crate::items::{Item, ItemKind, ItemTable, inherent_type};
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::{Child, Diagnostic, Keyword, Punct, SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};

/// A function or method of a package module: (module, type, name).
pub(crate) type FnKey = (usize, Option<String>, String);

/// Where a replacement lives. Only a package module's replacement has its
/// signature checked; std, dependency and prelude ones are taken as written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Home {
    Module(usize),
    /// A std module, by name.
    Std(&'static str),
    /// A dependency's module, by its full import path.
    Dependency(String),
    /// A prelude type's associated function, as `Int.parse`: every file
    /// can name it.
    Prelude,
}

/// A usable replacement.
#[derive(Clone, Debug)]
pub(crate) struct Replacement {
    pub(crate) home: Home,
    pub(crate) ty: Option<String>,
    pub(crate) name: String,
}

/// Every deprecated function of the package. `None` when its clause got
/// E0171 or E0199: its uses are then not reported, since the clause is the
/// root cause and there is nothing to rename to.
#[derive(Default)]
pub(crate) struct Deprecations {
    pub(crate) map: HashMap<FnKey, Option<Replacement>>,
    /// Every deprecated function by its declaration (unit, `FnDecl`),
    /// functions of `impl I for T` included, for the type pass's method
    /// calls (design 012).
    pub(crate) by_decl: HashMap<(usize, u32), Option<Replacement>>,
    /// The keyed functions that take `self`: a `T.m` path to one is the
    /// type pass's E0199 (MB-8), not an E0170 (decision MD-4).
    pub(crate) methods: HashSet<FnKey>,
}

/// A deprecated function as found in the tree.
struct Found {
    key: FnKey,
    unit: usize,
    decl: u32,
    /// The whole `deprecated use …` clause.
    clause: u32,
    path: u32,
    /// The `ImplDecl` holding a method.
    imp: Option<u32>,
    /// Whether its uses can be found: a free function, or a function of an
    /// inherent `impl T`. A method of `impl I for T` is reached only through
    /// a typed call (slice 008), and must not share a key with `T`'s own.
    keyed: bool,
}

/// Collects every clause, resolves and checks it, and reports E0171.
pub(crate) fn build(
    pkg: &Package,
    units: &[Unit],
    tables: &[ItemTable],
    imports: &[FileImports],
    out: &mut [Vec<Diagnostic>],
) -> Deprecations {
    let mut found = Vec::new();
    for (unit, u) in units.iter().enumerate() {
        let (Some(ast), Some(&m)) = (u.ast(), pkg.module_of.get(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        for n in ast.nodes(root) {
            match ast.kind(n) {
                Some(SyntaxKind::FnDecl) => collect(&ast, unit, m, n, None, None, &mut found),
                Some(SyntaxKind::ImplDecl) => {
                    let ty = inherent_type(&ast, n);
                    for f in ast.nodes(n) {
                        if ast.kind(f) == Some(SyntaxKind::FnDecl) {
                            let key_ty = Some(ty.clone().unwrap_or_default());
                            let before = found.len();
                            collect(&ast, unit, m, f, key_ty, Some(n), &mut found);
                            if ty.is_none()
                                && let Some(last) = found.get_mut(before)
                            {
                                last.keyed = false;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let mut deps = Deprecations::default();
    for f in found.iter().filter(|f| f.keyed) {
        deps.map.insert(f.key.clone(), None);
    }
    let mut checked = Vec::new();
    for f in &found {
        let (Some(u), Some(fi)) = (units.get(f.unit), imports.get(f.unit)) else {
            continue;
        };
        let Some(ast) = u.ast() else { continue };
        let cx = Cx {
            ast: &ast,
            module: f.key.0,
            tables,
            imports: fi,
            units,
            all_imports: imports,
        };
        // Callers reach a function of `impl I for T` through the interface
        // too (operators, bounds, interpolation), where no rename applies,
        // and the impl must keep it (E0230): the whole clause is rejected
        // (ruled by the user, decision MD-1). The scope walk skips it.
        if !f.keyed {
            if let Some(o) = out.get_mut(f.unit) {
                o.push(Diagnostic::error(
                    "name-impl-deprecation-forbidden",
                    ast.span(f.clause),
                    "a function of `impl I for T` cannot be deprecated: callers also reach it \
                     through the interface, where no rename applies",
                ));
            }
            deps.by_decl.insert((f.unit, f.decl), None);
            continue;
        }
        if takes_self(&ast, f.decl) {
            deps.methods.insert(f.key.clone());
        }
        let result = cx.check(f, &deps);
        let kept = result.as_ref().ok().cloned();
        match result {
            Ok(r) => checked.push((f.key.clone(), Some(r))),
            Err(Some(message)) => {
                if let Some(o) = out.get_mut(f.unit) {
                    o.push(Diagnostic::error(
                        "name-deprecated-replacement-invalid",
                        ast.span(f.path),
                        message,
                    ));
                }
            }
            Err(None) => {}
        }
        deps.by_decl.insert((f.unit, f.decl), kept);
    }
    for (k, r) in checked {
        deps.map.insert(k, r);
    }
    deps
}

fn collect(
    ast: &Ast<'_>,
    unit: usize,
    module: usize,
    decl: u32,
    ty: Option<String>,
    imp: Option<u32>,
    found: &mut Vec<Found>,
) {
    let Some(name) = ast.lower(decl) else { return };
    for c in ast.nodes(decl) {
        if ast.kind(c) == Some(SyntaxKind::Clause)
            && ast.has_keyword(c, Keyword::Deprecated)
            && let Some(path) = ast.node_of(c, SyntaxKind::FnPath)
        {
            found.push(Found {
                key: (module, ty.clone(), ast.text(name).to_string()),
                unit,
                decl,
                clause: c,
                path,
                imp,
                keyed: true,
            });
            return;
        }
    }
}

/// E0171's message for a method replaced from outside the package: its
/// call `x.m()` could not be renamed to a method that is known to exist
/// (decision MD-2).
fn not_a_method(written: &str) -> String {
    format!(
        "a method must be replaced by a method of its own type, so that `x.m(…)` renames to \
         `x.g(…)`: `{written}` is not one"
    )
}

/// Whether function `f` takes `self`.
fn takes_self(ast: &Ast<'_>, f: u32) -> bool {
    ast.node_of(f, SyntaxKind::ParamList).is_some_and(|ps| {
        ast.nodes(ps)
            .any(|p| ast.has_keyword(p, Keyword::SelfValue))
    })
}

/// The unqualified type name of `impl T` or `impl I for T`: what `Self`
/// means in its functions.
pub(crate) fn impl_type(ast: &Ast<'_>, imp: u32) -> Option<String> {
    let target = ast
        .nodes(imp)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last()?;
    if ast.kind(target) != Some(SyntaxKind::PathType) || ast.qualifier(target).is_some() {
        return None;
    }
    ast.upper(target).map(|t| ast.text(t).to_string())
}

/// The function a resolved path names.
struct Target2<'a> {
    home: Home,
    ty: Option<String>,
    name: String,
    /// The table entry, for a package function.
    item: Option<(&'a ItemTable, Item)>,
}

struct Cx<'a, 'b> {
    ast: &'b Ast<'a>,
    module: usize,
    tables: &'b [ItemTable],
    imports: &'b FileImports,
    units: &'b [Unit],
    all_imports: &'b [FileImports],
}

impl Cx<'_, '_> {
    /// `Ok(Some)` for a usable replacement, `Err(Some(message))` for E0171,
    /// and `Err(None)` when another diagnostic (E0199) already covers the
    /// path.
    fn check(&self, f: &Found, deps: &Deprecations) -> Result<Replacement, Option<String>> {
        let ast = self.ast;
        let segs: Vec<u32> = ast
            .tokens(f.path)
            .filter(|&t| {
                ast.token(t)
                    .is_some_and(|k| k.kind != TokenKind::Punct(Punct::Dot))
            })
            .collect();
        let written = ast.src.get(ast.span(f.path).range()).unwrap_or_default();
        let is_upper = |t: u32| ast.token(t).is_some_and(|k| k.kind == TokenKind::Upper);
        let (qual, ty, name) = match segs.as_slice() {
            [n] => (None, None, *n),
            [t, n] if is_upper(*t) => (None, Some(*t), *n),
            [q, n] => (Some(*q), None, *n),
            [q, t, n] => (Some(*q), Some(*t), *n),
            _ => return Err(None),
        };
        let name_s = ast.text(name).to_string();
        let ty_s = ty.map(|t| ast.text(t).to_string());
        let method = f.imp.is_some() && takes_self(ast, f.decl);
        let target = match qual {
            None => {
                // The path reads as an expression path would (decision N-26):
                // `f` is a module function, `T.f` an associated function.
                if let Some(t) = &ty_s
                    && !self
                        .tables
                        .get(self.module)
                        .is_some_and(|tb| tb.types.contains_key(t))
                    && std_lib::PRELUDE_TYPES.contains(&t.as_str())
                {
                    if method {
                        return Err(Some(not_a_method(written)));
                    }
                    return Ok(Replacement {
                        home: Home::Prelude,
                        ty: ty_s,
                        name: name_s,
                    });
                }
                let table = self.tables.get(self.module).ok_or(None)?;
                let item = match &ty_s {
                    Some(t) => table.methods.get(t).and_then(|ms| ms.get(&name_s)),
                    None => table.lower.get(&name_s),
                };
                Target2 {
                    home: Home::Module(self.module),
                    ty: ty_s,
                    name: name_s,
                    item: item.map(|&i| (table, i)),
                }
            }
            Some(q) => {
                let imp = self
                    .imports
                    .by_name
                    .get(ast.text(q))
                    .and_then(|&i| self.imports.list.get(i))
                    // Not an import: the scope walk reports E0199.
                    .ok_or(None)?;
                match imp.target {
                    Target::Module(m) => {
                        let table = self.tables.get(m).ok_or(None)?;
                        let item = match &ty_s {
                            Some(t) => table.methods.get(t).and_then(|ms| ms.get(&name_s)),
                            None => table.lower.get(&name_s),
                        };
                        Target2 {
                            home: Home::Module(m),
                            ty: ty_s,
                            name: name_s,
                            item: item.map(|&i| (table, i)),
                        }
                    }
                    Target::Std(_) | Target::Dependency if method => {
                        return Err(Some(not_a_method(written)));
                    }
                    Target::Std(sm) => {
                        let known = !sm.closed || ty_s.is_some() || sm.values.contains(&&*name_s);
                        if !known {
                            return Err(Some(format!(
                                "the replacement `{written}` does not exist: `std.{}` has no \
                                 function `{name_s}`",
                                sm.name
                            )));
                        }
                        return Ok(Replacement {
                            home: Home::Std(sm.name),
                            ty: ty_s,
                            name: name_s,
                        });
                    }
                    Target::Dependency => {
                        return Ok(Replacement {
                            home: Home::Dependency(imp.path.clone()),
                            ty: ty_s,
                            name: name_s,
                        });
                    }
                    Target::Unknown => return Err(None),
                }
            }
        };
        let Some((table, item)) = target.item else {
            return Err(Some(format!(
                "the replacement `{written}` does not name a function{}",
                match &target.ty {
                    Some(t) => format!(" of type `{t}`"),
                    None => String::new(),
                }
            )));
        };
        if !matches!(item.kind, ItemKind::Fn | ItemKind::Foreign) {
            return Err(Some(format!(
                "the replacement `{written}` is a {}, not a function",
                item.kind.noun()
            )));
        }
        // Visible wherever the deprecated function is (decision N-28): a
        // replacement in another module, or one for a `pub` function, is
        // `pub`, and so is the type it belongs to.
        let other_module = target.home != Home::Module(self.module);
        let deprecated_public = self.ast.has_keyword(f.decl, Keyword::Pub);
        let private_type = target
            .ty
            .as_ref()
            .filter(|t| table.types.get(*t).is_some_and(|it| !it.public));
        if other_module && !item.public {
            return Err(Some(format!(
                "the replacement `{written}` is private to its module; mark it `pub`"
            )));
        }
        if deprecated_public && !item.public {
            return Err(Some(format!(
                "`{}` is `pub` but its replacement `{written}` is not, so some callers could not \
                 use the replacement; mark it `pub`",
                f.key.2
            )));
        }
        if let Some(t) = private_type
            && (other_module || deprecated_public)
        {
            return Err(Some(format!(
                "the replacement `{written}` belongs to type `{t}`, which is private to its \
                 module, so some callers could not use it; mark the type `pub`"
            )));
        }
        let deprecated = match target.home {
            Home::Module(m) => deps
                .map
                .contains_key(&(m, target.ty.clone(), target.name.clone())),
            Home::Std(_) | Home::Dependency(_) | Home::Prelude => false,
        };
        if deprecated {
            return Err(Some(format!(
                "the replacement `{written}` is itself deprecated; name a function that is not"
            )));
        }
        // Signature: compared only when both sides resolve.
        let here = sig(
            self.ast,
            f.decl,
            f.imp,
            self.module,
            self.tables,
            self.imports,
        );
        let there = match target.home {
            Home::Module(m) => self.signature_of(item, m),
            Home::Std(_) | Home::Dependency(_) | Home::Prelude => None,
        };
        if let (Some(a), Some(b)) = (here, there)
            && let Some(diff) = differ(&a, &b)
        {
            return Err(Some(format!(
                "the replacement `{written}` must have the same signature: {diff}"
            )));
        }
        Ok(Replacement {
            home: target.home,
            ty: target.ty,
            name: target.name,
        })
    }

    /// The signature of a package function, read from its own file.
    fn signature_of(&self, item: Item, module: usize) -> Option<Sig> {
        let ast = self.units.get(item.unit)?.ast()?;
        let fi = self.all_imports.get(item.unit)?;
        let imp = (item.owner != item.node).then_some(item.owner);
        sig(&ast, item.node, imp, module, self.tables, fi)
    }
}

/// One parameter, as compared.
#[derive(Debug)]
struct ParamSig {
    name: String,
    labeled: bool,
    mode: &'static str,
    ty: String,
    text: String,
}

/// A function signature with every type name resolved (decision N-27).
#[derive(Debug)]
struct Sig {
    tparams: Vec<String>,
    params: Vec<ParamSig>,
    result: String,
    result_text: String,
}

/// The first difference between two signatures, in words.
fn differ(a: &Sig, b: &Sig) -> Option<String> {
    if a.params.len() != b.params.len() {
        return Some(format!(
            "it takes {} parameter(s) where the deprecated function takes {}",
            b.params.len(),
            a.params.len()
        ));
    }
    for (i, (p, q)) in a.params.iter().zip(&b.params).enumerate() {
        let k = i + 1;
        if p.name != q.name {
            return Some(format!("parameter {k} is `{}`, not `{}`", q.name, p.name));
        }
        if p.labeled != q.labeled {
            let side = |l: bool| if l { "labeled" } else { "positional" };
            return Some(format!(
                "`{}` is {} where the deprecated function has it {}",
                q.name,
                side(q.labeled),
                side(p.labeled)
            ));
        }
        if p.mode != q.mode {
            let m = |s: &str| {
                if s.is_empty() {
                    "no mode".to_string()
                } else {
                    format!("`{s}`")
                }
            };
            return Some(format!(
                "`{}` takes {} where the deprecated function has {}",
                q.name,
                m(q.mode),
                m(p.mode)
            ));
        }
        if p.ty != q.ty {
            return Some(format!(
                "`{}` has type `{}` where the deprecated function has `{}`",
                q.name, q.text, p.text
            ));
        }
    }
    if a.result != b.result {
        return Some(format!(
            "it returns `{}` where the deprecated function returns `{}`",
            b.result_text, a.result_text
        ));
    }
    if a.tparams != b.tparams {
        return Some("the type parameters or their bounds differ".to_string());
    }
    None
}

/// Resolves the types of one signature.
struct Canon<'a, 'b> {
    ast: &'b Ast<'a>,
    module: usize,
    tables: &'b [ItemTable],
    imports: &'b FileImports,
    tparams: Vec<String>,
    self_ty: Option<String>,
}

fn sig(
    ast: &Ast<'_>,
    decl: u32,
    imp: Option<u32>,
    module: usize,
    tables: &[ItemTable],
    imports: &FileImports,
) -> Option<Sig> {
    let mut c = Canon {
        ast,
        module,
        tables,
        imports,
        tparams: Vec::new(),
        self_ty: None,
    };
    let mut bounds = Vec::new();
    for owner in [Some(decl), imp].into_iter().flatten() {
        if let Some(tp) = ast.node_of(owner, SyntaxKind::TypeParams) {
            for p in ast.nodes(tp) {
                if let Some(n) = ast.upper(p) {
                    c.tparams.push(ast.text(n).to_string());
                    bounds.push(ast.bounds(p));
                }
            }
        }
    }
    if let Some(i) = imp {
        let t = impl_type(ast, i)?;
        c.self_ty = Some(c.named(&t)?);
    }
    let tparams = bounds
        .iter()
        .map(|bs| {
            let mut v: Vec<String> = bs.iter().map(|b| c.ty(b.node)).collect::<Option<_>>()?;
            v.sort();
            Some(v.join("+"))
        })
        .collect::<Option<Vec<_>>>()?;
    let list = ast.node_of(decl, SyntaxKind::ParamList)?;
    let mut params = Vec::new();
    let mut labeled = false;
    for ch in ast.tree().children(list) {
        match *ch {
            Child::Token(t) => {
                if ast
                    .token(t)
                    .is_some_and(|k| k.kind == TokenKind::Punct(Punct::Semi))
                {
                    labeled = true;
                }
            }
            Child::Node(p) if ast.kind(p) == Some(SyntaxKind::Param) => {
                let mode = if ast.has_keyword(p, Keyword::Mut) {
                    "mut"
                } else if ast.has_keyword(p, Keyword::Take) {
                    "take"
                } else {
                    ""
                };
                if ast.has_keyword(p, Keyword::SelfValue) {
                    params.push(ParamSig {
                        name: "self".into(),
                        labeled,
                        mode,
                        ty: c.self_ty.clone()?,
                        text: "Self".into(),
                    });
                    continue;
                }
                let name = ast.text(ast.lower(p)?).to_string();
                let ty_node = ast
                    .nodes(p)
                    .find(|&n| ast.kind(n).is_some_and(SyntaxKind::is_type))?;
                params.push(ParamSig {
                    name,
                    labeled,
                    mode,
                    ty: c.ty(ty_node)?,
                    text: c.text(ty_node),
                });
            }
            Child::Node(_) => {}
        }
    }
    let (result, result_text) = match ast
        .nodes(decl)
        .find(|&n| ast.kind(n).is_some_and(SyntaxKind::is_type))
    {
        Some(r) => (c.ty(r)?, c.text(r)),
        None => ("()".to_string(), "()".to_string()),
    };
    Some(Sig {
        tparams,
        params,
        result,
        result_text,
    })
}

impl Canon<'_, '_> {
    fn text(&self, n: u32) -> String {
        self.ast
            .src
            .get(self.ast.span(n).range())
            .unwrap_or_default()
            .to_string()
    }

    /// An unqualified type name: a type parameter, a module type, or a
    /// prelude type. `None` when it resolves to nothing.
    fn named(&self, name: &str) -> Option<String> {
        if let Some(i) = self.tparams.iter().position(|p| p == name) {
            return Some(format!("#{i}"));
        }
        if self.tables.get(self.module)?.types.contains_key(name) {
            return Some(format!("{}:{name}", self.module));
        }
        std_lib::PRELUDE_TYPES
            .contains(&name)
            .then(|| name.to_string())
    }

    /// The resolved form of `q.T`: the module `q` imports, and `T`.
    fn qualified(&self, q: u32, t: u32) -> Option<String> {
        let ast = self.ast;
        let imp = self
            .imports
            .by_name
            .get(ast.text(q))
            .and_then(|&i| self.imports.list.get(i))?;
        let name = ast.text(t);
        match imp.target {
            Target::Module(m) => {
                self.tables.get(m)?.types.get(name)?;
                Some(format!("{m}:{name}"))
            }
            Target::Std(sm) => Some(format!("std.{}:{name}", sm.name)),
            Target::Dependency => Some(format!("dep.{}:{name}", ast.text(q))),
            Target::Unknown => None,
        }
    }

    /// The resolved form of a type node, or of a bound with its type
    /// arguments.
    fn ty(&self, n: u32) -> Option<String> {
        let ast = self.ast;
        match ast.kind(n)? {
            SyntaxKind::PathType | SyntaxKind::Bound => {
                let base = match ast.qualifier(n) {
                    Some(q) => self.qualified(q, ast.upper(n)?)?,
                    None if ast.has_keyword(n, Keyword::SelfType) => self.self_ty.clone()?,
                    None => self.named(ast.text(ast.upper(n)?))?,
                };
                match ast.node_of(n, SyntaxKind::TypeArgs) {
                    Some(args) => {
                        let v: Vec<String> =
                            ast.nodes(args).map(|a| self.ty(a)).collect::<Option<_>>()?;
                        Some(format!("{base}<{}>", v.join(",")))
                    }
                    None => Some(base),
                }
            }
            SyntaxKind::UnitType => Some("()".into()),
            SyntaxKind::ParenType => self.ty(ast.nodes(n).next()?),
            SyntaxKind::TupleType => {
                let v: Vec<String> = ast.nodes(n).map(|a| self.ty(a)).collect::<Option<_>>()?;
                Some(format!("({})", v.join(",")))
            }
            SyntaxKind::UnionType => {
                // A union is a set of types (pitfall IMP-10).
                let mut v: Vec<String> = ast.nodes(n).map(|a| self.ty(a)).collect::<Option<_>>()?;
                v.sort();
                v.dedup();
                Some(v.join("|"))
            }
            SyntaxKind::FnType => {
                let mut parts = Vec::new();
                let mut mode = "";
                for ch in ast.tree().children(n) {
                    match *ch {
                        Child::Token(t) => match ast.token(t).map(|k| k.kind) {
                            Some(TokenKind::Keyword(Keyword::Mut)) => mode = "mut ",
                            Some(TokenKind::Keyword(Keyword::Take)) => mode = "take ",
                            _ => {}
                        },
                        Child::Node(a) => {
                            parts.push(format!("{mode}{}", self.ty(a)?));
                            mode = "";
                        }
                    }
                }
                let result = parts.pop()?;
                Some(format!("fn({})->{result}", parts.join(",")))
            }
            _ => None,
        }
    }
}
