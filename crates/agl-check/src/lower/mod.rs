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
mod contracts;
mod laws;
mod mono;
mod valty;

pub(crate) use body::const_value;

use crate::Unit;
use crate::modules::{FileKind, Package};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Env, Facts, Prim, Ty};
use agl_ir::{self as ir, FuncId, Program, Shape, TypeId, TypeInfo};
use agl_syntax::{Child, Keyword, Punct, Span, SyntaxKind, TokenKind};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

/// Which run-time checks lowering puts in the program (DOC-SPEC 12; design
/// 956). One that [`Checks::Release`] leaves out is one no proof rests on: the
/// checker takes no fact from a clause or from an invariant. A rule that comes
/// to read a clause as a fact must keep that clause's check here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Checks {
    /// Every one: `agl run`, `agl test` and a plain `agl build`.
    All,
    /// `agl build --release`: of the clauses, only `requires` of a `pub`
    /// function and the invariant of a `pub` type; a decode checks each type.
    Release,
}

impl Checks {
    /// Whether the clause of `decl`, `requires` of a function or the invariant
    /// of a type, is checked. The word on the declaration decides, in every
    /// package (decisions RL-1, RL-4).
    fn keeps(self, ast: &Ast<'_>, decl: u32) -> bool {
        self == Checks::All || ast.has_keyword(decl, Keyword::Pub)
    }
}

/// What lowering reads, per package.
pub(crate) struct Input<'a> {
    pub(crate) pkg: &'a Package,
    pub(crate) units: &'a [Unit],
    pub(crate) resolved: &'a [Option<Resolved>],
    pub(crate) facts: &'a [Facts],
    pub(crate) env: &'a Env<'a>,
    /// Lower the package for its test run: its law tests too (LT-7).
    pub(crate) tests: bool,
    pub(crate) checks: Checks,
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
    let (prog, decls, _) = lower(input, false);
    (prog, decls)
}

/// Whether std member `owner.name` is a JSON codec: `json.encode`,
/// `json.decode` or `http.json`, each at its type argument `T`.
pub(super) fn is_json_codec(owner: &str, name: &str) -> bool {
    matches!(
        (owner, name),
        ("json", "encode" | "decode") | ("http", "json")
    )
}

/// The type of every JSON codec the package's shipped code uses
/// (`json.encode`, `json.decode`, `http.json`; design 167, API-14): the
/// roots of the `wire` block. Two sources, in order:
///
/// - the settled type of each codec lowered, each instance of a generic
///   included, so a bound settled through a generic, an `impl`, dispatch
///   or a function value counts. Only shipped units' bodies are lowered,
///   so a use reached only from a test or `spec/` file, or a shipped
///   generic instantiated only there, is not one; contract, law and
///   `t.forall` codecs are not either;
/// - the checker's `T` at each codec named in a shipped unit's code (not a
///   doc example's), type parameters and all, so a generic that encodes a
///   type of its own counts though nothing instantiates it.
pub(crate) fn json_roots(input: &Input<'_>) -> Vec<Ty> {
    let mut roots = lower(input, true).2;
    for (u, facts) in input.facts.iter().enumerate() {
        if !shipped(input, u) {
            continue;
        }
        let mut at: Vec<(u32, Ty)> = facts
            .std
            .iter()
            .filter(|(_, s)| is_json_codec(s.owner, &s.name))
            .filter_map(|(n, _)| {
                let ps = facts.targs.get(n)?;
                let (_, t) = ps.iter().find(|(p, _)| &*p.name == "T")?;
                Some((*n, t.clone()))
            })
            .collect();
        // In source order, so the roots do not hang on a map's order.
        at.sort_by_key(|(n, _)| *n);
        roots.extend(at.into_iter().map(|(_, t)| t));
    }
    roots
}

/// Whether unit `u` is a shipped file of the package as written, not a
/// test or `spec/` file or a doc example's synthetic unit.
fn shipped(input: &Input<'_>, u: usize) -> bool {
    input.pkg.kind.get(u) == Some(&FileKind::Shipped)
        && input.units.get(u).is_some_and(|u| u.synthetic.is_none())
}

/// [`program`], and with `shipped_only` the JSON codec roots for
/// [`json_roots`]. With `shipped_only`, only the bodies of shipped units
/// and the instances they reach are lowered, and the [`Program`] is left
/// unfinished (no instance, codec, test, contract or law test is moved
/// into it): only the roots are meant to be read. Without it the roots
/// are not collected and come back empty.
fn lower(input: &Input<'_>, shipped_only: bool) -> (Program, Vec<ConstDecl>, Vec<Ty>) {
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
    field_tys(input, &mut prog, &ids);
    laws::register(input, &mut ids);
    destructors(input, &mut prog, &ids, &decls);
    let std_refs = RefCell::new(Vec::new());
    let lambdas = RefCell::new(Vec::new());
    let mono = RefCell::new(mono::Mono::new(
        u32::try_from(prog.funcs.len()).unwrap_or(u32::MAX),
    ));
    if shipped_only {
        mono.borrow_mut().json_roots = Some(Vec::new());
    }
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
            checks: input.checks,
        })
    };
    for d in &decls {
        if shipped_only && !shipped(input, d.unit) {
            continue;
        }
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
                let ty = input.env.const_type_at(d.unit, d.node);
                let c = body::constant(&cx, d.node, d.name.clone(), &ty);
                if let Some(slot) = prog.consts.get_mut(id as usize) {
                    *slot = c;
                }
            }
        }
    }
    // Each instance a lowered body reached, until none is new.
    let drain = || loop {
        let next = mono.borrow_mut().queue.pop();
        let Some(p) = next else {
            break;
        };
        let Some(cx) = cx_for(p.unit) else {
            continue;
        };
        let f = match p.role {
            mono::Role::Decl => body::function(&cx, p.node, p.name, p.map),
            role => body::record_fn(&cx, p.node, role, p.name, p.map),
        };
        mono.borrow_mut().set(p.id, f);
    };
    // Before the drain: showing `main`'s error may reach instances.
    let main = (!shipped_only)
        .then(|| entry(input, &cx_for, &ids))
        .flatten();
    drain();
    if shipped_only {
        let roots = mono.into_inner().json_roots.unwrap_or_default();
        return (prog, ids.const_decls, roots);
    }
    // The generic instances the package uses are known only now, and
    // what the laws' own bodies reach does not count (LT-1).
    let law_tests = if input.tests {
        let used = laws::used_instances(input, &mono.borrow());
        let law_tests = laws::law_tests(input, &cx_for, &used);
        drain();
        law_tests
    } else {
        Vec::new()
    };
    let contract_tests = contracts::contract_tests(input, &ids, &cx_for);
    // A codec first made here may need the invariant of its type.
    drain();
    let mono = mono.into_inner();
    prog.funcs.extend(mono.funcs);
    prog.main = main.map(|(func, show)| {
        let show_err = u32::try_from(prog.funcs.len()).unwrap_or(u32::MAX);
        prog.funcs.push(show);
        ir::Main { func, show_err }
    });
    prog.type_args = mono.type_args;
    prog.type_arg_tys = mono.type_arg_tys;
    prog.codecs = mono.codecs;
    prog.tests = tests(input, &ids);
    prog.contract_tests = contract_tests;
    prog.law_tests = law_tests;
    prog.std = std_refs.into_inner();
    prog.lambdas = lambdas.into_inner();
    (prog, ids.const_decls, Vec::new())
}

/// The root package's entry point (DOC-SPEC 3): the root module's `pub fn
/// main` in a shipped file, and the function that shows its error.
fn entry<'a>(
    input: &Input<'_>,
    cx_for: &dyn Fn(usize) -> Option<body::Cx<'a>>,
    ids: &Ids,
) -> Option<(FuncId, ir::Func)> {
    (0..input.units.len()).find_map(|unit| {
        let root = input.units.get(unit).is_some_and(|u| u.package == 0);
        if !root || !shipped(input, unit) {
            return None;
        }
        let (f, err) = crate::types::main_entry(input.env, unit)?;
        let func = *ids.funcs.get(&(unit, f))?;
        let cx = cx_for(unit)?;
        let func = match body::main_over_io(&cx, f, func) {
            Some(made) => cx.mono.borrow_mut().add(made),
            None => func,
        };
        Some((func, body::show_err(&cx, f, &err)))
    })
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
    linked_types(prog, ids);
}

/// The types of `std.collections` (design 939): opaque in the language, so
/// they have no constructor, and records in the program.
///
/// An entry of a `Slots` is `(generation, prev, next, item)`; the live ones
/// are chained from `first` to `last` in order of insertion, and the free
/// ones from `free` by `next`. -1 ends a chain, and a free entry's `prev`
/// is -2. Item `i` of a `Deque` is in cell `head + i` of `ring`, less its
/// length when that is past its end; every other cell is `None`. A `Heap`
/// is its items in the order they leave, storage of its own (design 998).
///
/// An entry of an `Lru` is `(hash, same, prev, next, item)`; `prev` and
/// `next` chain the live ones from the one used longest ago to the latest,
/// and the free ones are as those of a `Slots`. `index` gives the first
/// entry of each hash of a key, and `same` the next one of that hash.
///
/// A `SortedMap` and a `SortedSet` are the tree they hold (design 961).
fn linked_types(prog: &mut Program, ids: &mut Ids) {
    let int = || ir::ValTy::Int(ir::IntTy::Int);
    let (p0, p1) = (|| ir::ValTy::Param(0), || ir::ValTy::Param(1));
    let option = prog.prelude.option;
    let optional = |t| ir::ValTy::Named {
        ty: option,
        args: vec![t],
    };
    // The tree of `agl-rt`'s `tree.rs`, each entry a key and a value or an
    // item alone: what the sorted types are made of.
    let tree_map = |k, v| ir::ValTy::TreeMap(Box::new(k), Box::new(v));
    let tree_set = |t| ir::ValTy::TreeSet(Box::new(t));
    let item = optional(p0());
    let pair = ir::ValTy::Tuple(vec![p0(), p1()]);
    let used = ir::ValTy::Tuple(vec![int(), int(), int(), int(), optional(pair)]);
    let ring = ir::ValTy::List(Box::new(item.clone()));
    let entry = ir::ValTy::Tuple(vec![int(), int(), int(), item]);
    let entries = ir::ValTy::List(Box::new(entry));
    for (name, fields) in [
        ("Id", vec![("slot", int()), ("generation", int())]),
        (
            "Slots",
            vec![
                ("entries", entries),
                ("first", int()),
                ("last", int()),
                ("free", int()),
                ("len", int()),
            ],
        ),
        (
            "Deque",
            vec![("ring", ring), ("head", int()), ("len", int())],
        ),
        ("Heap", vec![("items", ir::ValTy::Heap(Box::new(p0())))]),
        ("SortedMap", vec![("entries", tree_map(p0(), p1()))]),
        ("SortedSet", vec![("items", tree_set(p0()))]),
        (
            "Lru",
            vec![
                ("entries", ir::ValTy::List(Box::new(used))),
                ("index", tree_map(int(), int())),
                ("first", int()),
                ("last", int()),
                ("free", int()),
                ("len", int()),
                ("capacity", int()),
                ("seed", int()),
            ],
        ),
    ] {
        let (names, tys) = fields.into_iter().map(|(n, t)| (n.to_string(), t)).unzip();
        let id = push_type(prog, name.to_string(), Shape::Record(names));
        if let Some(t) = prog.types.get_mut(id as usize) {
            t.field_tys = vec![tys];
        }
        prog.std_types.push((format!("collections.{name}"), id));
        ids.std.insert(("collections", name.to_string()), id);
    }
}

fn push_type(prog: &mut Program, name: String, shape: Shape) -> TypeId {
    let id = u32::try_from(prog.types.len()).unwrap_or(u32::MAX);
    prog.types.push(TypeInfo {
        name,
        shape,
        field_tys: Vec::new(),
    });
    id
}

/// Fills [`TypeInfo::field_tys`] of the prelude's sums and every package
/// or std type with a body (designs 707, 712).
fn field_tys(input: &Input<'_>, prog: &mut Program, ids: &Ids) {
    let p = |n| vec![ir::ValTy::Param(n)];
    for (name, id) in &ids.prelude {
        let tys = match *name {
            "Option" | "Timed" => vec![p(0), vec![]],
            "Result" => vec![p(0), p(1)],
            "Cancelled" => vec![vec![]],
            "Ordering" => vec![vec![]; 3],
            "TrapKind" => vec![vec![]; 6],
            // DOC-SPEC 9's order, as `Shape::Record` above names them.
            "Trap" => {
                let Some(kind) = ids.prelude.get("TrapKind") else {
                    continue;
                };
                vec![vec![
                    ir::ValTy::Named {
                        ty: *kind,
                        args: Vec::new(),
                    },
                    ir::ValTy::Str,
                    ir::ValTy::Str,
                    ir::ValTy::List(Box::new(ir::ValTy::Str)),
                ]]
            }
            _ => continue,
        };
        if let Some(t) = prog.types.get_mut(*id as usize) {
            t.field_tys = tys;
        }
    }
    for ((module, name), id) in &ids.types {
        let Some(t) = prog.types.get_mut(*id as usize) else {
            continue;
        };
        if let Some((unit, decl)) = input.env.part_decl(*module, name)
            && let (made, tparams) = input.env.decl_type(*module, unit, decl)
            && input.env.is_iface_type(&made)
        {
            let parts = input.env.iface_fields(&made).unwrap_or_default();
            let one = |(_, ft): &(String, Ty)| valty::val_ty(ids, input.env, ft, &tparams);
            t.field_tys = vec![parts.iter().map(one).collect()];
            continue;
        }
        let ctors: Vec<&str> = match &t.shape {
            Shape::Record(_) | Shape::Newtype => vec![name.as_str()],
            Shape::Sum(vs) => vs.iter().map(|v| v.name.as_str()).collect(),
            Shape::Foreign { .. } => continue,
        };
        let def = Def::Pkg {
            module: *module,
            name: name.as_str().into(),
        };
        let mut all = Vec::new();
        for c in ctors {
            let Some(ctor) = input.env.pkg_ctor(*module, c) else {
                all.clear();
                break;
            };
            let mut tys: Vec<ir::ValTy> = ctor
                .fields
                .iter()
                .map(|(_, ft)| valty::val_ty(ids, input.env, ft, &ctor.tparams))
                .collect();
            // The scope `type_shape` adds.
            if input
                .env
                .capability_type(&Ty::Named(def.clone(), Vec::new()))
            {
                tys.push(ir::ValTy::Io);
            }
            all.push(tys);
        }
        t.field_tys = all;
    }
    for ((module, _), id) in &ids.std {
        let Some(t) = prog.types.get_mut(*id as usize) else {
            continue;
        };
        // `linked_types` gave its types theirs: no constructor lists them.
        if !t.field_tys.is_empty() {
            continue;
        }
        let ctors: Vec<&str> = match &t.shape {
            Shape::Record(_) | Shape::Newtype => vec![t.name.as_str()],
            Shape::Sum(vs) => vs.iter().map(|v| v.name.as_str()).collect(),
            Shape::Foreign { .. } => continue,
        };
        let mut all = Vec::new();
        for c in ctors {
            let Some(ctor) = input.env.std_ctor(module, c) else {
                all.clear();
                break;
            };
            all.push(
                ctor.fields
                    .iter()
                    .map(|(_, ft)| valty::val_ty(ids, input.env, ft, &[]))
                    .collect(),
            );
        }
        t.field_tys = all;
    }
}

/// The accessor of a capability's scope, and the field of a capability
/// type that holds it.
const SCOPE: &str = "scope";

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
                // The record of its functions (decision IF-2).
                Some(SyntaxKind::InterfaceDecl) => {
                    let Some(name) = ast.upper(item).map(|t| ast.text(t).to_string()) else {
                        continue;
                    };
                    let iface = Def::Pkg {
                        module,
                        name: name.as_str().into(),
                    };
                    if input.env.iface_value(&iface).is_err() {
                        continue;
                    }
                    let shape = Shape::Record(input.env.iface_fn_names(&iface));
                    let id = push_type(prog, name.clone(), shape);
                    ids.types.insert((module, name), id);
                }
                Some(SyntaxKind::FnDecl) => {
                    let name = member_name(&ast, item);
                    let owned = (ast.owner(item))
                        .is_some_and(|o| ast.node_of(o, SyntaxKind::TypeParams).is_some());
                    if owned || ast.node_of(item, SyntaxKind::TypeParams).is_some() {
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
                    let name = member_name(&ast, item);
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
                _ => {}
            }
        }
    }
    decls
}

/// Fills each foreign resource type's destructor (decision SH-2): the
/// first declared `foreign fn` bound to its symbol whose one parameter has
/// that type, among those of the type's own package (DOC-SPEC 8, rule 5):
/// another package binding the same symbol does not make it.
fn destructors(input: &Input<'_>, prog: &mut Program, ids: &Ids, decls: &[Decl]) {
    for d in decls {
        let DeclKind::Fn(func) = d.kind else {
            continue;
        };
        let Some(unit) = input.units.get(d.unit) else {
            continue;
        };
        let Some(ast) = unit.ast() else {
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
        if input.pkg.modules.get(*module).map(|m| m.package) != Some(unit.package) {
            continue;
        }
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
        types: None,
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
        types: None,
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

/// The interface's name token in `impl I for T` node `n`: its first type.
pub(crate) fn impl_iface(ast: &Ast<'_>, n: u32) -> Option<u32> {
    ast.nodes(n)
        .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .and_then(|t| ast.upper(t))
}

/// The name of item `n` after its type's, when it has one: `Cart.total`.
fn member_name(ast: &Ast<'_>, n: u32) -> String {
    let name = fn_name(ast, n);
    match ast.owner_name(n) {
        Some(owner) => format!("{owner}.{name}"),
        None => name,
    }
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

/// Whether refinement type `t`'s `.of` is built: its check lowers, for a
/// package refinement or a prelude one. A std refinement has no `.of`
/// call to lower.
pub(crate) fn of_built(env: &Env<'_>, t: &Ty) -> bool {
    match t {
        Ty::Named(Def::Pkg { module, name }, _) => env
            .type_decl(*module, name)
            .is_some_and(|(u, d)| refinement(env, u, d).is_some()),
        Ty::Named(Def::Prelude(n), _) => codec::prelude_refine(n).is_some(),
        _ => false,
    }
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

/// At most this many expression nodes are read folding one bound,
/// through every constant it reaches.
const FOLD_LIMIT: usize = 1024;

/// What a refinement bound folds to (decisions TL-11b, TL-11f).
enum Fold {
    /// The number it stands for.
    Value(Num),
    /// A type error in the bound itself, its root cause.
    Bad(Fault),
    /// A constant it passes through has an error of its own (a literal or
    /// constant of another type, a zero divisor, a value outside its
    /// type): that error is the root cause.
    Misfit,
    /// No known value (IV-9, TL-11c): a call, a name that is no constant,
    /// a form outside the folded subset, or a cycle of constants.
    Unknown,
}

/// Why a refinement bound has no value, reported at the bound (decision
/// TL-11f).
pub(crate) enum Fault {
    /// A literal of another type than the bound's (E0200): the literal's
    /// type, and a hint to append (`: write `1.0``) or nothing.
    Mismatch(Span, &'static str, String),
    /// An integer literal too large for any integer type where an integer
    /// is wanted (E0201).
    Huge(Span),
    /// A constant or a `P.max_value` of another type (E0200): what is
    /// written, and its type.
    Named(Span, String, Ty),
    /// A divisor that is zero (E0710).
    ZeroDivisor(Span),
    /// A value past the `i128` the bound is computed in (E0201), at the
    /// whole bound: it lies past every integer type.
    Overflow(Span),
    /// A float literal, as written, that rounds to an infinity at root
    /// `Prim` (E0201, BK-90): the literal is the root cause, wherever in
    /// the bound it stands.
    Outside(Span, String, Prim),
    /// A float literal past the range of root `Prim` in a bound of the
    /// other float root that reads a constant of `Prim`, so is a `Prim`:
    /// a `Float32` bound reading a `Float` constant (E0201, BK-91), or a
    /// `Float` bound reading only `Float32` constants (BK-95).
    OutsideRead(Span, String, Prim),
    /// A `Float32` constant in a bound, of either float root, that reads a
    /// `Float` constant, so is a `Float` (E0200, BK-91, BK-94): what is
    /// written.
    Narrower(Span, String),
}

/// Where an expression is folded: its unit, the root type its value has,
/// whether it is a constant's initializer (whose values must each lie in
/// `want`), how many constants were passed through to reach it, whether
/// it is a `Float32` bound folded at `Float` because it reads a `Float`
/// constant (BK-91), whether it is a `Float` bound folded at `Float32`
/// because it reads only `Float32` constants (BK-95), and whether the
/// bound, of either float root, reads a `Float` constant, so is a `Float`
/// expression (BK-91, #827).
#[derive(Clone, Copy)]
struct FoldAt {
    unit: usize,
    want: Prim,
    inner: bool,
    hops: usize,
    for_float32: bool,
    narrowed: bool,
    reads_float: bool,
}

/// One step of [`bound_fold`]'s explicit stack.
enum Step {
    /// Fold expression node `n`.
    Eval(u32, FoldAt),
    /// Negate the value on top.
    Neg(FoldAt),
    /// Apply binary operator `op` to the two values on top; `rhs` is the
    /// right operand's node, for a zero divisor's span.
    Bin(Punct, u32, FoldAt),
    /// Apply integer method `Method` to the receiver and its arguments,
    /// the values on top, the receiver deepest.
    Method(Method, FoldAt),
    /// Keep the value on top as the folded initializer of the constant
    /// declared at this unit and node.
    Keep((usize, u32)),
    /// Note a `Float32` constant read in a `Float32` bound that reads a
    /// `Float` constant: the bound's fault if it folds (BK-91).
    Narrower(Fault),
}

/// An integer method a bound folds through (DOC-SPEC 4, decision TL-11g).
#[derive(Clone, Copy)]
enum Method {
    Min,
    Max,
    Abs,
    Clamp,
}

impl Method {
    /// The method a call written `name(labels)` is, in the std shape
    /// only: `min`/`max` with one unlabelled argument, `abs` with none,
    /// `clamp` with `low:` then `high:`.
    fn of(name: &str, labels: &[Option<&str>]) -> Option<Method> {
        match (name, labels) {
            ("min", [None]) => Some(Method::Min),
            ("max", [None]) => Some(Method::Max),
            ("abs", []) => Some(Method::Abs),
            ("clamp", [Some("low"), Some("high")]) => Some(Method::Clamp),
            _ => None,
        }
    }

    /// The method on receiver `x` and arguments `args`, over `i128`:
    /// `clamp` as `max(low, min(x, high))`, as the native computes it.
    /// `None` when the result leaves the `i128` or the arity is wrong.
    fn apply(self, x: i128, args: &[i128]) -> Option<i128> {
        match (self, args) {
            (Method::Min, [o]) => Some(x.min(*o)),
            (Method::Max, [o]) => Some(x.max(*o)),
            (Method::Abs, []) => x.checked_abs(),
            (Method::Clamp, [low, high]) => Some((*low).max(x.min(*high))),
            _ => None,
        }
    }
}

/// A constant's folded initializer, kept for the rest of one fold so
/// that each constant is read once (a doubling chain stays linear).
#[derive(Clone, Copy)]
enum Held {
    Value(Num),
    Misfit,
    Unknown,
}

impl Held {
    /// An initializer's fold, which is never [`Fold::Bad`]: inside a
    /// constant a failure is the constant's own.
    fn of(f: &Fold) -> Held {
        match f {
            Fold::Value(v) => Held::Value(*v),
            Fold::Misfit => Held::Misfit,
            Fold::Bad(_) | Fold::Unknown => Held::Unknown,
        }
    }

    fn fold(self) -> Fold {
        match self {
            Held::Value(v) => Fold::Value(v),
            Held::Misfit => Fold::Misfit,
            Held::Unknown => Fold::Unknown,
        }
    }
}

/// Whether a value of root `root` may stand where `want` is expected.
fn same_root(want: Prim, root: Prim) -> bool {
    want == root || (want.is_float() && root.is_float())
}

/// Folds bound `n` of a refinement declared in `unit`, whose values have
/// root type `want` (an `Int` for a `len` bound), as DOC-SPEC 4 types it
/// (decision TL-11f): literals of `want`'s kind, negation, parentheses,
/// `+ - *` and, on integers, `/` and `%` (truncating, `%` taking the
/// dividend's sign); constants by name, `Type.name` or `module.name`,
/// whose declared root must be `want` and whose initializers fold in
/// their own units at their own roots; and `P.min_value`/`P.max_value`
/// for an integer primitive `P` that is `want`. The bound is computed
/// over the mathematical integers, in `i128`; inside a constant's
/// initializer every value must lie in the constant's root.
///
/// A `Float32` bound that reads a `Float` constant is a `Float`
/// expression (BK-91): folded at `Float`, a step past `Float`'s range kept
/// as an infinity, then rounded once to binary32. A `Float` bound that
/// reads `Float32` constants and no `Float` one is a `Float32` expression
/// (BK-95): folded at `Float32`, its value widened exactly.
fn bound_fold(env: &Env<'_>, unit: usize, n: u32, want: Prim) -> Fold {
    let Some(ast) = env.ast(unit) else {
        return Fold::Unknown;
    };
    let top = ast.span(n);
    let reads_float = want.is_float() && reads_float_constant(env, &ast, unit, n);
    let root = bound_expr_root(env, &ast, unit, n, want);
    let mut work = vec![Step::Eval(
        n,
        FoldAt {
            unit,
            want: root,
            inner: false,
            hops: 0,
            for_float32: want == Prim::Float32 && root == Prim::Float,
            narrowed: want == Prim::Float && root == Prim::Float32,
            reads_float,
        },
    )];
    let mut vals: Vec<Fold> = Vec::new();
    let mut held: HashMap<(usize, u32), Held> = HashMap::new();
    let mut budget = FOLD_LIMIT;
    let mut narrower = None;
    while let Some(step) = work.pop() {
        match step {
            Step::Narrower(fault) => {
                narrower.get_or_insert(fault);
            }
            Step::Keep(key) => {
                if let Some(v) = vals.last() {
                    held.insert(key, Held::of(v));
                }
            }
            Step::Eval(n, at) => {
                if budget == 0 {
                    return Fold::Unknown;
                }
                budget -= 1;
                match fold_node(env, n, at, &held, &mut work) {
                    Some(Next::Leaf(v)) => vals.push(v),
                    Some(Next::Pushed) => {}
                    None => vals.push(Fold::Unknown),
                }
            }
            Step::Neg(at) => {
                let v = vals.pop().unwrap_or(Fold::Unknown);
                vals.push(match v {
                    Fold::Value(Num::Int(v)) => int_result(v.checked_neg(), at, top),
                    Fold::Value(Num::Float(v)) => Fold::Value(Num::Float(-v)),
                    other => other,
                });
            }
            Step::Bin(op, rhs, at) => {
                let r = vals.pop().unwrap_or(Fold::Unknown);
                let l = vals.pop().unwrap_or(Fold::Unknown);
                vals.push(apply(env, op, l, r, rhs, at, top));
            }
            Step::Method(m, at) => {
                let arity = match m {
                    Method::Abs => 0,
                    Method::Min | Method::Max => 1,
                    Method::Clamp => 2,
                };
                let from = vals.len().saturating_sub(arity + 1);
                let operands = vals.split_off(from);
                vals.push(call_method(m, operands, at, top));
            }
        }
    }
    match (vals.pop(), narrower) {
        // A `Float32` constant in a `Float` expression is a type error;
        // in a bound that does not fold, the type pass reports it.
        (Some(Fold::Value(_)), Some(fault)) => Fold::Bad(fault),
        // A `Float` value read as a `Float32` bound is rounded once.
        (Some(Fold::Value(Num::Float(v))), None) if want == Prim::Float32 => {
            Fold::Value(Num::Float(float32_bound(&ast, n, v)))
        }
        (v, _) => v.unwrap_or(Fold::Unknown),
    }
}

/// The root bound `n` of `unit`, of a refinement over root `want`, is
/// folded at, as DOC-SPEC 4 types the expression: a `Float32` bound that
/// reads a `Float` constant is a `Float` (BK-91), and a `Float` bound that
/// reads a `Float32` constant and no `Float` one is a `Float32` (BK-95).
/// Any other bound is folded at `want`.
pub(crate) fn bound_expr_root(
    env: &Env<'_>,
    ast: &Ast<'_>,
    unit: usize,
    n: u32,
    want: Prim,
) -> Prim {
    match want {
        Prim::Float32 if reads_float_constant(env, ast, unit, n) => Prim::Float,
        Prim::Float
            if !reads_float_constant(env, ast, unit, n)
                && reads_constant_of(env, ast, unit, n, Prim::Float32) =>
        {
            Prim::Float32
        }
        _ => want,
    }
}

/// Whether bound `n` of `unit` reads, by name, `Type.name`, `module.name`
/// or `std_module.name`, a constant whose root is `Float` (BK-91).
pub(crate) fn reads_float_constant(env: &Env<'_>, ast: &Ast<'_>, unit: usize, n: u32) -> bool {
    reads_constant_of(env, ast, unit, n, Prim::Float)
}

/// Whether bound `n` of `unit` reads, by name, `Type.name`, `module.name`
/// or `std_module.name`, a constant whose root is `root`. Only the bound's
/// own nodes are walked, not the initializers of what it reads.
fn reads_constant_of(env: &Env<'_>, ast: &Ast<'_>, unit: usize, n: u32, root: Prim) -> bool {
    // Must over-approximate the fold's node kinds: it walks every one.
    let mut stack = vec![n];
    while let Some(n) = stack.pop() {
        if crate::types::consts::bound_std_constant(env, ast, unit, n)
            .is_some_and(|t| *t == Ty::Prim(root))
        {
            return true;
        }
        if matches!(
            ast.kind(n),
            Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
        ) && let Some(it) = crate::types::consts::bound_item(env, ast, unit, n)
        {
            if it.kind == crate::items::ItemKind::Const
                && env.root(&env.const_type(it)) == Ty::Prim(root)
            {
                return true;
            }
            // A path to some other item: nothing below it is a constant.
            continue;
        }
        stack.extend(ast.nodes(n));
    }
    false
}

/// Bound `n`, worth `v` as a `Float`, as a `Float32` bound: a literal's
/// text rounded once to binary32 (BK-89), any other bound `v` rounded.
/// One past binary32's range rounds to an infinity, which the bound check
/// rejects (BK-90).
pub(crate) fn float32_bound(ast: &Ast<'_>, n: u32, v: f64) -> f64 {
    float32_literal(ast, n).unwrap_or_else(|| to_float32(v))
}

/// The text of number literal token `t`, `_` separators dropped.
pub(crate) fn literal_text(ast: &Ast<'_>, t: u32) -> Option<String> {
    let tok = ast.token(t)?;
    let text = tok.value.as_deref().unwrap_or_else(|| ast.text(t));
    Some(text.replace('_', ""))
}

/// `v` rounded to the nearest binary32, widened back (exactly).
fn to_float32(v: f64) -> f64 {
    // reason: rounding to binary32 is the point; a value past its range
    // becomes an infinity, which callers handle.
    #[allow(clippy::cast_possible_truncation)]
    let r = v as f32;
    f64::from(r)
}

/// Literal `n`, possibly negated or parenthesised, read as a `Float32`:
/// its text rounded once to binary32 (never twice through binary64),
/// widened. `None` for any other expression.
pub(crate) fn float32_literal(ast: &Ast<'_>, n: u32) -> Option<f64> {
    match ast.kind(n)? {
        SyntaxKind::ParenExpr => float32_literal(ast, ast.nodes(n).next()?),
        SyntaxKind::PrefixExpr => {
            let minus = ast
                .tokens(n)
                .any(|t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Minus)));
            if !minus {
                return None;
            }
            Some(-float32_literal(ast, ast.nodes(n).next()?)?)
        }
        SyntaxKind::Literal => {
            let t = ast.tokens(n).next()?;
            let tok = ast.token(t)?;
            if !matches!(tok.kind, TokenKind::Float | TokenKind::Int) {
                return None;
            }
            literal_text(ast, t)?.parse::<f32>().ok().map(f64::from)
        }
        _ => None,
    }
}

/// Method `m` on folded `operands`, the receiver first. A failing operand
/// wins, the first `Bad` from the left, then a `Misfit`; a `Float`
/// operand, or a missing one, gives `Unknown` (decision TL-11g).
fn call_method(m: Method, operands: Vec<Fold>, at: FoldAt, top: Span) -> Fold {
    let mut ints = Vec::with_capacity(operands.len());
    let mut misfit = false;
    let mut unknown = false;
    for f in operands {
        match f {
            Fold::Bad(_) => return f,
            Fold::Misfit => misfit = true,
            Fold::Value(Num::Int(v)) => ints.push(v),
            Fold::Value(Num::Float(_)) | Fold::Unknown => unknown = true,
        }
    }
    if misfit {
        return Fold::Misfit;
    }
    let Some((&x, args)) = ints.split_first().filter(|_| !unknown) else {
        return Fold::Unknown;
    };
    int_result(m.apply(x, args), at, top)
}

/// An integer result `v` at `at`: `None` when it left the `i128`. Inside
/// a constant's initializer it must lie in the constant's root.
fn int_result(v: Option<i128>, at: FoldAt, top: Span) -> Fold {
    match v {
        Some(v)
            if !at.inner
                || at
                    .want
                    .int_range()
                    .is_some_and(|(lo, hi)| (lo..=hi).contains(&v)) =>
        {
            Fold::Value(Num::Int(v))
        }
        None if !at.inner => Fold::Bad(Fault::Overflow(top)),
        _ => Fold::Misfit,
    }
}

/// Operator `op` on folded operands `l` and `r`. A failing operand wins,
/// the left first; `rhs` is the right operand's node.
fn apply(env: &Env<'_>, op: Punct, l: Fold, r: Fold, rhs: u32, at: FoldAt, top: Span) -> Fold {
    let (a, b) = match (l, r) {
        (Fold::Value(a), Fold::Value(b)) => (a, b),
        (l @ Fold::Bad(_), _) => return l,
        (_, r @ Fold::Bad(_)) => return r,
        (Fold::Misfit, _) | (_, Fold::Misfit) => return Fold::Misfit,
        _ => return Fold::Unknown,
    };
    match (a, b) {
        (Num::Int(a), Num::Int(b)) => {
            if matches!(op, Punct::Slash | Punct::Percent) && b == 0 {
                if at.inner {
                    return Fold::Misfit;
                }
                let span = env.ast(at.unit).map_or(top, |ast| ast.span(rhs));
                return Fold::Bad(Fault::ZeroDivisor(span));
            }
            let v = match op {
                Punct::Plus => a.checked_add(b),
                Punct::Minus => a.checked_sub(b),
                Punct::Star => a.checked_mul(b),
                Punct::Slash => a.checked_div(b),
                Punct::Percent => a.checked_rem(b),
                _ => return Fold::Unknown,
            };
            int_result(v, at, top)
        }
        (Num::Float(a), Num::Float(b)) => {
            // At `Float32` each operand and each step is rounded to
            // binary32, as `agl run` evaluates it (BK-89); one rounding of
            // the exact binary64 result is the binary32 result.
            let round = |v: f64| {
                if at.want == Prim::Float32 {
                    to_float32(v)
                } else {
                    v
                }
            };
            let (a, b) = (round(a), round(b));
            // `Float` `/` is not folded (IV-9).
            let v = round(match op {
                Punct::Plus => a + b,
                Punct::Minus => a - b,
                Punct::Star => a * b,
                _ => return Fold::Unknown,
            });
            // A `Float32` step keeps an infinity or NaN, as `agl run`
            // computes it, for the bound check to reject (BK-90), as does
            // a `Float` step of a `Float32` bound (BK-91); a `Float` one
            // is not folded (TL-11f).
            if v.is_finite() || at.want == Prim::Float32 || at.for_float32 {
                Fold::Value(Num::Float(v))
            } else {
                Fold::Unknown
            }
        }
        _ => Fold::Unknown,
    }
}

/// What [`fold_node`] did with a node.
enum Next {
    /// A leaf: its value.
    Leaf(Fold),
    /// The steps that fold it are on the stack.
    Pushed,
}

/// Folds node `n` at `at`: a leaf's value, or the steps that fold it
/// pushed onto `work`. `None` is a node with no value ([`Fold::Unknown`]);
/// nothing is pushed then.
fn fold_node(
    env: &Env<'_>,
    n: u32,
    at: FoldAt,
    held: &HashMap<(usize, u32), Held>,
    work: &mut Vec<Step>,
) -> Option<Next> {
    let ast = env.ast(at.unit)?;
    // A failure in the bound itself is reported there; inside a constant
    // the type pass reports it at the constant.
    let bad = |fault: Fault| {
        Some(Next::Leaf(if at.inner {
            Fold::Misfit
        } else {
            Fold::Bad(fault)
        }))
    };
    let unknown = Some(Next::Leaf(Fold::Unknown));
    match ast.kind(n)? {
        SyntaxKind::ParenExpr => {
            work.push(Step::Eval(ast.nodes(n).next()?, at));
            Some(Next::Pushed)
        }
        SyntaxKind::PrefixExpr => {
            let minus = ast
                .tokens(n)
                .any(|t| ast.token(t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Minus)));
            let inner = ast.nodes(n).next()?;
            if !minus {
                return unknown;
            }
            // A negated literal is one literal: `-128` is an `Int8`.
            if ast.kind(inner) == Some(SyntaxKind::Literal) {
                return literal(&ast, n, at, bad);
            }
            work.push(Step::Neg(at));
            work.push(Step::Eval(inner, at));
            Some(Next::Pushed)
        }
        SyntaxKind::BinExpr => {
            let op = ast.tokens(n).find_map(|t| match ast.token(t)?.kind {
                TokenKind::Punct(p) => Some(p),
                _ => None,
            });
            let Some(
                op @ (Punct::Plus | Punct::Minus | Punct::Star | Punct::Slash | Punct::Percent),
            ) = op
            else {
                return unknown;
            };
            let mut kids = ast.nodes(n);
            let (Some(l), Some(r)) = (kids.next(), kids.next()) else {
                return unknown;
            };
            work.push(Step::Bin(op, r, at));
            work.push(Step::Eval(r, at));
            work.push(Step::Eval(l, at));
            Some(Next::Pushed)
        }
        SyntaxKind::Literal | SyntaxKind::StringLit => literal(&ast, n, at, bad),
        SyntaxKind::CallExpr => {
            let Some((m, recv, args)) = method_call(&ast, n) else {
                return unknown;
            };
            // A user type's `min` may return the bound's type: such a call
            // is typed, not folded (decision SR-G2b).
            if let Some(it) = crate::types::consts::bound_item(env, &ast, at.unit, recv)
                && it.kind == crate::items::ItemKind::Const
                && !matches!(env.root(&env.const_type(it)), Ty::Prim(p) if p.is_int() || p.is_float())
            {
                return unknown;
            }
            work.push(Step::Method(m, at));
            for &a in args.iter().rev() {
                work.push(Step::Eval(a, at));
            }
            work.push(Step::Eval(recv, at));
            Some(Next::Pushed)
        }
        SyntaxKind::NameExpr | SyntaxKind::FieldExpr => {
            let item = crate::types::consts::bound_item(env, &ast, at.unit, n);
            if let Some(it) = item {
                if it.kind != crate::items::ItemKind::Const {
                    return unknown;
                }
                let t = env.const_type(it);
                let root = match env.root(&t) {
                    Ty::Unknown => return unknown,
                    // No implicit widening in a `Float` expression
                    // (BK-91): a fault only if the bound folds, so its
                    // value is still folded. Inside a `Float` constant's
                    // initializer the type pass reports it.
                    Ty::Prim(Prim::Float32) if at.reads_float && at.want == Prim::Float => {
                        let fault = Fault::Narrower(ast.span(n), ast.one_line(ast.span(n)));
                        if at.inner {
                            return bad(fault);
                        }
                        work.push(Step::Narrower(fault));
                        Prim::Float32
                    }
                    Ty::Prim(p) if same_root(at.want, p) => p,
                    _ => {
                        let text = ast.one_line(ast.span(n));
                        return bad(Fault::Named(ast.span(n), text, t));
                    }
                };
                let key = (it.unit, it.node);
                if let Some(held) = held.get(&key) {
                    return Some(Next::Leaf(held.fold()));
                }
                if at.hops >= crate::types::MAX_DEPTH {
                    return unknown;
                }
                let v = env.ast(it.unit).and_then(|a| const_value(&a, it.node))?;
                work.push(Step::Keep(key));
                work.push(Step::Eval(
                    v,
                    FoldAt {
                        unit: it.unit,
                        want: root,
                        inner: true,
                        hops: at.hops + 1,
                        for_float32: at.for_float32,
                        narrowed: false,
                        reads_float: at.reads_float,
                    },
                ));
                return Some(Next::Pushed);
            }
            let Some((p, v)) = prim_end(env, &ast, at.unit, n) else {
                return unknown;
            };
            if p != at.want {
                let text = ast.one_line(ast.span(n));
                return bad(Fault::Named(ast.span(n), text, Ty::Prim(p)));
            }
            Some(Next::Leaf(Fold::Value(Num::Int(v))))
        }
        _ => unknown,
    }
}

/// Call `n` as an integer method a bound folds through: the method, the
/// receiver node and the argument expressions in order. `None` for any
/// other call, a std method in another shape included.
fn method_call(ast: &Ast<'_>, n: u32) -> Option<(Method, u32, Vec<u32>)> {
    let mut kids = ast.nodes(n);
    let (callee, list) = (kids.next()?, kids.next()?);
    if kids.next().is_some()
        || ast.kind(callee)? != SyntaxKind::FieldExpr
        || ast.kind(list)? != SyntaxKind::ArgList
    {
        return None;
    }
    let mut recv = ast.nodes(callee);
    let r = recv.next()?;
    if recv.next().is_some() || ast.tokens(callee).count() != 2 {
        return None;
    }
    let mut labels = Vec::new();
    let mut args = Vec::new();
    for a in ast.nodes(list) {
        let mut parts = ast.nodes(a);
        let (Some(e), None) = (parts.next(), parts.next()) else {
            return None;
        };
        let toks: Vec<u32> = ast.tokens(a).collect();
        let label = match toks.as_slice() {
            [] => None,
            [l, c]
                if ast.token(*l).map(|t| t.kind) == Some(TokenKind::Lower)
                    && ast.token(*c).map(|t| t.kind) == Some(TokenKind::Punct(Punct::Colon)) =>
            {
                Some(ast.text(*l))
            }
            _ => return None,
        };
        labels.push(label);
        args.push(e);
    }
    let m = Method::of(ast.text(ast.lower(callee)?), &labels)?;
    Some((m, r, args))
}

/// `P.min_value` or `P.max_value` at node `n` of `unit`, `P` an integer
/// primitive no type of the module shadows: `P` and the value.
fn prim_end(env: &Env<'_>, ast: &Ast<'_>, unit: usize, n: u32) -> Option<(Prim, i128)> {
    if ast.kind(n)? != SyntaxKind::FieldExpr {
        return None;
    }
    let q = ast
        .nodes(n)
        .next()
        .filter(|&q| ast.kind(q) == Some(SyntaxKind::NameExpr))?;
    let name = ast.text(ast.upper(q)?);
    let table = env.table(env.module_of(unit)?)?;
    if table.types.contains_key(name) || table.dropped.contains(name) {
        return None;
    }
    let p = Prim::from_name(name)?;
    let (lo, hi) = p.int_range()?;
    match ast.text(ast.lower(n)?) {
        "min_value" => Some((p, lo)),
        "max_value" => Some((p, hi)),
        _ => None,
    }
}

/// Literal `n` (possibly negated) folded at `at`: an integer literal only
/// where an integer is wanted, a float one only where a float is (INV-8).
fn literal(ast: &Ast<'_>, n: u32, at: FoldAt, bad: impl Fn(Fault) -> Option<Next>) -> Option<Next> {
    let span = ast.span(n);
    let v = match (bound_literal(ast, n)?, at.want.is_float()) {
        (BoundLit::Int(v), false) => {
            let fits = at
                .want
                .int_range()
                .is_some_and(|(lo, hi)| (lo..=hi).contains(&v));
            if at.inner && !fits {
                Fold::Misfit
            } else {
                Fold::Value(Num::Int(v))
            }
        }
        // A `Float32` bound is the literal's text rounded once to
        // binary32, as `agl run` reads it (BK-89); one past binary32's
        // range is an infinity: the literal is the bound's fault, reported
        // at the literal however it is negated, parenthesised or combined
        // (BK-90). Inside a constant's initializer the constant's own
        // literal check reports it instead (`bad` gives a misfit).
        (BoundLit::Float(v), true) if at.want == Prim::Float32 => {
            let v = float32_bound(ast, n, v);
            if !v.is_finite() {
                let text = ast.one_line(span);
                // In a `Float` bound folded at `Float32` (BK-95), `Float32`
                // is not the refinement's root.
                return bad(if at.narrowed {
                    Fault::OutsideRead(span, text, Prim::Float32)
                } else {
                    Fault::Outside(span, text, at.want)
                });
            }
            Fold::Value(Num::Float(v))
        }
        (BoundLit::Float(v), true) => {
            if v.is_finite() {
                Fold::Value(Num::Float(v))
            } else if at.for_float32 {
                // A `Float32` bound that reads a `Float` constant is a
                // `Float`: a literal past its range is the root cause
                // (BK-91).
                return bad(Fault::OutsideRead(span, ast.one_line(span), Prim::Float));
            } else {
                Fold::Unknown
            }
        }
        (BoundLit::Huge(_), false) => return bad(Fault::Huge(span)),
        // An integer literal is never read as a `Float`, however large.
        (BoundLit::Huge(_), true) => return bad(Fault::Mismatch(span, "Int", String::new())),
        (BoundLit::Int(v), true) => {
            return bad(Fault::Mismatch(span, "Int", format!(": write `{v}.0`")));
        }
        (BoundLit::Float(_), false) => return bad(Fault::Mismatch(span, "Float", String::new())),
        (BoundLit::Other(t), _) => return bad(Fault::Mismatch(span, t, String::new())),
    };
    Some(Next::Leaf(v))
}

/// Bound `n` of a refinement declared in `unit`, folded ([`bound_fold`])
/// at root `want`, when it has a value.
fn bound_value(env: &Env<'_>, unit: usize, n: u32, want: Prim) -> Option<Num> {
    match bound_fold(env, unit, n, want) {
        Fold::Value(v) => Some(v),
        Fold::Bad(_) | Fold::Misfit | Fold::Unknown => None,
    }
}

/// Integer bound `n` of an `in` refinement declared in `unit` over
/// integer root `want`, folded ([`bound_fold`]).
pub(crate) fn bound_int(env: &Env<'_>, unit: usize, n: u32, want: Prim) -> Option<i128> {
    bound_value(env, unit, n, want)?.int()
}

/// A bound that is not a literal, folded ([`bound_fold`]).
pub(crate) enum Folded {
    /// The literal it stands for.
    Lit(BoundLit),
    /// A type error in the bound, to report there.
    Bad(Fault),
    /// A constant it reads has an error of its own, the root cause: the
    /// bound is bad, with no diagnostic of its own.
    Misfit,
    /// No known value (IV-9).
    Unknown,
}

/// Bound `n` of a refinement declared in `unit` that is not a literal,
/// folded at root `want` ([`bound_fold`]).
pub(crate) fn folded_bound(env: &Env<'_>, unit: usize, n: u32, want: Prim) -> Folded {
    match bound_fold(env, unit, n, want) {
        Fold::Value(Num::Int(v)) => Folded::Lit(BoundLit::Int(v)),
        Fold::Value(Num::Float(v)) => Folded::Lit(BoundLit::Float(v)),
        Fold::Bad(f) => Folded::Bad(f),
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
                Some(TokenKind::Punct(op)) if op.is_range_op() => {
                    (dots, inclusive) = (true, op.range_is_inclusive());
                }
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

/// The root type the bounds of a range refinement over root `root` fold
/// at: `Int` for a `len` bound (over `String`, `Bytes` or a collection),
/// the root itself for an `in` bound over a number. `None` for a form
/// DOC-SPEC 12 does not list (`len` on a number or a type parameter, `in`
/// on a `String`), whose bounds are not read (IV-9, SR-G2e).
pub(crate) fn bound_root(root: &Ty, len: bool) -> Option<Prim> {
    match root {
        Ty::Prim(p) if len => matches!(p, Prim::String | Prim::Bytes).then_some(Prim::Int),
        Ty::Param(_) => None,
        _ if len => Some(Prim::Int),
        Ty::Prim(p) if p.is_int() || p.is_float() => Some(*p),
        _ => None,
    }
}

/// A level's own check, `RefineDef` `def` over root type `root`. With
/// `consts`, the env and the declaring unit, a bound is folded at root
/// `want` ([`bound_value`]); without, only a literal is read.
fn own_refinement(
    ast: &Ast<'_>,
    def: u32,
    root: &Ty,
    consts: Option<(&Env<'_>, usize)>,
) -> Option<ir::Refine> {
    let bound = |n: u32, want: Prim| match consts {
        Some((env, unit)) => bound_value(env, unit, n, want),
        None => number(ast, n, want.is_float()),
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
    let want = bound_root(root, len)?;
    if want.is_float() {
        let low = low.map_or(Some(None), |n| bound(n, want).map(Some))?;
        let high = high.map_or(Some(None), |n| bound(n, want).map(Some))?;
        return Some(ir::Refine::Float {
            low: low.map(Num::float),
            high: high.map(Num::float),
            high_inclusive: inclusive,
        });
    }
    let low = low.map_or(Some(None), |n| bound(n, want).map(Some))?;
    let high = high.map_or(Some(None), |n| bound(n, want).map(Some))?;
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
            let text = literal_text(ast, t)?;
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
/// of its own (its values are its base type's), so it has none. A
/// capability type has one field more than it declares, its last: the
/// scope its parts belong to, which `io.scope` reads (no part may have
/// that name).
fn type_shape(ast: &Ast<'_>, decl: u32) -> Option<Shape> {
    let fields = |n: u32| -> Vec<String> {
        ast.nodes(n)
            .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
            .map(|f| fn_name(ast, f))
            .collect()
    };
    if let Some(r) = ast.node_of(decl, SyntaxKind::RecordDef) {
        let mut names = fields(r);
        if ast.capability_type(decl) {
            names.push(SCOPE.to_string());
        }
        return Some(Shape::Record(names));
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
        // A dependency's tests, doc examples included, are its own.
        if u.package != 0 {
            continue;
        }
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
                let name = fn_name(&ast, f);
                // A doc-comment example is named after what it documents.
                let name = u
                    .synthetic
                    .as_ref()
                    .and_then(|s| s.names.get(&name).cloned())
                    .unwrap_or(name);
                out.push(ir::TestFn {
                    name: format!("{mpath}.{name}"),
                    func,
                    integration: kind == Some(FileKind::Integration),
                });
            }
        }
    }
    out
}
