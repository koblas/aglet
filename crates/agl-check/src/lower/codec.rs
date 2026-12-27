//! The JSON codec of a concrete type (DOC-SPEC 13, "Time and JSON"; design
//! note 038): lowering turns the type argument of `json.encode`,
//! `json.decode` and `http.json` into a [`Codec`] tree the interpreter
//! runs. Codecs are interned by type, and a nominal type takes its id
//! before its parts are lowered, so a recursive type refers to itself.
//! `t.forall` and contract tests generate values from the same trees
//! (designs 037 and 427), error unions included.

use super::body::Cx;
use super::mono::{self, Role, Target, not_built};
use crate::std_lib;
use crate::types::{Def, Prim, StdShape, Ty, prelude_ctor, subst, trap_fields};
use agl_ir::{Codec, CodecId, FloatTy, Holds, IntTy, OrdBy, Refine, Shape, TypeArgs, TypeId};
use agl_syntax::SyntaxKind;

/// The most codecs one package may need, counted over every call in it: a type whose codec does not
/// close (`type P<T> = | E | M(next: P<List<T>>)`) stops here.
pub(super) const MAX_CODECS: usize = 4_096;

/// The codec of concrete type `t`.
pub(super) fn codec(cx: &Cx<'_>, t: &Ty) -> CodecId {
    if let Some(&id) = cx.mono.borrow().codec_ids.get(t) {
        return id;
    }
    // Past the bounds, the call traps `OutOfMemory` (decision DI-F3).
    let full = cx.mono.borrow().codecs.len() >= MAX_CODECS || mono::too_big(t);
    if full || !mono::concrete(t) {
        let why = if full {
            mono::too_many()
        } else {
            "internal error: a JSON codec of a type that is not concrete".into()
        };
        let id = push(cx, Codec::Unsupported(why));
        cx.mono.borrow_mut().codec_ids.insert(t.clone(), id);
        return id;
    }
    // Reserved before the parts, so a part that names `t` finds it.
    let id = push(
        cx,
        Codec::Unsupported("internal error: a JSON codec still being built".into()),
    );
    cx.mono.borrow_mut().codec_ids.insert(t.clone(), id);
    let c = build(cx, t);
    if let Some(slot) = cx.mono.borrow_mut().codecs.get_mut(id as usize) {
        *slot = c;
    }
    id
}

/// Why the codec at `root` cannot run, if any codec it reaches is not
/// built: the call then lowers as not built, before it runs.
pub(super) fn unbuilt(cx: &Cx<'_>, root: CodecId) -> Option<String> {
    let m = cx.mono.borrow();
    let mut seen = vec![false; m.codecs.len()];
    let mut work = vec![root];
    while let Some(id) = work.pop() {
        match seen.get_mut(id as usize) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let Some(c) = m.codecs.get(id as usize) else {
            continue;
        };
        match c {
            Codec::Unsupported(why) => return Some(why.clone()),
            Codec::Unit
            | Codec::Bool
            | Codec::Char
            | Codec::Int(_)
            | Codec::Float(_)
            | Codec::Str
            | Codec::Bytes
            | Codec::Instant
            | Codec::Duration
            | Codec::Value => {}
            Codec::List(c)
            | Codec::Set(c)
            | Codec::TreeSet { item: c, .. }
            | Codec::Option { some: c, .. }
            | Codec::Newtype { inner: c, .. }
            | Codec::Refine { base: c, .. } => work.push(*c),
            Codec::Map { key, value, .. } | Codec::TreeMap { key, value, .. } => {
                work.extend([*key, *value]);
            }
            Codec::Tuple(cs) | Codec::Record { fields: cs, .. } | Codec::Union(cs) => {
                work.extend(cs);
            }
            Codec::Sum { variants, .. } => work.extend(variants.iter().flatten()),
        }
    }
    None
}

/// Whether a value of the codec at `root` may hold a float of either
/// type, refined or not; a `json.Value` may, in a `Number`.
pub(super) fn holds_float(cx: &Cx<'_>, root: CodecId) -> bool {
    let m = cx.mono.borrow();
    let mut seen = vec![false; m.codecs.len()];
    let mut work = vec![root];
    while let Some(id) = work.pop() {
        match seen.get_mut(id as usize) {
            Some(s) if !*s => *s = true,
            _ => continue,
        }
        let Some(c) = m.codecs.get(id as usize) else {
            continue;
        };
        match c {
            Codec::Float(_) | Codec::Value => return true,
            Codec::Unsupported(_)
            | Codec::Unit
            | Codec::Bool
            | Codec::Char
            | Codec::Int(_)
            | Codec::Str
            | Codec::Bytes
            | Codec::Instant
            | Codec::Duration => {}
            Codec::List(c)
            | Codec::Set(c)
            | Codec::TreeSet { item: c, .. }
            | Codec::Option { some: c, .. }
            | Codec::Newtype { inner: c, .. }
            | Codec::Refine { base: c, .. } => work.push(*c),
            Codec::Map { key, value, .. } | Codec::TreeMap { key, value, .. } => {
                work.extend([*key, *value]);
            }
            Codec::Tuple(cs) | Codec::Record { fields: cs, .. } | Codec::Union(cs) => {
                work.extend(cs);
            }
            Codec::Sum { variants, .. } => work.extend(variants.iter().flatten()),
        }
    }
    false
}

/// A codec that makes no value: drawing from it stops the test as not
/// built, with `why`.
pub(super) fn not_generated(cx: &Cx<'_>, why: String) -> CodecId {
    push(cx, Codec::Unsupported(why))
}

fn push(cx: &Cx<'_>, c: Codec) -> CodecId {
    let mut m = cx.mono.borrow_mut();
    let id = u32::try_from(m.codecs.len()).unwrap_or(u32::MAX);
    m.codecs.push(c);
    id
}

fn unsupported(what: &str) -> Codec {
    Codec::Unsupported(format!("internal error: a JSON codec of {what}"))
}

fn build(cx: &Cx<'_>, t: &Ty) -> Codec {
    match t {
        Ty::Unit => Codec::Unit,
        Ty::Prim(p) => prim(*p),
        Ty::Tuple(ts) => Codec::Tuple(ts.iter().map(|x| codec(cx, x)).collect()),
        Ty::Named(Def::Prelude(n), args) => prelude(cx, n, args),
        Ty::Named(Def::Std("collections", n @ ("SortedMap" | "SortedSet")), args) => {
            sorted(cx, n, args)
        }
        Ty::Named(Def::Std(m, n), _) => std_type(cx, m, n),
        Ty::Named(Def::Pkg { module, name }, args) => package(cx, *module, name, args, t),
        // Generated only: the checker refuses one in JSON (E0253).
        Ty::Union(ts) => Codec::Union(ts.iter().map(|x| codec(cx, x)).collect()),
        Ty::Never | Ty::Fn(..) | Ty::Param(_) | Ty::Var(_) | Ty::Unknown => {
            unsupported("a type that is not Data")
        }
    }
}

fn prim(p: Prim) -> Codec {
    match p {
        Prim::Int => Codec::Int(IntTy::Int),
        Prim::Int8 => Codec::Int(IntTy::Int8),
        Prim::Int16 => Codec::Int(IntTy::Int16),
        Prim::Int32 => Codec::Int(IntTy::Int32),
        Prim::UInt8 => Codec::Int(IntTy::UInt8),
        Prim::UInt16 => Codec::Int(IntTy::UInt16),
        Prim::UInt32 => Codec::Int(IntTy::UInt32),
        Prim::UInt64 => Codec::Int(IntTy::UInt64),
        Prim::Float => Codec::Float(FloatTy::Float),
        Prim::Float32 => Codec::Float(FloatTy::Float32),
        Prim::Bool => Codec::Bool,
        Prim::Char => Codec::Char,
        Prim::String => Codec::Str,
        Prim::Bytes => Codec::Bytes,
    }
}

/// The order an item or key of type `k` sorts by.
fn order(cx: &Cx<'_>, k: &Ty) -> Result<OrdBy, String> {
    match mono::resolve(cx, &Def::Prelude("Ord"), "cmp", k) {
        Target::Func(f) => Ok(OrdBy::Func(f)),
        Target::Builtin(_) => Ok(OrdBy::Builtin),
        Target::Std { .. } | Target::Union(_) => {
            Err("internal error: an order that is no function".into())
        }
        Target::Fail(why) => Err(why),
    }
}

fn prelude(cx: &Cx<'_>, name: &str, args: &[Ty]) -> Codec {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Ty::Unknown);
    match name {
        "List" => Codec::List(codec(cx, &arg(0))),
        "Set" => Codec::Set(codec(cx, &arg(0))),
        "Map" => Codec::Map {
            key: codec(cx, &arg(0)),
            value: codec(cx, &arg(1)),
            object: underlying(cx, &arg(0)) == Ty::Prim(Prim::String),
        },
        "Option" => Codec::Option {
            some: codec(cx, &arg(0)),
            wrap: nullable(cx, &arg(0)),
        },
        n if std_lib::PRELUDE_REFINEMENTS.contains(&n) => match prelude_refine(n) {
            Some(check) => Codec::Refine {
                name: n.to_string(),
                base: codec(cx, &Ty::Prim(Prim::Int)),
                check,
            },
            None => unsupported("an unknown prelude refinement"),
        },
        // DOC-SPEC 9 gives `Trap`'s body: a record, coded as any record is.
        "Trap" => match cx.ids.prelude.get("Trap") {
            Some(&ty) => Codec::Record {
                ty,
                targs: 0,
                fields: trap_fields().iter().map(|(_, t)| codec(cx, t)).collect(),
                holds: None,
            },
            None => unsupported("the prelude `Trap`"),
        },
        _ => {
            let Some(&ty) = cx.ids.prelude.get(name) else {
                return unsupported("a prelude type that is not Data");
            };
            let fields_of = |variant: &str| -> Option<Vec<CodecId>> {
                let c = prelude_ctor(variant)?;
                let map = |p: &crate::types::ParamId| {
                    c.tparams
                        .iter()
                        .position(|q| q == p)
                        .and_then(|i| args.get(i).cloned())
                };
                Some(
                    c.fields
                        .iter()
                        .map(|(_, ft)| codec(cx, &subst(ft, &map, 0)))
                        .collect(),
                )
            };
            sum(cx, ty, 0, fields_of)
        }
    }
}

/// What prelude refinement `name` checks.
pub(super) fn prelude_refine(name: &str) -> Option<Refine> {
    let int = |low, high| Refine::Int { low, high };
    match name {
        "Natural" => Some(int(Some(0), None)),
        "Positive" => Some(int(Some(1), None)),
        "Byte" => Some(int(Some(0), Some(255))),
        _ => None,
    }
}

/// A sum of type `ty`: each variant of its [`Shape`], its fields from
/// `fields_of`. No variant has a field named `tag` (E0252).
fn sum(
    cx: &Cx<'_>,
    ty: TypeId,
    targs: TypeArgs,
    fields_of: impl Fn(&str) -> Option<Vec<CodecId>>,
) -> Codec {
    let Some(info) = cx.prog_types.get(ty as usize) else {
        return unsupported("a sum with no id");
    };
    let Shape::Sum(vs) = &info.shape else {
        return unsupported("a sum with no variants");
    };
    let mut variants = Vec::with_capacity(vs.len());
    for v in vs {
        match fields_of(&v.name) {
            Some(fs) => variants.push(fs),
            None => return unsupported("a variant with unknown fields"),
        }
    }
    Codec::Sum {
        ty,
        targs,
        variants,
    }
}

/// Whether a value of `t` may be written as `null`: an `Option` or a
/// `json.Value`, or a newtype or refinement over one (DOC-SPEC 13).
fn nullable(cx: &Cx<'_>, t: &Ty) -> bool {
    matches!(
        underlying(cx, t),
        Ty::Named(Def::Prelude("Option") | Def::Std("json", "Value"), _)
    )
}

/// `t` with its newtypes and refinements taken off.
fn underlying(cx: &Cx<'_>, t: &Ty) -> Ty {
    let mut t = t.clone();
    for _ in 0..=crate::types::MAX_DEPTH {
        let next = cx.env.refinement_base(&t).or_else(|| {
            let fs = cx.env.fields(&t)?;
            match (newtype(cx, &t), fs.as_slice()) {
                (true, [(_, inner)]) => Some(inner.clone()),
                _ => None,
            }
        });
        match next {
            Some(n) => t = n,
            None => break,
        }
    }
    t
}

/// Whether `t` is a package newtype.
fn newtype(cx: &Cx<'_>, t: &Ty) -> bool {
    let Ty::Named(Def::Pkg { module, name }, _) = t else {
        return false;
    };
    let Some((unit, decl)) = cx.env.type_decl(*module, name) else {
        return false;
    };
    cx.env
        .ast(unit)
        .is_some_and(|a| a.node_of(decl, SyntaxKind::NewtypeDef).is_some())
}

fn package(cx: &Cx<'_>, module: usize, name: &str, args: &[Ty], t: &Ty) -> Codec {
    let Some((unit, decl)) = cx.env.type_decl(module, name) else {
        return unsupported("an unknown package type");
    };
    let Some(ast) = cx.env.ast(unit) else {
        return unsupported("a type with no syntax");
    };
    if ast.node_of(decl, SyntaxKind::RefineDef).is_some() {
        let Some(base) = cx.env.refinement_base(t) else {
            return unsupported("a refinement with no base");
        };
        return match cx.ids.refines.get(&(unit, decl)) {
            Some(check) => Codec::Refine {
                name: name.to_string(),
                base: codec(cx, &base),
                check: check.clone(),
            },
            None => Codec::Unsupported(not_built(
                &format!("decoding the refinement `{name}`, whose check does not run yet"),
                "step 6",
            )),
        };
    }
    let Some(&ty) = cx.ids.types.get(&(module, name.to_string())) else {
        return unsupported("a package type with no id");
    };
    let targs = mono::type_args(cx, args);
    if ast.node_of(decl, SyntaxKind::SumDef).is_some() {
        let fields_of = |variant: &str| -> Option<Vec<CodecId>> {
            let c = cx.env.pkg_ctor(module, variant)?;
            let map = |p: &crate::types::ParamId| {
                c.tparams
                    .iter()
                    .position(|q| q == p)
                    .and_then(|i| args.get(i).cloned())
            };
            Some(
                c.fields
                    .iter()
                    .map(|(_, ft)| codec(cx, &subst(ft, &map, 0)))
                    .collect(),
            )
        };
        return sum(cx, ty, targs, fields_of);
    }
    let Some(fields) = cx.env.fields(t) else {
        return unsupported("a package type with no body");
    };
    let (names, fields): (Vec<String>, Vec<CodecId>) = (fields.into_iter())
        .map(|(name, ft)| (name, codec(cx, &ft)))
        .unzip();
    if ast.node_of(decl, SyntaxKind::NewtypeDef).is_some() {
        return match fields.first() {
            Some(&inner) => Codec::Newtype { ty, targs, inner },
            None => unsupported("a newtype with no value"),
        };
    }
    let holds = match cx.env.invariant(t) {
        Some(inv) => match mono::record_fn(cx, inv, t, Role::Holds, mono::type_pairs(cx, inv, t)) {
            Ok(func) => Some(Holds {
                func,
                reads: super::body::fields_read(&ast, inv.clause, &names),
                name: name.to_string(),
                text: ast.one_line(ast.span(inv.clause)),
            }),
            Err(why) => return Codec::Unsupported(why),
        },
        None => None,
    };
    Codec::Record {
        ty,
        targs,
        fields,
        holds,
    }
}

/// The codec of `collections` type `n`, `SortedMap` or `SortedSet`: the
/// record it is, whose one field is a tree over the same type arguments
/// (design 961). It generates and shrinks values; the checker refuses the
/// JSON of these types.
fn sorted(cx: &Cx<'_>, n: &'static str, args: &[Ty]) -> Codec {
    let Some(&ty) = cx.ids.std.get(&("collections", n.to_string())) else {
        return unsupported("a `collections` type with no id");
    };
    let first = args.first().unwrap_or(&Ty::Unknown);
    let tree = match (order(cx, first), args.get(1)) {
        (Ok(ord), Some(value)) => Codec::TreeMap {
            key: codec(cx, first),
            value: codec(cx, value),
            ord,
        },
        (Ok(ord), None) => Codec::TreeSet {
            item: codec(cx, first),
            ord,
        },
        (Err(why), _) => Codec::Unsupported(why),
    };
    Codec::Record {
        ty,
        targs: mono::type_args(cx, args),
        // No type names the tree, so its codec is not interned by one.
        fields: vec![push(cx, tree)],
        holds: None,
    }
}

fn std_type(cx: &Cx<'_>, m: &'static str, n: &'static str) -> Codec {
    match (m, n) {
        ("time", "Instant") => return Codec::Instant,
        ("time", "Duration") => return Codec::Duration,
        ("json", "Value") => return Codec::Value,
        _ => {}
    }
    let std = &cx.env.std;
    if let Some(base) = std.refinement_base(m, n) {
        let base = base.clone();
        return match std.refinement_check(m, n) {
            Some(check) => Codec::Refine {
                name: format!("{m}.{n}"),
                base: codec(cx, &base),
                check,
            },
            None => unsupported("a std refinement with no check"),
        };
    }
    let (Some(shape), Some(&ty)) = (std.shape(m, n), cx.ids.std.get(&(m, n.to_string()))) else {
        return Codec::Unsupported(not_built(&format!("the JSON codec of `{m}.{n}`"), "#149"));
    };
    match shape.clone() {
        StdShape::Record(fs) => Codec::Record {
            ty,
            targs: 0,
            fields: fs.iter().map(|(_, ft)| codec(cx, ft)).collect(),
            holds: None,
        },
        StdShape::Newtype(inner) => Codec::Newtype {
            ty,
            targs: 0,
            inner: codec(cx, &inner),
        },
        StdShape::Sum(vs) => sum(cx, ty, 0, |variant| {
            let (_, fs) = vs.iter().find(|(v, _)| v == variant)?;
            Some(fs.iter().map(|(_, ft)| codec(cx, ft)).collect())
        }),
    }
}
