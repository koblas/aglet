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
use crate::types::{Env, Facts, TEST};
use agl_ir::{self as ir, FuncId, Program, Shape, TypeId, TypeInfo};
use agl_syntax::{Child, Keyword, Punct, SyntaxKind, TokenKind};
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
    /// node); absent when it is not built (`matching`, a bound that is not
    /// a literal, a refined refinement).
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
                ["kind", "message", "location", "trace"]
                    .iter()
                    .map(|f| (*f).to_string())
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
                    if let Some(r) = refinement(&ast, item) {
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

/// What refinement `decl`'s `.of` checks: an `in` range on an integer or
/// float type, or a `len` range, with literal bounds.
pub(crate) fn refinement(ast: &Ast<'_>, decl: u32) -> Option<ir::Refine> {
    let def = ast.node_of(decl, SyntaxKind::RefineDef)?;
    let base = ast
        .nodes(def)
        .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))?;
    if ast.kind(base) != Some(SyntaxKind::PathType) || ast.qualifier(base).is_some() {
        return None;
    }
    let base = ast.text(ast.upper(base)?);
    let range = ast.node_of(def, SyntaxKind::Range)?;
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
    let len = ast.tokens(def).any(|t| ast.text(t) == "len");
    let float = matches!(base, "Float" | "Float32");
    if float && !len {
        let low = low.map_or(Some(None), |n| number(ast, n, true).map(Some))?;
        let high = high.map_or(Some(None), |n| number(ast, n, true).map(Some))?;
        return Some(ir::Refine::Float {
            low: low.map(Num::float),
            high: high.map(Num::float),
            high_inclusive: inclusive,
        });
    }
    let ints = [
        "Int", "Int8", "Int16", "Int32", "UInt8", "UInt16", "UInt32", "UInt64",
    ];
    if !len && !ints.contains(&base) {
        return None;
    }
    let low = low.map_or(Some(None), |n| number(ast, n, false).map(Some))?;
    let high = high.map_or(Some(None), |n| number(ast, n, false).map(Some))?;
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

/// The test functions (TS-6): in a unit test or spec file, never an
/// integration one; top-level, not `pub`, no type parameters, exactly one
/// parameter, positional, of type `Test`; returning `()` or a
/// `Result<(), E>`. By path, then source order.
fn tests(input: &Input<'_>, ids: &Ids) -> Vec<ir::TestFn> {
    let mut out = Vec::new();
    for (unit, u) in input.units.iter().enumerate() {
        let kind = input.pkg.kind.get(unit).copied();
        if !matches!(kind, Some(FileKind::UnitTest | FileKind::Spec)) {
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
            if ast.kind(f) != Some(SyntaxKind::FnDecl) || !is_test(&ast, f) {
                continue;
            }
            if let Some(&func) = ids.funcs.get(&(unit, f)) {
                out.push(ir::TestFn {
                    name: format!("{mpath}.{}", fn_name(&ast, f)),
                    func,
                });
            }
        }
    }
    out
}

fn is_test(ast: &Ast<'_>, f: u32) -> bool {
    if ast.has_keyword(f, Keyword::Pub) || ast.node_of(f, SyntaxKind::TypeParams).is_some() {
        return false;
    }
    let Some(list) = ast.node_of(f, SyntaxKind::ParamList) else {
        return false;
    };
    let labeled = ast.tokens(list).any(|t| {
        ast.token(t)
            .is_some_and(|k| k.kind == agl_syntax::TokenKind::Punct(agl_syntax::Punct::Semi))
    });
    let params: Vec<u32> = ast
        .nodes(list)
        .filter(|&p| ast.kind(p) == Some(SyntaxKind::Param))
        .collect();
    let [p] = params.as_slice() else {
        return false;
    };
    if labeled || ast.has_keyword(*p, Keyword::Mut) || ast.has_keyword(*p, Keyword::Take) {
        return false;
    }
    let is_test_type = ast
        .node_of(*p, SyntaxKind::PathType)
        .is_some_and(|t| plain_type(ast, t, TEST));
    if !is_test_type {
        return false;
    }
    // The result: none, or `Result<(), E>`.
    let result = ast
        .nodes(f)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .last();
    match result {
        None => true,
        Some(r) => {
            plain_type(ast, r, "Result")
                && ast
                    .type_args(r)
                    .first()
                    .is_some_and(|&a| ast.kind(a) == Some(SyntaxKind::UnitType))
        }
    }
}

/// Whether type node `t` is the unqualified prelude type `name`. The
/// prelude names cannot be declared again (E0196), so the name decides.
fn plain_type(ast: &Ast<'_>, t: u32, name: &str) -> bool {
    ast.kind(t) == Some(SyntaxKind::PathType)
        && ast.qualifier(t).is_none()
        && ast.upper(t).is_some_and(|u| ast.text(u) == name)
}
