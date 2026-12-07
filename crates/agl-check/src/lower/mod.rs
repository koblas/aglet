//! Lowering a package that checks clean to the intermediate form (DOC-SPEC
//! 15, "Pipeline"; design note 028).
//!
//! Lowering reads the syntax, the scope walk's [`Resolved`] (which binding
//! each local name is) and the type pass's [`Facts`] (what each name,
//! member and constructor is, and each literal's type). It is total: what
//! it does not handle, or a node with no fact, becomes an unsupported node
//! that fails the test reaching it. It never guesses.

mod body;
mod codec;
mod mono;

pub(crate) use body::const_value;

use crate::Unit;
use crate::modules::{FileKind, Package};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Env, Facts, Prim, Ty};
use agl_ir::{self as ir, FuncId, Program, Shape, TypeId, TypeInfo};
use agl_syntax::{Child, Punct, SyntaxKind, TokenKind};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// What lowering reads, per package.
pub(crate) struct Input<'a> {
    pub(crate) pkg: &'a Package,
    pub(crate) units: &'a [Unit],
    pub(crate) resolved: &'a [Option<Resolved>],
    pub(crate) facts: &'a [Facts],
    pub(crate) env: &'a Env<'a>,
}

/// The ids lowering gives the package's items.
#[derive(Default)]
struct Ids {
    /// Functions and methods by (unit, `FnDecl` node).
    funcs: HashMap<(usize, u32), FuncId>,
    /// The functions and methods with type parameters, their `impl`'s
    /// included: lowered once per instance (design 034), never as written.
    generic: HashSet<(usize, u32)>,
    /// Each function's and method's name, for its instances.
    names: HashMap<(usize, u32), String>,
    /// Constants by (unit, `ConstDecl` node).
    consts: HashMap<(usize, u32), u32>,
    /// Each constant's declaration, by id.
    const_decls: Vec<ConstDecl>,
    /// Package types by (module, name).
    types: HashMap<(usize, String), TypeId>,
    /// Prelude types by name.
    prelude: HashMap<&'static str, TypeId>,
    /// Std types with a body, by (module, name) (design 037).
    std: HashMap<(&'static str, String), TypeId>,
    /// Std constructors by (module, name): the type and the variant.
    std_ctors: HashMap<(&'static str, String), (TypeId, Option<u32>)>,
    /// What each package refinement's `.of` checks, by (unit, `TypeDecl`
    /// node); absent when it is not built (a bound that is not a literal,
    /// a level below with no check).
    refines: HashMap<(usize, u32), ir::Refine>,
}

/// Where a constant of the program is declared, for a diagnostic about
/// its value.
#[derive(Clone, Debug)]
pub(crate) struct ConstDecl {
    pub(crate) unit: usize,
    /// Its `ConstDecl` node.
    pub(crate) node: u32,
    /// Its name as a diagnostic gives it: `limit`, or `Grid.side` in an
    /// `impl`.
    pub(crate) shown: String,
}

/// Lowers every function, constant and type of the package, and lists its
/// tests (TS-6); with each constant's declaration, by id.
pub(crate) fn program(input: &Input<'_>) -> (Program, Vec<ConstDecl>) {
    let mut prog = Program {
        files: input
            .units
            .iter()
            .map(|u| u.file.name().to_string())
            .collect(),
        ..Program::default()
    };
    let mut ids = Ids::default();
    prelude_types(&mut prog, &mut ids);
    std_types(&mut prog, &mut ids);
    let decls = collect(input, &mut prog, &mut ids);
    destructors(input, &mut prog, &ids, &decls);
    let std_refs = RefCell::new(Vec::new());
    let lambdas = RefCell::new(Vec::new());
    let mono = RefCell::new(mono::Mono::new(
        u32::try_from(prog.funcs.len()).unwrap_or(u32::MAX),
    ));
    let types = prog.types.clone();
    let cx_for = |unit: usize| -> Option<body::Cx<'_>> {
        let u = input.units.get(unit)?;
        Some(body::Cx {
            ast: u.ast()?,
            file: u32::try_from(unit).unwrap_or(u32::MAX),
            source: &u.file,
            res: input.resolved.get(unit).and_then(Option::as_ref),
            facts: input.facts.get(unit),
            ids: &ids,
            prog_types: &types,
            std: &std_refs,
            lambdas: &lambdas,
            env: input.env,
            mono: &mono,
        })
    };
    for d in &decls {
        let Some(cx) = cx_for(d.unit) else {
            continue;
        };
        match d.kind {
            // A generic one runs only as its instances.
            DeclKind::Fn(_) if ids.generic.contains(&(d.unit, d.node)) => {}
            DeclKind::Fn(id) => {
                let f = body::function(&cx, d.node, d.name.clone(), Vec::new());
                if let Some(slot) = prog.funcs.get_mut(id as usize) {
                    *slot = f;
                }
            }
            DeclKind::Const(id) => {
                let c = body::constant(&cx, d.node, d.name.clone());
                if let Some(slot) = prog.consts.get_mut(id as usize) {
                    *slot = c;
                }
            }
        }
    }
    // Each instance a lowered body reached, until none is new.
    loop {
        let next = mono.borrow_mut().queue.pop();
        let Some(p) = next else {
            break;
        };
        let Some(cx) = cx_for(p.unit) else {
            continue;
        };
        let f = body::function(&cx, p.node, p.name, p.map);
        mono.borrow_mut().set(p.id, f);
    }
    let mono = mono.into_inner();
    prog.funcs.extend(mono.funcs);
    prog.type_args = mono.type_args;
    prog.codecs = mono.codecs;
    prog.tests = tests(input, &ids);
    prog.std = std_refs.into_inner();
    prog.lambdas = lambdas.into_inner();
    (prog, ids.const_decls)
}

/// `Option`, `Result` and `Ordering`, which the interpreter builds itself.
fn prelude_types(prog: &mut Program, ids: &mut Ids) {
    let sum = |vs: &[(&str, &[&str])]| {
        Shape::Sum(
            vs.iter()
                .map(|(n, fs)| ir::Variant {
                    name: (*n).to_string(),
                    fields: fs.iter().map(|f| (*f).to_string()).collect(),
                })
                .collect(),
        )
    };
    let all: [(&'static str, Shape); 7] = [
        ("Option", sum(&[("Some", &["value"]), ("None", &[])])),
        ("Result", sum(&[("Ok", &["value"]), ("Err", &["error"])])),
        (
            "Ordering",
            sum(&[("Less", &[]), ("Equal", &[]), ("Greater", &[])]),
        ),
        // DOC-SPEC 9 and 11 (design 037).
        ("Cancelled", sum(&[("Cancelled", &[])])),
        (
            "Trap",
            Shape::Record(
                crate::types::trap_fields()
                    .into_iter()
                    .map(|(f, _)| f)
                    .collect(),
            ),
        ),
        (
            "TrapKind",
            sum(&[
                ("Assertion", &[]),
                ("Contract", &[]),
                ("Todo", &[]),
                ("OutOfMemory", &[]),
                ("StackOverflow", &[]),
                ("Overflow", &[]),
            ]),
        ),
        ("Timed", sum(&[("Finished", &["value"]), ("TimedOut", &[])])),
    ];
    for (name, shape) in all {
        let id = push_type(prog, name.to_string(), shape);
        ids.prelude.insert(name, id);
    }
    let at = |n: &str| ids.prelude.get(n).copied().unwrap_or_default();
    prog.prelude.option = at("Option");
    prog.prelude.result = at("Result");
    prog.prelude.ordering = at("Ordering");
    prog.prelude.cancelled = at("Cancelled");
    prog.prelude.trap = at("Trap");
    prog.prelude.trap_kind = at("TrapKind");
    prog.prelude.timed = at("Timed");
}

/// The std types with a body (design 037): each a type of the program,
/// with its constructors. A value prints with its unqualified name, as a
/// package type's does.
fn std_types(prog: &mut Program, ids: &mut Ids) {
    for b in crate::types::std_sigs::std_bodies() {
        let id = push_type(prog, b.name.clone(), b.shape.clone());
        prog.std_types
            .push((format!("{}.{}", b.module, b.name), id));
        match &b.shape {
            Shape::Sum(vs) => {
                for (i, v) in vs.iter().enumerate() {
                    let i = u32::try_from(i).ok();
                    ids.std_ctors.insert((b.module, v.name.clone()), (id, i));
                }
            }
            _ => {
                ids.std_ctors.insert((b.module, b.name.clone()), (id, None));
            }
        }
        ids.std.insert((b.module, b.name), id);
    }
}

fn push_type(prog: &mut Program, name: String, shape: Shape) -> TypeId {
    let id = u32::try_from(prog.types.len()).unwrap_or(u32::MAX);
    prog.types.push(TypeInfo { name, shape });
    id
}

enum DeclKind {
    Fn(FuncId),
    Const(u32),
}

/// A function or constant to lower once every id is known.
struct Decl {
    unit: usize,
    node: u32,
    name: String,
    kind: DeclKind,
}

/// Gives every type, function and constant its id; fills `prog.types` and
/// placeholder functions and constants.
fn collect(input: &Input<'_>, prog: &mut Program, ids: &mut Ids) -> Vec<Decl> {
    let mut decls = Vec::new();
    for (unit, u) in input.units.iter().enumerate() {
        let (Some(ast), Some(&module)) = (u.ast(), input.pkg.module_of.get(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let mpath = input
            .pkg
            .modules
            .get(module)
            .map_or("", |m| m.path.as_str());
        for item in ast.nodes(root) {
            match ast.kind(item) {
                Some(SyntaxKind::TypeDecl) => {
                    let Some(name) = ast.upper(item).map(|t| ast.text(t).to_string()) else {
                        continue;
                    };
                    if let Some(r) = refinement(input.env, unit, item) {
                        ids.refines.insert((unit, item), r);
                    }
                    let Some(shape) = type_shape(&ast, item) else {
                        continue;
                    };
                    let id = push_type(prog, name.clone(), shape);
                    ids.types.insert((module, name), id);
                }
                Some(SyntaxKind::FnDecl) => {
                    let name = fn_name(&ast, item);
                    if ast.node_of(item, SyntaxKind::TypeParams).is_some() {
                        ids.generic.insert((unit, item));
                    }
                    decls.push(new_fn(prog, ids, unit, item, format!("{mpath}.{name}")));
                }
                // A binding to C: under simulation it runs a stand-in
                // (DOC-SPEC 8, rule 5).
                Some(SyntaxKind::ForeignDecl) if ast.has_keyword(item, agl_syntax::Keyword::Fn) => {
                    let name = fn_name(&ast, item);
                    decls.push(new_fn(prog, ids, unit, item, format!("{mpath}.{name}")));
                }
                // A foreign resource type: its destructors are found once
                // every function has its id.
                Some(SyntaxKind::ForeignDecl)
                    if ast.has_keyword(item, agl_syntax::Keyword::Resource) =>
                {
                    let (Some(name), Some(symbol)) = (
                        ast.upper(item).map(|t| ast.text(t).to_string()),
                        body::foreign_symbol(&ast, item),
                    ) else {
                        continue;
                    };
                    let shape = Shape::Foreign {
                        symbol,
                        destructor: None,
                    };
                    let id = push_type(prog, name.clone(), shape);
                    ids.types.insert((module, name), id);
                }
                Some(SyntaxKind::ConstDecl) => {
                    let name = fn_name(&ast, item);
                    let shown = name.clone();
                    decls.push(new_const(
                        prog,
                        ids,
                        unit,
                        item,
                        format!("{mpath}.{name}"),
                        shown,
                    ));
                }
                Some(SyntaxKind::ImplDecl) => {
                    let owner = impl_owner(&ast, item);
                    let generic_impl = ast.node_of(item, SyntaxKind::TypeParams).is_some();
                    for m in ast.nodes(item) {
                        let shown = format!("{owner}.{}", fn_name(&ast, m));
                        let name = format!("{mpath}.{shown}");
                        match ast.kind(m) {
                            Some(SyntaxKind::FnDecl) => {
                                if generic_impl || ast.node_of(m, SyntaxKind::TypeParams).is_some()
                                {
                                    ids.generic.insert((unit, m));
                                }
                                decls.push(new_fn(prog, ids, unit, m, name));
                            }
                            Some(SyntaxKind::ConstDecl) => {
                                decls.push(new_const(prog, ids, unit, m, name, shown.clone()));
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
    }
    decls
}

/// Fills each foreign resource type's destructor (decision SH-2): the
/// first declared `foreign fn` bound to its symbol whose one parameter has
/// that type. Lowering is per package, so it is the type's package's.
fn destructors(input: &Input<'_>, prog: &mut Program, ids: &Ids, decls: &[Decl]) {
    for d in decls {
        let DeclKind::Fn(func) = d.kind else {
            continue;
        };
        let Some(ast) = input.units.get(d.unit).and_then(Unit::ast) else {
            continue;
        };
        if ast.kind(d.node) != Some(SyntaxKind::ForeignDecl) {
            continue;
        }
        let Some(bound) = body::foreign_symbol(&ast, d.node) else {
            continue;
        };
        let sig = input.env.sig(d.unit, d.node, None);
        let [param] = &sig.params[..] else {
            continue;
        };
        let Ty::Named(Def::Pkg { module, name }, _) = &param.ty else {
            continue;
        };
        let Some(&ty) = ids.types.get(&(*module, name.to_string())) else {
            continue;
        };
        if let Some(TypeInfo {
            shape:
                Shape::Foreign {
                    symbol,
                    destructor: destructor @ None,
                },
            ..
        }) = prog.types.get_mut(ty as usize)
            && *symbol == bound
        {
            *destructor = Some(func);
        }
    }
}

fn new_fn(prog: &mut Program, ids: &mut Ids, unit: usize, node: u32, name: String) -> Decl {
    let id = u32::try_from(prog.funcs.len()).unwrap_or(u32::MAX);
    prog.funcs.push(ir::Func {
        name: name.clone(),
        loc: ir::Loc::default(),
        params: Vec::new(),
        slots: 0,
        body: ir::Expr::Unit,
        unsupported: Some("internal error: a function that was not lowered".into()),
        contract: None,
    });
    ids.funcs.insert((unit, node), id);
    ids.names.insert((unit, node), name.clone());
    Decl {
        unit,
        node,
        name,
        kind: DeclKind::Fn(id),
    }
}

fn new_const(
    prog: &mut Program,
    ids: &mut Ids,
    unit: usize,
    node: u32,
    name: String,
    shown: String,
) -> Decl {
    let id = u32::try_from(prog.consts.len()).unwrap_or(u32::MAX);
    prog.consts.push(ir::Const {
        name: name.clone(),
        loc: ir::Loc::default(),
        slots: 0,
        body: ir::Expr::Unsupported {
            what: "internal error: a constant that was not lowered".into(),
            loc: ir::Loc::default(),
        },
    });
    ids.consts.insert((unit, node), id);
    ids.const_decls.push(ConstDecl { unit, node, shown });
    Decl {
        unit,
        node,
        name,
        kind: DeclKind::Const(id),
    }
}

fn fn_name(ast: &Ast<'_>, n: u32) -> String {
    ast.lower(n)
        .map(|t| ast.text(t).to_string())
        .unwrap_or_default()
}

/// The written target of an `impl`: `Cart` in `impl Cart` and in
/// `impl Show for Cart`.
fn impl_owner(ast: &Ast<'_>, n: u32) -> String {
    ast.nodes(n)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last()
        .and_then(|t| ast.upper(t))
        .map(|t| ast.text(t).to_string())
        .unwrap_or_default()
}

/// What refinement `decl` of `unit`'s `.of` checks: an `in` range on an
/// integer or float type, or a `len` range, with literal bounds, or a
/// `matching` pattern on `String`, met with what its base checks when the
/// base is itself a refinement (decision SR-G, design 278). `None` when a
/// bound is not a literal, a pattern is outside the subset, the form is
/// one DOC-SPEC 12 does not list, or a level below has no check.
pub(crate) fn refinement(env: &Env<'_>, unit: usize, decl: u32) -> Option<ir::Refine> {
    refinement_at(env, unit, decl, 0)
}

/// [`refinement`] at chain depth `depth`, memoised. A `None` found below
/// the top may only be the depth cap, so only the top's is kept.
fn refinement_at(env: &Env<'_>, unit: usize, decl: u32, depth: usize) -> Option<ir::Refine> {
    if let Some(r) = env.refine_memo.borrow().get(&(unit, decl)) {
        return r.clone();
    }
    let r = refinement_uncached(env, unit, decl, depth);
    if r.is_some() || depth == 0 {
        env.refine_memo.borrow_mut().insert((unit, decl), r.clone());
    }
    r
}

fn refinement_uncached(env: &Env<'_>, unit: usize, decl: u32, depth: usize) -> Option<ir::Refine> {
    if depth > crate::types::MAX_DEPTH {
        return None;
    }
    let ast = env.ast(unit)?;
    let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
    let base_node = refine_base(&ast, def)?;
    let base = env.lower(&env.decl_scope(unit, decl), base_node);
    let own = own_refinement(&ast, def, &env.root(&base), Some((env, unit)))?;
    if env.refinement_base(&base).is_none() {
        return Some(own);
    }
    meet(own, check_at(env, &base, depth + 1)?)
}

/// Refinement `decl` of `unit`'s own check alone, not met with what its
/// base checks: how that level is proved when a level below has no check
/// (decision IV-9b). `None` as for [`refinement`], on this level alone.
pub(crate) fn own_check(env: &Env<'_>, unit: usize, decl: u32) -> Option<ir::Refine> {
    let ast = env.ast(unit)?;
    let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
    let base = env.lower(&env.decl_scope(unit, decl), refine_base(&ast, def)?);
    own_refinement(&ast, def, &env.root(&base), Some((env, unit)))
}

/// What refinement type `t`'s `.of` checks; `None` when `t` is no
/// refinement or its check is not built.
pub(crate) fn refinement_of_type(env: &Env<'_>, t: &Ty) -> Option<ir::Refine> {
    check_at(env, t, 0)
}

fn check_at(env: &Env<'_>, t: &Ty, depth: usize) -> Option<ir::Refine> {
    match t {
        Ty::Named(Def::Pkg { module, name }, _) => {
            let (u, d) = env.type_decl(*module, name)?;
            refinement_at(env, u, d, depth)
        }
        Ty::Named(Def::Prelude(n), _) => codec::prelude_refine(n),
        Ty::Named(Def::Std(m, n), _) => env.std.refinement_check(m, n),
        _ => None,
    }
}

/// A refinement bound written as a literal, possibly negated.
pub(crate) enum BoundLit {
    Int(i128),
    Float(f64),
    /// An integer literal too large for any integer type, and whether it
    /// is negated.
    Huge(bool),
    /// Any other literal: its type's name.
    Other(&'static str),
}

/// Bound `n` as a literal; `None` for any other expression (a name or a
/// call, decisions IV-9 and TL-11).
pub(crate) fn bound_literal(ast: &Ast<'_>, n: u32) -> Option<BoundLit> {
    match ast.kind(n)? {
        SyntaxKind::StringLit => Some(BoundLit::Other("String")),
        SyntaxKind::ParenExpr => bound_literal(ast, ast.nodes(n).next()?),
        SyntaxKind::Literal
            if ast
                .tokens(n)
                .next()
                .and_then(|t| ast.token(t))
                .is_some_and(|k| matches!(k.kind, TokenKind::Keyword(_))) =>
        {
            Some(BoundLit::Other("Bool"))
        }
        _ => Some(match number(ast, n, false) {
            Some(Num::Int(v)) => BoundLit::Int(v),
            Some(Num::Float(v)) => BoundLit::Float(v),
            None => BoundLit::Huge(huge_int(ast, n, false)?),
        }),
    }
}

/// Whether `n`, an integer literal that did not parse, is negated; `None`
/// when `n` is no integer literal.
fn huge_int(ast: &Ast<'_>, n: u32, negated: bool) -> Option<bool> {
    match ast.kind(n)? {
        SyntaxKind::PrefixExpr => {
            let minus = ast
                .tokens(n)
                .any(|t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Minus)));
            minus
                .then(|| huge_int(ast, ast.nodes(n).next()?, !negated))
                .flatten()
        }
        SyntaxKind::Literal => {
            let t = ast.tokens(n).next()?;
            (ast.token(t)?.kind == TokenKind::Int).then_some(negated)
        }
        _ => None,
    }
}

/// What std refinement `decl`'s `.of` checks, read from its syntax alone:
/// its base must be a primitive written by name (the std refines no
/// refinement).
pub(crate) fn std_refinement(ast: &Ast<'_>, decl: u32) -> Option<ir::Refine> {
    let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
    let base = refine_base(ast, def)?;
    if ast.kind(base) != Some(SyntaxKind::PathType) || ast.qualifier(base).is_some() {
        return None;
    }
    let root = Prim::from_name(ast.text(ast.upper(base)?)).map_or(Ty::Unknown, Ty::Prim);
    own_refinement(ast, def, &root, None)
}

/// What a refinement bound folds to (decision TL-11b).
enum Fold {
    /// The number it stands for.
    Value(Num),
    /// A constant it passes through holds a literal that does not fit
    /// the constant's declared type: that error is the root cause.
    Misfit,
    /// No known value (IV-9, TL-11c): a computed initializer, a name that
    /// is no constant, or a cycle of constants (E0260's).
    Unknown,
}

/// Folds bound `n` of a refinement declared in `unit` (decision TL-11b):
/// a literal, possibly negated, through parentheses, as [`number`] reads
/// it with `float`; or, for a name of a package constant or a path
/// `Type.name` to an `impl` constant, its initializer, read in the
/// constant's own unit, through at most [`crate::types::MAX_DEPTH`]
/// constants. A literal reached through constants is read by its own
/// token and must fit each one's declared type's root, an integer within
/// its range.
fn bound_fold(env: &Env<'_>, unit: usize, n: u32, float: bool) -> Fold {
    let (mut u, mut n) = (unit, n);
    let mut roots: Vec<Ty> = Vec::new();
    for _ in 0..=crate::types::MAX_DEPTH {
        let Some(ast) = env.ast(u) else {
            return Fold::Unknown;
        };
        while ast.kind(n) == Some(SyntaxKind::ParenExpr) {
            match ast.nodes(n).next() {
                Some(inner) => n = inner,
                None => return Fold::Unknown,
            }
        }
        let item = env
            .module_of(u)
            .and_then(|m| crate::types::consts::bound_item(env, &ast, m, n));
        match item {
            Some(it) if it.kind == crate::items::ItemKind::Const => {
                roots.push(env.root(&env.const_type(it)));
                match env.ast(it.unit).and_then(|a| const_value(&a, it.node)) {
                    Some(v) => (u, n) = (it.unit, v),
                    None => return Fold::Unknown,
                }
            }
            _ if roots.is_empty() => {
                return number(&ast, n, float).map_or(Fold::Unknown, Fold::Value);
            }
            _ => {
                let v = match bound_literal(&ast, n) {
                    None => return Fold::Unknown,
                    Some(BoundLit::Int(v)) => Num::Int(v),
                    Some(BoundLit::Float(v)) => Num::Float(v),
                    Some(BoundLit::Huge(_) | BoundLit::Other(_)) => return Fold::Misfit,
                };
                let fits = |root: &Ty| match (root, v) {
                    (Ty::Prim(p), Num::Int(v)) => {
                        p.int_range().is_some_and(|(lo, hi)| (lo..=hi).contains(&v))
                    }
                    (Ty::Prim(p), Num::Float(_)) => p.is_float(),
                    _ => false,
                };
                return if roots.iter().all(fits) {
                    Fold::Value(v)
                } else {
                    Fold::Misfit
                };
            }
        }
    }
    Fold::Unknown
}

/// Bound `n` of a refinement declared in `unit`, folded ([`bound_fold`]),
/// when it has a value.
fn bound_value(env: &Env<'_>, unit: usize, n: u32, float: bool) -> Option<Num> {
    match bound_fold(env, unit, n, float) {
        Fold::Value(v) => Some(v),
        Fold::Misfit | Fold::Unknown => None,
    }
}

/// Integer bound `n` of a refinement declared in `unit`, folded
/// ([`bound_fold`]).
pub(crate) fn bound_int(env: &Env<'_>, unit: usize, n: u32) -> Option<i128> {
    bound_value(env, unit, n, false)?.int()
}

/// A bound that is not a literal, folded ([`bound_fold`]).
pub(crate) enum Folded {
    /// The literal it stands for.
    Lit(BoundLit),
    /// A constant it reads has an error of its own, the root cause: the
    /// bound is bad, with no diagnostic of its own.
    Misfit,
    /// No known value (IV-9).
    Unknown,
}

/// Bound `n` of a refinement declared in `unit` that is not a literal,
/// folded through the constants it names ([`bound_fold`]); `float` for a
/// `Float` base.
pub(crate) fn folded_bound(env: &Env<'_>, unit: usize, n: u32, float: bool) -> Folded {
    match bound_fold(env, unit, n, float) {
        Fold::Value(Num::Int(v)) => Folded::Lit(BoundLit::Int(v)),
        Fold::Value(Num::Float(v)) => Folded::Lit(BoundLit::Float(v)),
        Fold::Misfit => Folded::Misfit,
        Fold::Unknown => Folded::Unknown,
    }
}

/// The low and high bound nodes of `Range` `range`, and whether it is
/// `..=`.
pub(crate) fn range_ends(ast: &Ast<'_>, range: u32) -> (Option<u32>, Option<u32>, bool) {
    let (mut low, mut high, mut dots, mut inclusive) = (None, None, false, false);
    for c in ast.children(range) {
        match c {
            Child::Token(t) => match ast.token(*t).map(|k| k.kind) {
                Some(TokenKind::Punct(Punct::DotDot)) => dots = true,
                Some(TokenKind::Punct(Punct::DotDotEq)) => (dots, inclusive) = (true, true),
                _ => {}
            },
            Child::Node(n) if dots => high = Some(*n),
            Child::Node(n) => low = Some(*n),
        }
    }
    (low, high, inclusive)
}

/// The base type node of `RefineDef` `def`.
pub(crate) fn refine_base(ast: &Ast<'_>, def: u32) -> Option<u32> {
    ast.nodes(def)
        .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
}

/// The decoded text of `StringLit` `n`, plain or block; `None` for one
/// with a placeholder.
pub(crate) fn plain_string(ast: &Ast<'_>, n: u32) -> Option<String> {
    if ast.kind(n)? != SyntaxKind::StringLit || ast.node_of(n, SyntaxKind::Interp).is_some() {
        return None;
    }
    let mut text = String::new();
    for t in ast.tokens(n) {
        let tok = ast.token(t)?;
        match tok.kind {
            TokenKind::StrStart(_) | TokenKind::StrEnd => {}
            TokenKind::StrPart => {
                text.push_str(tok.value.as_deref().unwrap_or_else(|| ast.text(t)))
            }
            _ => return None,
        }
    }
    Some(text)
}

/// Whether `RefineDef` `def` is a `matching` refinement.
pub(crate) fn is_matching(ast: &Ast<'_>, def: u32) -> bool {
    ast.tokens(def).any(|t| ast.text(t) == "matching")
}

/// A level's own check, `RefineDef` `def` over root type `root`. With
/// `consts`, the env and the declaring unit, a bound naming a constant is
/// folded ([`bound_value`]); without, only a literal is read.
fn own_refinement(
    ast: &Ast<'_>,
    def: u32,
    root: &Ty,
    consts: Option<(&Env<'_>, usize)>,
) -> Option<ir::Refine> {
    let bound = |n: u32, float: bool| match consts {
        Some((env, unit)) => bound_value(env, unit, n, float),
        None => number(ast, n, float),
    };
    if is_matching(ast, def) {
        if !matches!(root, Ty::Prim(Prim::String)) {
            return None;
        }
        // A pattern outside the subset is E0702 at the declaration.
        let text = plain_string(ast, ast.node_of(def, SyntaxKind::StringLit)?)?;
        let pattern = ir::pattern::Pattern::parse(&text).ok()?;
        return Some(ir::Refine::Matching {
            patterns: vec![std::sync::Arc::new(pattern)],
            low: None,
            high: None,
        });
    }
    let range = ast.node_of(def, SyntaxKind::Range)?;
    let (low, high, inclusive) = range_ends(ast, range);
    let len = ast.tokens(def).any(|t| ast.text(t) == "len");
    let prim = match root {
        Ty::Prim(p) => Some(*p),
        _ => None,
    };
    // `len` on a number is a form DOC-SPEC 12 does not list (IV-9).
    if len && prim.is_some_and(|p| !matches!(p, Prim::String | Prim::Bytes)) {
        return None;
    }
    if !len && prim.is_some_and(Prim::is_float) {
        let low = low.map_or(Some(None), |n| bound(n, true).map(Some))?;
        let high = high.map_or(Some(None), |n| bound(n, true).map(Some))?;
        return Some(ir::Refine::Float {
            low: low.map(Num::float),
            high: high.map(Num::float),
            high_inclusive: inclusive,
        });
    }
    if !len && !prim.is_some_and(Prim::is_int) {
        return None;
    }
    let low = low.map_or(Some(None), |n| bound(n, false).map(Some))?;
    let high = high.map_or(Some(None), |n| bound(n, false).map(Some))?;
    let low = low.and_then(Num::int);
    let high = match high.and_then(Num::int) {
        Some(h) if !inclusive => Some(h.checked_sub(1)?),
        h => h,
    };
    Some(if len {
        ir::Refine::Len { low, high }
    } else {
        ir::Refine::Int { low, high }
    })
}

/// Both checks at once, when they are of one kind: the higher low bound
/// and the lower high bound (decision SR-G). A `matching` check met with
/// another, or with a `len` range, keeps every pattern and meets the
/// lengths (design 278).
fn meet(a: ir::Refine, b: ir::Refine) -> Option<ir::Refine> {
    fn lower<T: PartialOrd>(x: Option<T>, y: Option<T>) -> Option<T> {
        match (x, y) {
            (Some(x), Some(y)) => Some(if y < x { y } else { x }),
            (x, y) => x.or(y),
        }
    }
    fn higher<T: PartialOrd>(x: Option<T>, y: Option<T>) -> Option<T> {
        match (x, y) {
            (Some(x), Some(y)) => Some(if y > x { y } else { x }),
            (x, y) => x.or(y),
        }
    }
    match (a, b) {
        (ir::Refine::Int { low, high }, ir::Refine::Int { low: l, high: h }) => {
            Some(ir::Refine::Int {
                low: higher(low, l),
                high: lower(high, h),
            })
        }
        (ir::Refine::Len { low, high }, ir::Refine::Len { low: l, high: h }) => {
            Some(ir::Refine::Len {
                low: higher(low, l),
                high: lower(high, h),
            })
        }
        (
            ir::Refine::Matching {
                mut patterns,
                low,
                high,
            },
            ir::Refine::Matching {
                patterns: more,
                low: l,
                high: h,
            },
        ) => {
            patterns.extend(more);
            Some(ir::Refine::Matching {
                patterns,
                low: higher(low, l),
                high: lower(high, h),
            })
        }
        (
            ir::Refine::Matching {
                patterns,
                low,
                high,
            },
            ir::Refine::Len { low: l, high: h },
        )
        | (
            ir::Refine::Len { low: l, high: h },
            ir::Refine::Matching {
                patterns,
                low,
                high,
            },
        ) => Some(ir::Refine::Matching {
            patterns,
            low: higher(low, l),
            high: lower(high, h),
        }),
        (
            ir::Refine::Float {
                low,
                high,
                high_inclusive,
            },
            ir::Refine::Float {
                low: l,
                high: h,
                high_inclusive: hi,
            },
        ) => {
            // The tighter high bound keeps its own `..=`; at a tie, `..=`
            // holds only when both have it.
            let high_inclusive = match (high, h) {
                (Some(x), Some(y)) if x < y => high_inclusive,
                (Some(x), Some(y)) if y < x => hi,
                (Some(_), Some(_)) => high_inclusive && hi,
                (Some(_), None) => high_inclusive,
                (None, _) => hi,
            };
            Some(ir::Refine::Float {
                low: higher(low, l),
                high: lower(high, h),
                high_inclusive,
            })
        }
        _ => None,
    }
}

/// A literal bound.
#[derive(Clone, Copy)]
enum Num {
    Int(i128),
    Float(f64),
}

impl Num {
    fn int(self) -> Option<i128> {
        match self {
            Num::Int(n) => Some(n),
            Num::Float(_) => None,
        }
    }

    #[allow(clippy::cast_precision_loss)]
    fn float(self) -> f64 {
        match self {
            Num::Int(n) => n as f64,
            Num::Float(f) => f,
        }
    }
}

/// A literal number, with an optional leading `-`; `None` for any other
/// expression (a constant bound is not built).
fn number(ast: &Ast<'_>, n: u32, float: bool) -> Option<Num> {
    match ast.kind(n)? {
        SyntaxKind::PrefixExpr => {
            let minus = ast
                .tokens(n)
                .any(|t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Minus)));
            let inner = ast.nodes(n).next()?;
            match (minus, number(ast, inner, float)?) {
                (true, Num::Int(v)) => Some(Num::Int(-v)),
                (true, Num::Float(v)) => Some(Num::Float(-v)),
                _ => None,
            }
        }
        SyntaxKind::Literal => {
            let t = ast.tokens(n).next()?;
            let tok = ast.token(t)?;
            let text = tok
                .value
                .clone()
                .unwrap_or_else(|| ast.text(t).to_string())
                .replace('_', "");
            match tok.kind {
                TokenKind::Int if float => Some(Num::Float(text.parse().ok()?)),
                TokenKind::Int => Some(Num::Int(body::parse_int(&text)?)),
                TokenKind::Float => Some(Num::Float(text.parse().ok()?)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// A record's, newtype's or sum's shape. A refinement has no constructor
/// of its own (its values are its base type's), so it has none.
fn type_shape(ast: &Ast<'_>, decl: u32) -> Option<Shape> {
    let fields = |n: u32| -> Vec<String> {
        ast.nodes(n)
            .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
            .map(|f| fn_name(ast, f))
            .collect()
    };
    if let Some(r) = ast.node_of(decl, SyntaxKind::RecordDef) {
        return Some(Shape::Record(fields(r)));
    }
    if ast.node_of(decl, SyntaxKind::NewtypeDef).is_some() {
        return Some(Shape::Newtype);
    }
    let sum = ast.node_of(decl, SyntaxKind::SumDef)?;
    Some(Shape::Sum(
        ast.nodes(sum)
            .filter(|&v| ast.kind(v) == Some(SyntaxKind::Variant))
            .map(|v| ir::Variant {
                name: ast
                    .upper(v)
                    .map(|t| ast.text(t).to_string())
                    .unwrap_or_default(),
                fields: fields(v),
            })
            .collect(),
    ))
}

/// The test functions (TS-6, TN-1): in a unit test, spec or integration
/// file; top-level, named `test_…` and shaped like a test. By path, then
/// source order. The runner leaves integration tests out unless asked
/// (TN-D1).
fn tests(input: &Input<'_>, ids: &Ids) -> Vec<ir::TestFn> {
    let mut out = Vec::new();
    for (unit, u) in input.units.iter().enumerate() {
        let kind = input.pkg.kind.get(unit).copied();
        if !matches!(
            kind,
            Some(FileKind::UnitTest | FileKind::Spec | FileKind::Integration)
        ) {
            continue;
        }
        let (Some(ast), Some(&module)) = (u.ast(), input.pkg.module_of.get(unit)) else {
            continue;
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let mpath = input
            .pkg
            .modules
            .get(module)
            .map_or("", |m| m.path.as_str());
        for f in ast.nodes(root) {
            if ast.kind(f) != Some(SyntaxKind::FnDecl) || !crate::test_fns::is_test(&ast, f) {
                continue;
            }
            if let Some(&func) = ids.funcs.get(&(unit, f)) {
                out.push(ir::TestFn {
                    name: format!("{mpath}.{}", fn_name(&ast, f)),
                    func,
                    integration: kind == Some(FileKind::Integration),
                });
            }
        }
    }
    out
}
