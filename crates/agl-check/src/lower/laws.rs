//! Interface law tests (DOC-SPEC 6, "A law is a block that yields `Bool`,
//! with generated parameters", and the operator table's prose laws;
//! DOC-SPEC 12, "Every interface law runs against every implementation";
//! design 438, decisions LT-1 to LT-6).
//!
//! Each `impl` declared in a package file gets one test per law, a
//! generic one at each instance the package uses (design 466); an
//! integration file's run only under `--integration`. A written law is
//! lowered as an instance with `Self` and
//! the interface's parameters bound to the `impl`'s types; a law of a
//! prelude interface is built here as a function. A law the operator
//! table states in prose runs only when the implementing type is `Data`,
//! associativity not on one that holds a float, and discards a draw that
//! overflows;
//! a `law` block, written or `Ord`'s, whose parameters are not all `Data`
//! fails as not built.

use super::body::Cx;
use super::mono::{self, Target};
use super::{Ids, Input, codec, impl_iface};
use crate::items::Item;
use crate::syntax::Ast;
use crate::types::{Def, Env, ImplEntry, ParamId, Tri, Ty, fit};
use agl_ir::{self as ir, Arg, BinOp, Expr, FuncId, Loc, Overflow, Pat, UnOp};
use agl_syntax::SyntaxKind;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Enters every law of a package interface as a generic declaration: it
/// runs only as an instance for an `impl`'s types.
pub(super) fn register(input: &Input<'_>, ids: &mut Ids) {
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
            if ast.kind(item) != Some(SyntaxKind::InterfaceDecl) {
                continue;
            }
            let iface = ast.upper(item).map_or("", |t| ast.text(t));
            for law in ast.nodes(item) {
                if ast.kind(law) != Some(SyntaxKind::LawDecl) {
                    continue;
                }
                let name = ast.lower(law).map_or("", |t| ast.text(t));
                ids.generic.insert((unit, law));
                ids.names
                    .insert((unit, law), format!("{mpath}.{iface}.{name}"));
            }
        }
    }
}

/// A generic `impl` at an instance the package uses: the `impl` (unit,
/// `ImplDecl` node) and what each of its type parameters stands for.
pub(super) struct Used {
    unit: usize,
    node: u32,
    pairs: Vec<(ParamId, Ty)>,
}

/// The instances of generic `impl`s that lowering the package's functions,
/// constants and tests needed so far (design 466, LT-1): an instance of
/// a function that serves it, at a type it applies to, and a bound it satisfies of a type parameter of an instance or of
/// a used instance of a generic `impl`, followed to a fixed point. One per
/// (`impl`, `Self`).
pub(super) fn used_instances(input: &Input<'_>, made: &mono::Mono) -> Vec<Used> {
    let env = input.env;
    let generic = |e: &ImplEntry| tested(input, e) && is_generic(input, e);
    if !env.impls.iter().any(&generic) {
        return Vec::new();
    }
    let mut by_item: HashMap<(usize, u32), Vec<(&ImplEntry, Item)>> = HashMap::new();
    for e in env.impls.iter().filter(|e| generic(e)) {
        for it in env.items_of(e) {
            by_item.entry((it.unit, it.node)).or_default().push((e, it));
        }
    }
    let mut seen: HashSet<(usize, u32, Ty)> = HashSet::new();
    let mut out: Vec<Used> = Vec::new();
    let add = |e: &ImplEntry, t: &Ty, seen: &mut HashSet<_>, out: &mut Vec<Used>| {
        let Some(pairs) = impl_pairs(env, e, t) else {
            return;
        };
        let target = mono::apply(&pairs, &e.target);
        if mono::concrete(&target) && seen.insert((e.unit, e.node, target)) {
            out.push(Used {
                unit: e.unit,
                node: e.node,
                pairs,
            });
        }
    };
    // The generic `impl`s each bound of `pairs` is met by, at its type.
    let by_bound = |pairs: &[(ParamId, Ty)]| {
        let mut found = Vec::new();
        for (p, t) in pairs {
            for b in env.bounds(p) {
                if let Some(e) = env.impl_for(t, &b.iface).filter(|e| generic(e)) {
                    found.push((e, t.clone()));
                }
            }
        }
        found
    };
    for m in made.made() {
        for (e, it) in by_item.get(&(m.unit, m.node)).into_iter().flatten() {
            let Some(own) = env.owner_type(it) else {
                continue;
            };
            let at = mono::apply(&m.pairs, &own);
            if env.impl_applies(e, &at) == Tri::Yes {
                add(e, &at, &mut seen, &mut out);
            }
        }
        for (e, t) in by_bound(&m.pairs) {
            add(e, &t, &mut seen, &mut out);
        }
    }
    // A used instance's own bounds are used at its type arguments: each
    // step's type is a part of one already seen and each (`impl`, `Self`)
    // is added once, so this ends.
    let mut next = 0;
    while let Some(u) = out.get(next) {
        for (e, t) in by_bound(&u.pairs) {
            add(e, &t, &mut seen, &mut out);
        }
        next += 1;
    }
    out
}

/// What each of generic `impl` `e`'s type parameters stands for when its
/// target is `t`.
fn impl_pairs(env: &Env<'_>, e: &ImplEntry, t: &Ty) -> Option<Vec<(ParamId, Ty)>> {
    let mut binds = Vec::new();
    if !fit(&e.target, e.node, t, 0, &mut binds) {
        return None;
    }
    let ast = env.ast(e.unit)?;
    Env::tparam_names(&ast, e.node)
        .into_iter()
        .enumerate()
        .map(|(index, n)| {
            let id = ParamId {
                unit: e.unit,
                owner: e.node,
                index,
                name: Rc::from(n.as_str()),
            };
            let b = binds.iter().find(|(i, _)| *i == index)?;
            Some((id, b.1.clone()))
        })
        .collect()
}

/// An `impl` at the `Self` its law tests run for.
struct Subject<'e> {
    e: &'e ImplEntry,
    target: Ty,
    /// The interface's type arguments at `target`.
    iface_args: Vec<Ty>,
    /// `target` shown, for the order of a generic `impl`'s instances.
    shown: String,
}

/// The package's law tests (LT-4): by unit, then `impl` source order, a
/// generic `impl`'s instances by `Self` shown, then the interface's law
/// order. A generic `impl` is tested at each instance in `used`.
pub(super) fn law_tests<'c>(
    input: &Input<'_>,
    cx_for: &dyn Fn(usize) -> Option<Cx<'c>>,
    used: &[Used],
) -> Vec<ir::ContractTest> {
    let env = input.env;
    let mut subjects: Vec<(usize, u32, Subject<'_>)> = Vec::new();
    for e in env.impls.iter().filter(|e| tested(input, e)) {
        let Some(at) = env.ast(e.unit).map(|ast| ast.span(e.node).start) else {
            continue;
        };
        if !is_generic(input, e) {
            if mono::concrete(&e.target) {
                let s = Subject {
                    e,
                    target: e.target.clone(),
                    iface_args: e.iface_args.clone(),
                    shown: String::new(),
                };
                subjects.push((e.unit, at, s));
            }
            continue;
        }
        for u in used.iter().filter(|u| (u.unit, u.node) == (e.unit, e.node)) {
            let target = mono::apply(&u.pairs, &e.target);
            let s = Subject {
                e,
                shown: env.show_ty(e.unit, &target),
                target,
                iface_args: e
                    .iface_args
                    .iter()
                    .map(|a| mono::apply(&u.pairs, a))
                    .collect(),
            };
            subjects.push((e.unit, at, s));
        }
    }
    subjects.sort_by(|a, b| (a.0, a.1, &a.2.shown).cmp(&(b.0, b.1, &b.2.shown)));
    let mut out = Vec::new();
    for (_, _, s) in &subjects {
        let (e, t) = (s.e, &s.target);
        let (Some(cx), Some(ast)) = (cx_for(e.unit), env.ast(e.unit)) else {
            continue;
        };
        let Some(head) = Head::of(input, &ast, s) else {
            continue;
        };
        match e.iface.as_ref() {
            Some(&Def::Pkg { module, ref name }) => {
                out.extend(written(input, &cx, cx_for, &head, s, (module, name)));
            }
            Some(Def::Prelude(i)) => {
                let data = env.is_data(t) == Tri::Yes;
                // `+` and `*` are not associative on `Float` (operator
                // table), nor on a type that holds one.
                let float = data && codec::holds_float(&cx, codec::codec(&cx, t));
                for &law in builtin_laws(env, i, t) {
                    if float && law.associative() {
                        continue;
                    }
                    // The operator table's prose laws run only on `Data`;
                    // `Ord`'s are `law` blocks, so a type with no generator
                    // fails them as not built, as a written law (LT-2).
                    let args = if data {
                        args(&cx, t, law)
                    } else if law.written() {
                        codec::not_generated(&cx, no_generator(env, e.unit, t))
                    } else {
                        continue;
                    };
                    let func = builtin(&cx, &head, law, t);
                    out.push(head.test(law.name(), func, args, !law.written()));
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `impl` entry `e` gets law tests (LT-1): declared in a package
/// file of the checked package, not a doc example's nor a dependency's
/// (whose tests are its own, decision LK-52), and taking part in lookup.
/// A generic one is tested at the instances the package uses.
fn tested(input: &Input<'_>, e: &ImplEntry) -> bool {
    input.pkg.kind.get(e.unit).is_some()
        && input
            .units
            .get(e.unit)
            .is_some_and(|u| u.synthetic.is_none() && u.package == 0)
        && e.over_base.is_none()
        && !e.inert_op
}

/// Whether `impl` entry `e` has type parameters.
fn is_generic(input: &Input<'_>, e: &ImplEntry) -> bool {
    input
        .env
        .ast(e.unit)
        .is_some_and(|ast| ast.node_of(e.node, SyntaxKind::TypeParams).is_some())
}

/// Whether law tests at `Self = t` of an `impl` in `unit` run only under
/// `agl test --integration`: the `impl` is in an integration test file,
/// or `t` names a type declared in one (usable only there, E0821).
fn integration_only(input: &Input<'_>, unit: usize, t: &Ty) -> bool {
    if input.pkg.is_integration(unit) {
        return true;
    }
    let mut work = vec![t];
    while let Some(t) = work.pop() {
        match t {
            Ty::Named(d, args) => {
                if let Def::Pkg { module, name } = d
                    && let Some(it) = input
                        .env
                        .table(*module)
                        .and_then(|tb| tb.types.get(&**name))
                    && input.pkg.is_integration(it.unit)
                {
                    return true;
                }
                work.extend(args);
            }
            Ty::Tuple(ts) | Ty::Union(ts) => work.extend(ts),
            Ty::Fn(ps, r) => {
                work.extend(ps.iter().map(|(_, p)| p));
                work.push(r);
            }
            _ => {}
        }
    }
    false
}

/// What names and places an `impl`'s law tests.
struct Head {
    /// `app.Version.Ord`, or `app.Pair<Int>.Ord` at an instance.
    prefix: String,
    /// The interface name in the `impl` header.
    loc: Loc,
    /// Runs only under `agl test --integration`.
    integration: bool,
}

impl Head {
    fn of(input: &Input<'_>, ast: &Ast<'_>, s: &Subject<'_>) -> Option<Head> {
        let e = s.e;
        let u = input.units.get(e.unit)?;
        let mpath = input
            .pkg
            .modules
            .get(e.module)
            .map_or("", |m| m.path.as_str());
        let iface = impl_iface(ast, e.node)?;
        let lc = u.file.line_col(ast.token_span(iface).start);
        // The whole type, so `impl Z for List<Int>` and `for List<Bool>`
        // name tests of their own.
        let owner = input.env.show_ty(e.unit, &s.target);
        Some(Head {
            prefix: format!("{mpath}.{owner}.{}", ast.text(iface)),
            loc: Loc {
                file: u32::try_from(e.unit).unwrap_or(u32::MAX),
                line: lc.line,
                col: lc.col,
            },
            integration: integration_only(input, e.unit, &s.target),
        })
    }

    /// The test of law `law`; `prose` for one the operator table states,
    /// whose overflowing draws are discarded (DOC-SPEC 6).
    fn test(&self, law: &str, func: FuncId, args: ir::CodecId, prose: bool) -> ir::ContractTest {
        ir::ContractTest {
            name: format!("{}.{law}.law", self.prefix),
            func,
            args,
            loc: self.loc,
            kind: ir::TestKind::Law,
            discard_overflow: prose,
            integration: self.integration,
        }
    }
}

/// The tests of the written laws of package interface `iface` (its module
/// and name), for subject `s`.
fn written<'c>(
    input: &Input<'_>,
    cx: &Cx<'_>,
    cx_for: &dyn Fn(usize) -> Option<Cx<'c>>,
    head: &Head,
    s: &Subject<'_>,
    iface: (usize, &str),
) -> Vec<ir::ContractTest> {
    let (env, e) = (input.env, s.e);
    let mut out = Vec::new();
    let Some(it) = env.table(iface.0).and_then(|tb| tb.types.get(iface.1)) else {
        return out;
    };
    let (Some(iast), Some(icx)) = (env.ast(it.unit), cx_for(it.unit)) else {
        return out;
    };
    let mut pairs: Vec<(ParamId, Ty)> = Env::tparam_names(&iast, it.node)
        .into_iter()
        .enumerate()
        .map(|(index, n)| {
            let id = ParamId {
                unit: it.unit,
                owner: it.node,
                index,
                name: Rc::from(n.as_str()),
            };
            (id, s.iface_args.get(index).cloned().unwrap_or(Ty::Unknown))
        })
        .collect();
    pairs.push((
        ParamId {
            unit: it.unit,
            owner: it.node,
            index: usize::MAX,
            name: Rc::from("Self"),
        },
        s.target.clone(),
    ));
    for law in iast.nodes(it.node) {
        if iast.kind(law) != Some(SyntaxKind::LawDecl) {
            continue;
        }
        let law_name = iast.lower(law).map_or("", |t| iast.text(t));
        let sc = env.param_scope(it.unit, law);
        let tys: Vec<Ty> = iast
            .node_of(law, SyntaxKind::ParamList)
            .into_iter()
            .flat_map(|list| iast.nodes(list))
            .filter(|&p| iast.kind(p) == Some(SyntaxKind::Param))
            .map(|p| {
                iast.nodes(p)
                    .find(|&c| iast.kind(c).is_some_and(SyntaxKind::is_type))
                    .map_or(Ty::Unknown, |c| mono::apply(&pairs, &env.lower(&sc, c)))
            })
            .collect();
        // LT-2: a parameter no generator reaches fails the test as not built.
        let args = match tys.iter().find(|t| env.is_data(t) != Tri::Yes) {
            Some(t) => codec::not_generated(cx, no_generator(env, e.unit, t)),
            None => codec::codec(cx, &Ty::Tuple(tys)),
        };
        let func = match mono::instance(&icx, it.unit, law, pairs.clone()) {
            Ok(id) => id,
            Err(why) => unbuilt(cx, format!("{}.{law_name}", head.prefix), why, head.loc),
        };
        out.push(head.test(law_name, func, args, false));
    }
    out
}

/// Why a law with a parameter of type `t` is not built (LT-2).
fn no_generator(env: &Env<'_>, unit: usize, t: &Ty) -> String {
    format!(
        "law test: `{}` has no generator: a law runs with generated values",
        env.show_ty(unit, t)
    )
}

/// A law of a prelude interface, built here (LT-3).
#[derive(Clone, Copy)]
enum Law {
    AddAssociative,
    AddCommutative,
    SubInverse,
    MulAssociative,
    OrdAntisymmetric,
    OrdTransitive,
}

impl Law {
    /// The name without its interface: `associative`.
    fn name(self) -> &'static str {
        match self {
            Law::AddAssociative | Law::MulAssociative => "associative",
            Law::AddCommutative => "commutative",
            Law::SubInverse => "inverse",
            Law::OrdAntisymmetric => "antisymmetric",
            Law::OrdTransitive => "transitive",
        }
    }

    /// How many parameters it takes.
    fn arity(self) -> u32 {
        match self {
            Law::AddAssociative | Law::MulAssociative | Law::OrdTransitive => 3,
            Law::AddCommutative | Law::SubInverse | Law::OrdAntisymmetric => 2,
        }
    }

    /// Whether DOC-SPEC 6 writes it as a `law` block (`Ord`'s), rather than
    /// the operator table stating it in prose.
    fn written(self) -> bool {
        matches!(self, Law::OrdAntisymmetric | Law::OrdTransitive)
    }

    /// Whether it is an associativity law, which the operator table
    /// excepts on `Float`.
    fn associative(self) -> bool {
        matches!(self, Law::AddAssociative | Law::MulAssociative)
    }
}

/// The built-in laws of prelude interface `iface` for type `t` (LT-3):
/// `Sub`'s only when `t` implements `Add` too.
fn builtin_laws(env: &Env<'_>, iface: &str, t: &Ty) -> &'static [Law] {
    match iface {
        "Add" => &[Law::AddAssociative, Law::AddCommutative],
        "Sub" if env.impl_for(t, &Def::Prelude("Add")).is_some() => &[Law::SubInverse],
        "Mul" => &[Law::MulAssociative],
        "Ord" => &[Law::OrdAntisymmetric, Law::OrdTransitive],
        _ => &[],
    }
}

/// The tuple codec of built-in law `law`'s parameters, each a `t`.
fn args(cx: &Cx<'_>, t: &Ty, law: Law) -> ir::CodecId {
    let n = law.arity() as usize;
    codec::codec(cx, &Ty::Tuple(vec![t.clone(); n]))
}

/// The function of built-in law `law` for `t`, as section 6 and the
/// operator table state it.
fn builtin(cx: &Cx<'_>, head: &Head, law: Law, t: &Ty) -> FuncId {
    let loc = head.loc;
    // Only an `impl` gets here, so `t`'s member is a function, or fails
    // past a limit; anything else is a lowering bug.
    let call = |iface: &'static str, member: &str, l: Expr, r: Expr| -> Expr {
        let why = match mono::resolve(cx, &Def::Prelude(iface), member, t) {
            Target::Func(func) => {
                return Expr::Call {
                    func,
                    args: vec![Arg::Value(l), Arg::Value(r)],
                    loc,
                    proved: Box::default(),
                };
            }
            Target::Fail(why) => why,
            Target::Builtin(_) | Target::Std { .. } | Target::Union(_) => {
                "internal error: a built-in law of a built-in implementation".into()
            }
        };
        mono::fail(why, loc)
    };
    let eq = |l: Expr, r: Expr| Expr::Binary {
        op: BinOp::Eq,
        lhs: Box::new(l),
        rhs: Box::new(r),
        loc,
        op_at: loc,
        overflow: Overflow::None,
        divisor: None,
    };
    // A prelude `Ordering` variant, found by name.
    let ordering = cx.ids.prelude.get("Ordering").copied().unwrap_or_default();
    let variants = match cx.prog_types.get(ordering as usize).map(|i| &i.shape) {
        Some(ir::Shape::Sum(vs)) => vs.as_slice(),
        _ => &[],
    };
    let variant = |name: &str| match variants.iter().position(|v| v.name == name) {
        Some(at) => Expr::Construct {
            ty: ordering,
            targs: 0,
            variant: u32::try_from(at).ok(),
            args: Vec::new(),
        },
        None => mono::fail(
            format!("internal error: no `Ordering` variant `{name}`"),
            loc,
        ),
    };
    let (a, b, c) = (Expr::Local(0), Expr::Local(1), Expr::Local(2));
    let body = match law {
        Law::AddAssociative | Law::MulAssociative => {
            let (i, m) = if matches!(law, Law::AddAssociative) {
                ("Add", "add")
            } else {
                ("Mul", "mul")
            };
            let left = call(i, m, call(i, m, a.clone(), b.clone()), c.clone());
            let right = call(i, m, a, call(i, m, b, c));
            eq(left, right)
        }
        Law::AddCommutative => eq(
            call("Add", "add", a.clone(), b.clone()),
            call("Add", "add", b, a),
        ),
        Law::SubInverse => eq(
            call("Sub", "sub", call("Add", "add", a.clone(), b.clone()), b),
            a,
        ),
        // `a.cmp(b) == b.cmp(a).reverse()`.
        Law::OrdAntisymmetric => {
            let arm = |from: &str, to: &str| {
                (
                    Pat::Ctor {
                        name: from.to_string(),
                        fields: Vec::new(),
                    },
                    variant(to),
                )
            };
            let reversed = Expr::Match {
                scrutinee: Box::new(call("Ord", "cmp", b.clone(), a.clone())),
                arms: vec![
                    arm("Less", "Greater"),
                    arm("Equal", "Equal"),
                    arm("Greater", "Less"),
                ],
                loc,
            };
            eq(call("Ord", "cmp", a, b), reversed)
        }
        // `!(a.cmp(b) == Less && b.cmp(c) == Less) || a.cmp(c) == Less`.
        Law::OrdTransitive => {
            let less = |l: Expr, r: Expr| eq(call("Ord", "cmp", l, r), variant("Less"));
            let both = Expr::And(
                Box::new(less(a.clone(), b.clone())),
                Box::new(less(b, c.clone())),
            );
            Expr::Or(
                Box::new(Expr::Unary {
                    op: UnOp::Not,
                    expr: Box::new(both),
                    loc,
                    overflow: Overflow::None,
                }),
                Box::new(less(a, c)),
            )
        }
    };
    let n = law.arity();
    let f = ir::Func {
        name: format!("{}.{}", head.prefix, law.name()),
        loc,
        params: (0..n)
            .map(|slot| ir::Param {
                slot,
                mode: ir::Mode::Read,
            })
            .collect(),
        slots: n,
        body,
        unsupported: None,
        contract: None,
        types: None,
    };
    add(cx, f)
}

/// A function that fails as not built with `why`, for a law whose
/// instance could not be made.
fn unbuilt(cx: &Cx<'_>, name: String, why: String, loc: Loc) -> FuncId {
    let f = ir::Func {
        name,
        loc,
        params: Vec::new(),
        slots: 0,
        body: mono::fail(why, loc),
        unsupported: None,
        contract: None,
        types: None,
    };
    add(cx, f)
}

/// The id of new function `f`; past the instance limit, of one that
/// traps `OutOfMemory` as a written law's instance does there.
fn add(cx: &Cx<'_>, f: ir::Func) -> FuncId {
    cx.mono.borrow_mut().add(f)
}
