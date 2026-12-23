//! Monomorphization and dispatch (DOC-SPEC 6, "Generics": "compiled once
//! for each set of type arguments", "Compilation"; design note 034).
//!
//! A generic function or method is lowered once per instance: its
//! declaration and a concrete type for each of its type parameters, the
//! enclosing `impl`'s included. Each call through an interface is resolved
//! here, once per instance, from the checker's facts: the run-time value
//! never chooses an impl. The one piece of type information a value keeps
//! is the type arguments it was built with, which name the member of an
//! error union it is.

use super::body::Cx;
use crate::items::Item;
use crate::types::invariant::Invariant;
use crate::types::{Def, ParamId, Prim, StdShape, Ty, fit, subst};
use agl_ir::{
    self as ir, BinOp, Expr, FieldKey, FuncId, Loc, Overflow, Pat, Shape, Stmt, TypeArgs, TypeId,
};
use std::collections::HashMap;

/// The most instances, `find_cause` traversals included, one package may
/// need (decision DI-F3).
const MAX_INSTANCES: usize = 32_768;
/// The most instances of one declaration, so one generic whose instances
/// do not close leaves room for the rest (decision DI-F3).
const MAX_PER_DECL: usize = 8_192;
/// The deepest type argument an instance may have (decision DI-F3).
const MAX_TYPE_DEPTH: usize = 256;
/// The most parts a type argument of an instance may have (decision
/// DI-F3): `f((x, x))` doubles its argument with each call.
const MAX_TYPE_NODES: usize = 4_096;

/// The lowering error past any of the limits above or [`super::codec`]'s.
/// It is heap the interpreter does not have: [`fail`] turns it into an
/// `OutOfMemory` trap (DOC-SPEC 9; decision DI-F3).
const PAST_A_LIMIT: &str = "more generic instances than the interpreter holds";

/// Which function of a declaration an instance is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Role {
    /// A function or method, as written.
    Decl,
    /// What checks the invariant of a record type (design 937).
    Invariant,
    /// Whether the invariant of such a type holds, for a decode and a
    /// generator.
    Holds,
    /// The checked constructor of such a type, as a value.
    Make,
}

/// A function body still to lower for an instance.
pub(super) struct Pending {
    pub(super) id: FuncId,
    pub(super) unit: usize,
    pub(super) node: u32,
    pub(super) role: Role,
    pub(super) name: String,
    pub(super) map: Vec<(ParamId, Ty)>,
}

/// An instance of a generic declaration: the declaration (unit, node) and
/// what each of its type parameters stands for, its `impl`'s included.
pub(super) struct Made {
    pub(super) unit: usize,
    pub(super) node: u32,
    pub(super) pairs: Vec<(ParamId, Ty)>,
}

/// What monomorphization has made so far.
#[derive(Default)]
pub(super) struct Mono {
    /// The id of the first function made here: they follow the package's.
    pub(super) base: u32,
    /// The functions made here, in id order.
    pub(super) funcs: Vec<ir::Func>,
    instances: HashMap<(usize, u32, Role, Vec<Ty>), FuncId>,
    /// Each instance in [`Mono::instances`], in the order made.
    made: Vec<Made>,
    /// How many instances each declaration has.
    per_decl: HashMap<(usize, u32), usize>,
    pub(super) queue: Vec<Pending>,
    /// `Program::type_args`; index 0 is "none".
    pub(super) type_args: Vec<String>,
    /// Parallel to `type_args`: each as types (design 707).
    pub(super) type_arg_tys: Vec<Vec<ir::ValTy>>,
    type_arg_ids: HashMap<String, TypeArgs>,
    /// [`cause_fn`]'s answers: a traversal that could not be built is an
    /// error for every caller, each at its own site.
    causes: HashMap<(Ty, Ty), Result<FuncId, String>>,
    /// The traversals being built, outermost first, each with the lowest
    /// index on this stack it refers to (its low-link).
    building: Vec<((Ty, Ty), usize)>,
    /// Finished traversals that refer to one still being built, each with
    /// the stack index of the oldest it waits on: they fail if that one
    /// does.
    provisional: Vec<((Ty, Ty), usize)>,
    /// [`resolve`]'s answers, by interface, member and `Self`.
    resolved: HashMap<(Def, String, Ty), Target>,
    /// `Program::codecs`, and each concrete type's codec (design 038).
    pub(super) codecs: Vec<ir::Codec>,
    pub(super) codec_ids: HashMap<Ty, ir::CodecId>,
    /// The settled type of each `json.encode`, `json.decode` and
    /// `http.json` lowered, built or not, in the order reached (design
    /// 167): the roots of the interface file's `wire` block. `None`, so
    /// none are kept, but on [`super::json_roots`]' pass.
    pub(super) json_roots: Option<Vec<Ty>>,
}

impl Mono {
    pub(super) fn new(base: u32) -> Mono {
        Mono {
            base,
            type_args: vec![String::new()],
            type_arg_tys: vec![Vec::new()],
            ..Mono::default()
        }
    }

    /// The instances made so far, in the order made.
    pub(super) fn made(&self) -> &[Made] {
        &self.made
    }

    /// A new function id, holding `f` until its body is lowered.
    fn alloc(&mut self, f: ir::Func) -> Result<FuncId, String> {
        if self.funcs.len() >= MAX_INSTANCES {
            return Err(too_many());
        }
        let id = self
            .base
            .saturating_add(u32::try_from(self.funcs.len()).unwrap_or(u32::MAX));
        self.funcs.push(f);
        Ok(id)
    }

    /// A new function id for finished function `f`, a law test's (design
    /// 438). Past [`MAX_INSTANCES`] the id is a function of `f`'s name and
    /// parameters that traps `OutOfMemory` instead: never an id with no
    /// function behind it. These are one per law per `impl` and `Self`
    /// tested, a generic `impl` at each instance the package uses (design
    /// 466): the source does not bound them, so they count against the
    /// limit like any instance.
    pub(super) fn add(&mut self, f: ir::Func) -> FuncId {
        let f = if self.funcs.len() >= MAX_INSTANCES {
            ir::Func {
                body: fail(too_many(), f.loc),
                unsupported: None,
                contract: None,
                types: None,
                ..f
            }
        } else {
            f
        };
        let id = self
            .base
            .saturating_add(u32::try_from(self.funcs.len()).unwrap_or(u32::MAX));
        self.funcs.push(f);
        id
    }

    pub(super) fn set(&mut self, id: FuncId, f: ir::Func) {
        let at = id.saturating_sub(self.base) as usize;
        if let Some(slot) = self.funcs.get_mut(at) {
            *slot = f;
        }
    }

    /// A cached traversal `key` was handed out: if it is still being
    /// built, or waits on one that is, the traversal being built now waits
    /// on that one too.
    fn wait_on(&mut self, key: &(Ty, Ty)) {
        let on = self
            .building
            .iter()
            .position(|(k, _)| k == key)
            .or_else(|| {
                self.provisional
                    .iter()
                    .find(|(k, _)| k == key)
                    .map(|&(_, on)| on)
            });
        if let (Some(on), Some((_, low))) = (on, self.building.last_mut()) {
            *low = (*low).min(on);
        }
    }

    /// Ends the traversal at stack index `at`, the innermost, which
    /// `failed` or was built. A failed one fails every traversal that
    /// waits on it; one that waits on an older one stays provisional with
    /// those waiting on it; any other is final, and so are they.
    fn finish(&mut self, at: usize, failed: Option<&String>) {
        let Some((key, low)) = self.building.drain(at..).next() else {
            return;
        };
        let (waiting, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.provisional)
            .into_iter()
            .partition(|&(_, on)| on >= at);
        self.provisional = rest;
        if let Some(why) = failed {
            for (k, _) in waiting.into_iter().chain(std::iter::once((key, low))) {
                self.causes.insert(k, Err(why.clone()));
            }
        } else if low < at {
            self.provisional
                .extend(waiting.into_iter().map(|(k, _)| (k, low)));
            self.provisional.push((key, low));
            if let Some((_, outer)) = self.building.last_mut() {
                *outer = (*outer).min(low);
            }
        }
    }
}

/// The error past one of lowering's limits.
pub(super) fn too_many() -> String {
    PAST_A_LIMIT.into()
}

/// The node for what lowering could not build, for reason `why`: past a
/// limit ([`too_many`]) it traps `OutOfMemory` when reached; anything
/// else is not built. Every lowering error becomes a node here.
pub(super) fn fail(why: String, loc: Loc) -> Expr {
    if why == PAST_A_LIMIT {
        Expr::Trap {
            kind: "OutOfMemory",
            message: why,
            loc,
        }
    } else {
        Expr::Unsupported { what: why, loc }
    }
}

pub(super) fn not_built(what: &str, issue: &str) -> String {
    format!("not built yet in the bootstrap interpreter: {what} ({issue})")
}

fn placeholder(name: String) -> ir::Func {
    ir::Func {
        name,
        loc: Loc::default(),
        params: Vec::new(),
        slots: 0,
        body: Expr::Unit,
        unsupported: Some("internal error: an instance that was not lowered".into()),
        contract: None,
        types: None,
    }
}

/// What one walk of a type finds (design 034).
#[derive(Default)]
struct Measure {
    nodes: usize,
    /// Past [`MAX_TYPE_NODES`] or [`MAX_TYPE_DEPTH`]: the walk stopped.
    over: bool,
    param: bool,
    /// A part the checker could not settle.
    open: bool,
}

fn measure(t: &Ty) -> Measure {
    fn walk(t: &Ty, d: usize, m: &mut Measure) {
        if m.over {
            return;
        }
        m.nodes += 1;
        if m.nodes > MAX_TYPE_NODES || d > MAX_TYPE_DEPTH {
            m.over = true;
            return;
        }
        match t {
            Ty::Param(_) => m.param = true,
            Ty::Var(_) | Ty::Unknown => m.open = true,
            Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                a.iter().for_each(|x| walk(x, d + 1, m));
            }
            Ty::Fn(ps, r) => {
                ps.iter().for_each(|(_, p)| walk(p, d + 1, m));
                walk(r, d + 1, m);
            }
            Ty::Never | Ty::Unit | Ty::Prim(_) => {}
        }
    }
    let mut m = Measure::default();
    walk(t, 0, &mut m);
    m
}

/// Whether `t` is past the size an instance's type may have: too deep,
/// or too many parts (a type that doubles with each call).
pub(super) fn too_big(t: &Ty) -> bool {
    measure(t).over
}

/// Whether `t` names no type parameter and nothing undecided.
pub(super) fn concrete(t: &Ty) -> bool {
    let m = measure(t);
    !(m.over || m.param || m.open)
}

/// Whether `t` has a part the checker could not settle, and no type
/// parameter.
pub(super) fn undecided(t: &Ty) -> bool {
    let m = measure(t);
    !m.over && m.open && !m.param
}

/// `t` with the type parameters of `map` replaced.
pub(super) fn apply(map: &[(ParamId, Ty)], t: &Ty) -> Ty {
    if map.is_empty() {
        return t.clone();
    }
    subst(
        t,
        &|p| map.iter().find(|(q, _)| q == p).map(|(_, x)| x.clone()),
        0,
    )
}

/// The function that runs `(unit, node)` with type arguments `pairs`:
/// the one lowering of a declaration that has none, else its instance.
pub(super) fn instance(
    cx: &Cx<'_>,
    unit: usize,
    node: u32,
    pairs: Vec<(ParamId, Ty)>,
) -> Result<FuncId, String> {
    if !cx.ids.generic.contains(&(unit, node)) {
        return cx
            .ids
            .funcs
            .get(&(unit, node))
            .copied()
            .ok_or_else(|| not_built("a call of a foreign function", "foreign code"));
    }
    let base = cx.ids.names.get(&(unit, node)).cloned().unwrap_or_default();
    queued(cx, (unit, node, Role::Decl), pairs, |targs| {
        format!("{base}{targs}")
    })
}

/// What each type parameter of the record type with invariant `inv` stands
/// for in its instance `ty`.
pub(super) fn type_pairs(cx: &Cx<'_>, inv: Invariant, ty: &Ty) -> Vec<(ParamId, Ty)> {
    let Ty::Named(_, args) = ty else {
        return Vec::new();
    };
    let params = (cx.env.module_of(inv.unit)).map(|m| cx.env.decl_type(m, inv.unit, inv.decl).1);
    (params.into_iter().flatten())
        .zip(args.iter().cloned())
        .collect()
}

/// The function `role` of record type `ty`, whose invariant is `inv`: made
/// on first use for each instance of the type, a plain one included, with
/// type arguments `pairs`.
pub(super) fn record_fn(
    cx: &Cx<'_>,
    inv: Invariant,
    ty: &Ty,
    role: Role,
    pairs: Vec<(ParamId, Ty)>,
) -> Result<FuncId, String> {
    let base = member_key(cx, ty)
        .and_then(|(id, _)| cx.prog_types.get(id as usize))
        .map_or("", |t| t.name.as_str());
    let member = match role {
        Role::Make => "make",
        Role::Holds => "holds",
        Role::Invariant | Role::Decl => "invariant",
    };
    queued(cx, (inv.unit, inv.decl, role), pairs, |targs| {
        format!("{base}{targs}.{member}")
    })
}

/// The one function of `(unit, node, role)` with type arguments `pairs`,
/// queued to be lowered on first use. `name` gives its name from its type
/// arguments as text, empty for none.
fn queued(
    cx: &Cx<'_>,
    (unit, node, role): (usize, u32, Role),
    pairs: Vec<(ParamId, Ty)>,
    name: impl Fn(&str) -> String,
) -> Result<FuncId, String> {
    let tys: Vec<Ty> = pairs.iter().map(|(_, t)| t.clone()).collect();
    if tys.iter().any(too_big) {
        return Err(too_many());
    }
    if !tys.iter().all(concrete) {
        return Err("internal error: a generic call whose type arguments are not known".into());
    }
    let key = (unit, node, role, tys);
    let mut m = cx.mono.borrow_mut();
    if let Some(&id) = m.instances.get(&key) {
        return Ok(id);
    }
    let made = m.per_decl.entry((unit, node)).or_default();
    if *made >= MAX_PER_DECL {
        return Err(too_many());
    }
    *made += 1;
    let shown: Vec<String> = key.3.iter().map(|t| cx.env.show_ty(unit, t)).collect();
    let name = if shown.is_empty() {
        name("")
    } else {
        name(&format!("<{}>", shown.join(", ")))
    };
    let id = m.alloc(placeholder(name.clone()))?;
    m.instances.insert(key, id);
    if role == Role::Decl {
        m.made.push(Made {
            unit,
            node,
            pairs: pairs.clone(),
        });
    }
    m.queue.push(Pending {
        id,
        unit,
        node,
        role,
        name,
        map: pairs,
    });
    Ok(id)
}

/// A built-in implementation of a prelude interface (DOC-SPEC 6).
#[derive(Clone, Copy, Debug)]
pub(super) enum Builtin {
    Cmp,
    Show,
    /// The operator, and whether it checks its integer result (design 437).
    Arith(BinOp, Overflow),
}

/// What a call through an interface runs for one `Self`.
#[derive(Clone, Debug)]
pub(super) enum Target {
    Func(FuncId),
    Builtin(Builtin),
    /// An error union: the member's, chosen by the member held.
    Union(Vec<(TypeId, TypeArgs, Target)>),
    /// What cannot run, with its message.
    Fail(String),
}

/// The implementation of `iface.member` for concrete `t`, found once per
/// package: the answer depends only on the three.
pub(super) fn resolve(cx: &Cx<'_>, iface: &Def, member: &str, t: &Ty) -> Target {
    let key = (iface.clone(), member.to_string(), t.clone());
    // Released before computing: an instance borrows `mono` too.
    let hit = cx.mono.borrow().resolved.get(&key).cloned();
    if let Some(hit) = hit {
        return hit;
    }
    let found = find_target(cx, iface, member, t);
    cx.mono.borrow_mut().resolved.insert(key, found.clone());
    found
}

fn find_target(cx: &Cx<'_>, iface: &Def, member: &str, t: &Ty) -> Target {
    if too_big(t) {
        return Target::Fail(too_many());
    }
    if !concrete(t) {
        return Target::Fail(format!(
            "internal error: `{member}` through an interface on a type not known here"
        ));
    }
    if let Ty::Union(ms) = t {
        let mut arms = Vec::new();
        for m in ms {
            let Some((ty, targs)) = member_key(cx, m) else {
                return Target::Fail(not_built(
                    &format!("a union member `{}`", cx.env.show_ty(0, m)),
                    "step 5",
                ));
            };
            arms.push((ty, targs, resolve(cx, iface, member, m)));
        }
        return Target::Union(arms);
    }
    if let Some(e) = cx.env.impl_for(t, iface) {
        return through_impl(cx, e.unit, e.node, &e.target, e.methods.get(member), t);
    }
    if let Some(e) = cx.env.fn_impls(t).find(|e| e.iface.as_ref() == Some(iface)) {
        return through_impl(cx, e.unit, e.node, &e.target, e.methods.get(member), t);
    }
    match builtin(cx, iface, member, t) {
        Some(b) => Target::Builtin(b),
        // The checker lets an untyped std body through (#149); a std type
        // with no such implementation is not built rather than an error.
        None if matches!(t, Ty::Named(Def::Std(..), _)) => Target::Fail(not_built(
            &format!("`{member}` of `{}`", cx.env.show_ty(0, t)),
            "#149",
        )),
        None => Target::Fail(format!(
            "internal error: no implementation of `{member}` for `{}`",
            cx.env.show_ty(0, t)
        )),
    }
}

/// The instance of an impl's method for `t`: the impl's parameters bound
/// by matching its target against `t`, or against the nearest level of
/// `t`'s refinement chain it fits when the impl is that level's.
fn through_impl(
    cx: &Cx<'_>,
    unit: usize,
    imp: u32,
    target: &Ty,
    method: Option<&Item>,
    t: &Ty,
) -> Target {
    let Some(it) = method else {
        return Target::Fail("internal error: an impl that lacks the method".into());
    };
    let fitted = cx.env.levels(t).find_map(|level| {
        let mut binds = Vec::new();
        fit(target, imp, &level, 0, &mut binds).then_some(binds)
    });
    let Some(binds) = fitted else {
        return Target::Fail("internal error: an impl that does not fit".into());
    };
    let sig = cx.env.item_sig(it);
    let mut pairs = Vec::new();
    for p in &sig.tparams {
        if p.owner != imp || p.unit != unit {
            // An interface's methods have none (DOC-SPEC 6, `FnSig`), and
            // an impl method that differs from its interface is E0230.
            return Target::Fail(
                "internal error: an impl method with type parameters of its own".into(),
            );
        }
        match binds.iter().find(|(i, _)| *i == p.index) {
            Some((_, b)) => pairs.push((p.clone(), b.clone())),
            None => return Target::Fail("internal error: an impl parameter not bound".into()),
        }
    }
    match instance(cx, it.unit, it.node, pairs) {
        Ok(id) => Target::Func(id),
        Err(why) => Target::Fail(why),
    }
}

/// The built-in implementation of `iface.member` for `t` (a refinement
/// through its base), if there is one.
fn builtin(cx: &Cx<'_>, iface: &Def, member: &str, t: &Ty) -> Option<Builtin> {
    let Def::Prelude(i) = iface else {
        return None;
    };
    let root = cx.env.root(t);
    let num = |p: &Prim| p.is_int() || p.is_float();
    // A method form or generic operator is never proved to fit.
    let arith = |op: BinOp, p: &Prim| {
        let overflow = if p.is_int() {
            Overflow::Checked
        } else {
            Overflow::None
        };
        Some(Builtin::Arith(op, overflow))
    };
    match (*i, member, &root) {
        ("Ord", "cmp", Ty::Prim(p)) if *p != Prim::Bool => Some(Builtin::Cmp),
        ("Show", "show", Ty::Prim(p)) if *p != Prim::Bytes => Some(Builtin::Show),
        ("Show", "show", Ty::Unit) => Some(Builtin::Show),
        ("Add", "add", Ty::Prim(p)) if num(p) => arith(BinOp::Add, p),
        ("Sub", "sub", Ty::Prim(p)) if num(p) => arith(BinOp::Sub, p),
        ("Mul", "mul", Ty::Prim(p)) if num(p) => arith(BinOp::Mul, p),
        // `Duration` and `Instant` (DOC-SPEC 13; decision SM-5), and the
        // `Show` every std error type and `Cancelled` have (DOC-SPEC 3;
        // decision SM-6).
        ("Ord", "cmp", Ty::Named(Def::Std("time", "Duration" | "Instant"), _)) => {
            Some(Builtin::Cmp)
        }
        ("Add", "add", Ty::Named(Def::Std("time", "Duration"), _)) => {
            Some(Builtin::Arith(BinOp::Add, Overflow::None))
        }
        ("Sub", "sub", Ty::Named(Def::Std("time", "Duration"), _)) => {
            Some(Builtin::Arith(BinOp::Sub, Overflow::None))
        }
        ("Show", "show", Ty::Named(Def::Std("time", "Duration"), _)) => Some(Builtin::Show),
        // Only the error types: a std record or sum has no derived `Show`
        // (DOC-SPEC 4), and the checker rejects `f"{platform}"` (E0240).
        ("Show", "show", Ty::Named(Def::Std(m, n), _))
            if crate::types::std_sigs::std_error(m, n)
                && cx.ids.std.contains_key(&(*m, (*n).to_string())) =>
        {
            Some(Builtin::Show)
        }
        ("Show", "show", Ty::Named(Def::Prelude("Cancelled" | "Trap"), _)) => Some(Builtin::Show),
        _ => None,
    }
}

/// The interned id of a package generic type's arguments. Type arguments
/// are invariant (DOC-SPEC 4), so `Box<Pct>` and `Box<Int>` are two
/// members and keep two ids; the text names definitions, so one type has
/// one id in every file (design 034).
pub(super) fn type_args(cx: &Cx<'_>, args: &[Ty]) -> TypeArgs {
    if args.is_empty() || !args.iter().all(concrete) {
        return 0;
    }
    let key = format!("{args:?}");
    let mut m = cx.mono.borrow_mut();
    if let Some(&id) = m.type_arg_ids.get(&key) {
        return id;
    }
    let id = u32::try_from(m.type_args.len()).unwrap_or(0);
    m.type_args.push(key.clone());
    let tys = args
        .iter()
        .map(|a| super::valty::val_ty(cx.ids, cx.env, a, &[]))
        .collect();
    m.type_arg_tys.push(tys);
    m.type_arg_ids.insert(key, id);
    id
}

/// The type and type arguments that name union member `t`.
pub(super) fn member_key(cx: &Cx<'_>, t: &Ty) -> Option<(TypeId, TypeArgs)> {
    match t {
        Ty::Named(Def::Pkg { module, name }, args) => {
            let ty = cx.ids.types.get(&(*module, name.to_string())).copied()?;
            Some((ty, type_args(cx, args)))
        }
        // A std error type (design 037), or `collections.Id` and `Slots`,
        // which have type arguments (design 939).
        Ty::Named(Def::Std(m, n), args) => {
            let ty = cx.ids.std.get(&(*m, (*n).to_string())).copied()?;
            Some((ty, type_args(cx, args)))
        }
        // A prelude member UN-10 allows (design 750): no type arguments.
        Ty::Named(Def::Prelude(p @ ("Cancelled" | "Trap" | "Ordering" | "TrapKind")), _) => {
            Some((cx.ids.prelude.get(p).copied()?, 0))
        }
        _ => None,
    }
}

// ---- find_cause ----

/// The function that searches a value of type `e` for a `want`
/// (DOC-SPEC 9): a fixed traversal from the declared type, made once per
/// pair, so a recursive type gives a recursive function. When a part of
/// the traversal cannot be built (past a limit, say), the whole of it is
/// the error, and so is every traversal that leads into it: the call of
/// `find_cause` fails at its own site.
pub(super) fn cause_fn(cx: &Cx<'_>, e: &Ty, want: &Ty) -> Result<FuncId, String> {
    if too_big(e) || too_big(want) {
        return Err(too_many());
    }
    if !concrete(e) || !concrete(want) {
        return Err("internal error: `find_cause` on a type not known here".into());
    }
    let key = (e.clone(), want.clone());
    {
        let mut m = cx.mono.borrow_mut();
        if let Some(found) = m.causes.get(&key).cloned() {
            if found.is_ok() {
                m.wait_on(&key);
            }
            return found;
        }
    }
    let name = format!(
        "find_cause<{}> in {}",
        cx.env.show_ty(0, want),
        cx.env.show_ty(0, e)
    );
    let (id, at) = {
        let mut m = cx.mono.borrow_mut();
        let id = m.alloc(placeholder(name.clone()))?;
        m.causes.insert(key.clone(), Ok(id));
        let at = m.building.len();
        m.building.push((key, at));
        (id, at)
    };
    let mut slots = 1;
    let built = cause_body(cx, e, want, &mut slots);
    let mut m = cx.mono.borrow_mut();
    // A failed body is never run: every traversal that refers to it fails
    // with it (`Mono::finish`).
    let (body, failed) = match built {
        Ok(b) => {
            m.finish(at, None);
            (b, None)
        }
        Err(why) => {
            m.finish(at, Some(&why));
            (fail(why.clone(), Loc::default()), Some(why))
        }
    };
    m.set(
        id,
        ir::Func {
            name,
            loc: Loc::default(),
            params: vec![ir::Param {
                slot: 0,
                mode: ir::Mode::Read,
            }],
            slots,
            body,
            unsupported: None,
            contract: None,
            types: None,
        },
    );
    failed.map_or(Ok(id), Err)
}

fn some(cx: &Cx<'_>, v: Expr) -> Expr {
    let ty = cx.ids.prelude.get("Option").copied().unwrap_or_default();
    Expr::Construct {
        ty,
        targs: 0,
        variant: Some(0),
        args: vec![v],
    }
}

fn none(cx: &Cx<'_>) -> Expr {
    let ty = cx.ids.prelude.get("Option").copied().unwrap_or_default();
    Expr::Construct {
        ty,
        targs: 0,
        variant: Some(1),
        args: Vec::new(),
    }
}

fn ctor_pat(name: &str, fields: Vec<(FieldKey, Pat)>) -> Pat {
    Pat::Ctor {
        name: name.to_string(),
        fields,
    }
}

fn call(func: FuncId, arg: Expr) -> Expr {
    Expr::Call {
        func,
        args: vec![ir::Arg::Value(arg)],
        loc: Loc::default(),
        proved: Box::default(),
    }
}

/// The traversal of a value in slot 0 of type `e`.
fn cause_body(cx: &Cx<'_>, e: &Ty, want: &Ty, slots: &mut u32) -> Result<Expr, String> {
    let env = cx.env;
    if e == want || env.refinement_base(e).as_ref() == Some(want) {
        return Ok(some(cx, Expr::Local(0)));
    }
    let can = |t: &Ty| env.cause_occurs(t, want) != crate::types::Tri::No;
    match e {
        Ty::Union(ms) => {
            let mut arms = Vec::new();
            for m in ms.iter().filter(|m| can(m)) {
                let Some((ty, targs)) = member_key(cx, m) else {
                    return Err(not_built(
                        "a union member that is no package type",
                        "step 5",
                    ));
                };
                let f = cause_fn(cx, m, want)?;
                let pat = Pat::Is {
                    ty,
                    targs,
                    pat: Box::new(Pat::Wild),
                };
                arms.push((pat, call(f, Expr::Local(0))));
            }
            arms.push((Pat::Wild, none(cx)));
            Ok(Expr::Match {
                scrutinee: Box::new(Expr::Local(0)),
                arms,
                loc: Loc::default(),
            })
        }
        Ty::Named(Def::Prelude("Option"), args) => {
            let Some(x) = args.first().filter(|x| can(x)) else {
                return Ok(none(cx));
            };
            let f = cause_fn(cx, x, want)?;
            let s = *slots;
            *slots += 1;
            Ok(Expr::Match {
                scrutinee: Box::new(Expr::Local(0)),
                arms: vec![
                    (
                        ctor_pat("Some", vec![(FieldKey::Only, Pat::Bind(s))]),
                        call(f, Expr::Local(s)),
                    ),
                    (Pat::Wild, none(cx)),
                ],
                loc: Loc::default(),
            })
        }
        Ty::Named(Def::Pkg { .. } | Def::Std(..), _) => match named_shape(cx, e) {
            Shaped::Sum(vs) => {
                let mut arms = Vec::new();
                for (variant, fields) in &vs {
                    let body = cause_fields(cx, fields, want, slots)?;
                    arms.push((ctor_pat(variant, Vec::new()), body));
                }
                arms.push((Pat::Wild, none(cx)));
                Ok(Expr::Match {
                    scrutinee: Box::new(Expr::Local(0)),
                    arms,
                    loc: Loc::default(),
                })
            }
            Shaped::Fields(fields) => cause_fields(cx, &fields, want, slots),
            Shaped::Opaque => Ok(none(cx)),
        },
        _ => Ok(none(cx)),
    }
}

/// The fields a named error type keeps its cause in: per variant of a
/// sum, or its own.
enum Shaped {
    Sum(Vec<(String, Vec<(String, Ty)>)>),
    Fields(Vec<(String, Ty)>),
    Opaque,
}

/// A package or std type's [`Shaped`]. A std error keeps its cause in a
/// field too: `stream.Error.File` holds the `fs.Error` (DOC-SPEC 13,
/// "Streams").
fn named_shape(cx: &Cx<'_>, e: &Ty) -> Shaped {
    let env = cx.env;
    match e {
        Ty::Named(Def::Pkg { module, name }, args) => {
            let Some(&ty) = cx.ids.types.get(&(*module, name.to_string())) else {
                return Shaped::Opaque;
            };
            match cx.prog_types.get(ty as usize).map(|t| &t.shape) {
                Some(Shape::Sum(vs)) => Shaped::Sum(
                    vs.iter()
                        .filter_map(|v| {
                            let c = env.pkg_ctor(*module, &v.name)?;
                            let map: Vec<(ParamId, Ty)> = c
                                .tparams
                                .iter()
                                .cloned()
                                .zip(args.iter().cloned())
                                .collect();
                            let fields = c
                                .fields
                                .iter()
                                .map(|(l, t)| (l.clone(), apply(&map, t)))
                                .collect();
                            Some((v.name.to_string(), fields))
                        })
                        .collect(),
                ),
                Some(Shape::Record(_) | Shape::Newtype) => {
                    Shaped::Fields(env.fields(e).unwrap_or_default())
                }
                Some(Shape::Foreign { .. }) | None => Shaped::Opaque,
            }
        }
        Ty::Named(Def::Std(m, n), _) => match env.std.shape(m, n).cloned() {
            Some(StdShape::Sum(vs)) => Shaped::Sum(
                vs.into_iter()
                    .map(|(v, fields)| (v.to_string(), fields))
                    .collect(),
            ),
            Some(StdShape::Record(fields)) => Shaped::Fields(fields),
            Some(StdShape::Newtype(_)) | None => Shaped::Opaque,
        },
        _ => Shaped::Opaque,
    }
}

/// Each field of the value in slot 0 that may hold a `want`, in order,
/// depth first: the first found, else `None`.
fn cause_fields(
    cx: &Cx<'_>,
    fields: &[(String, Ty)],
    want: &Ty,
    slots: &mut u32,
) -> Result<Expr, String> {
    let mut acc = none(cx);
    for (name, t) in fields.iter().rev() {
        if cx.env.cause_occurs(t, want) == crate::types::Tri::No {
            continue;
        }
        let f = cause_fn(cx, t, want)?;
        let s = *slots;
        *slots += 1;
        let field = Expr::Field {
            base: Box::new(Expr::Local(0)),
            name: name.clone(),
            loc: Loc::default(),
        };
        acc = Expr::Block {
            stmts: vec![Stmt::Let(Pat::Bind(s), call(f, field))],
            tail: Some(Box::new(Expr::Match {
                scrutinee: Box::new(Expr::Local(s)),
                arms: vec![
                    (ctor_pat("None", Vec::new()), acc),
                    (Pat::Wild, Expr::Local(s)),
                ],
                loc: Loc::default(),
            })),
        };
    }
    Ok(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The limit's error is the one [`fail`] turns into a trap; any other
    /// stays not built.
    #[test]
    fn only_the_limit_error_traps() {
        let loc = Loc {
            line: 3,
            ..Loc::default()
        };
        match fail(too_many(), loc) {
            Expr::Trap {
                kind,
                message,
                loc: at,
            } => {
                assert_eq!(kind, "OutOfMemory");
                assert_eq!(message, too_many());
                assert_eq!(at, loc);
            }
            other => panic!("not a trap: {other:?}"),
        }
        let other = not_built("something", "#1");
        assert!(matches!(fail(other, loc), Expr::Unsupported { .. }));
    }

    /// Past the instance limit, a law test's function still exists, keeps
    /// its name and parameters, and traps `OutOfMemory`.
    #[test]
    fn add_past_the_limit_traps() {
        let mut m = Mono::new(7);
        m.funcs = (0..MAX_INSTANCES)
            .map(|i| placeholder(i.to_string()))
            .collect();
        let loc = Loc {
            line: 4,
            ..Loc::default()
        };
        let f = ir::Func {
            name: "app.T.Add.commutative".into(),
            loc,
            params: vec![ir::Param {
                slot: 0,
                mode: ir::Mode::Read,
            }],
            slots: 1,
            body: Expr::Unit,
            unsupported: None,
            contract: None,
            types: None,
        };
        let id = m.add(f);
        let at = (id - m.base) as usize;
        assert_eq!(at, MAX_INSTANCES);
        let made = m.funcs.get(at).expect("a function behind the id");
        assert_eq!(made.name, "app.T.Add.commutative");
        assert_eq!(made.params.len(), 1);
        assert!(matches!(
            &made.body,
            Expr::Trap {
                kind: "OutOfMemory",
                ..
            }
        ));
    }
}
