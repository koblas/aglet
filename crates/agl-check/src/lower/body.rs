//! Lowering one function or constant body (design note 028).

use super::codec;
use super::mono::{self, Builtin, Mono, Target};
use super::valty;
use super::{Checks, Ids};
use crate::items::{Item, ItemKind};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::Mode as TyMode;
use crate::types::std_sigs::is_caller;
use crate::types::{Def, Dispatch, Env, Facts, ParamId, Prim, RefineOf, StdSigs, Tri, Ty};
use agl_ir::walk::{changed, read_place};
use agl_ir::{
    self as ir, Arg, BinOp, Expr, FieldKey, FloatTy, FuncId, IntTy, ItemRelease, Known, Loc,
    MAX_DEPTH, Mode, OrdBy, Overflow, Pat, Place, Shape, Stmt, TestOp, TypeInfo, UnOp,
};
use agl_syntax::{Child, Keyword, Punct, SourceFile, Span, SyntaxKind, TokenKind};
use std::cell::RefCell;
use std::collections::HashMap;

mod caller;
mod captures;
mod invariant;

pub(super) use caller::main_over_io;

pub(super) use invariant::{fields_read, record_fn};

/// What every body of one file reads.
pub(super) struct Cx<'a> {
    pub(super) ast: Ast<'a>,
    pub(super) file: u32,
    pub(super) source: &'a SourceFile,
    pub(super) res: Option<&'a Resolved>,
    pub(super) facts: Option<&'a Facts>,
    pub(super) ids: &'a Ids,
    pub(super) prog_types: &'a [TypeInfo],
    /// The std members called so far, `Program::std`.
    pub(super) std: &'a RefCell<Vec<ir::StdRef>>,
    /// The lambdas lowered so far, `Program::lambdas`.
    pub(super) lambdas: &'a RefCell<Vec<ir::Lambda>>,
    pub(super) env: &'a Env<'a>,
    /// The instances made so far (design 034).
    pub(super) mono: &'a RefCell<Mono>,
    pub(super) checks: Checks,
}

/// A lambda being lowered: a frame of its own, numbered densely from 0
/// (decision CL-1, design 348).
#[derive(Default)]
struct Open {
    /// Binding id to slot, for the bindings this lambda makes.
    slots: HashMap<usize, u32>,
    next: u32,
    /// Each capture, in the order first read: its slot in the enclosing
    /// frame and in this one.
    captures: Vec<(u32, u32)>,
    /// The type of each slot a binding or capture fills (design 713).
    slot_tys: HashMap<u32, Ty>,
    /// What the source calls each slot it binds.
    names: HashMap<u32, ir::SlotName>,
}

/// The state of one body: its frames' slots.
struct Body<'c, 'a> {
    cx: &'c Cx<'a>,
    /// Binding id to slot, in the function's own frame.
    slots: HashMap<usize, u32>,
    next: u32,
    /// The receiver's slot in a method, in the function's own frame.
    self_slot: Option<u32>,
    depth: u32,
    /// A binding the name walk did not record was met: see `lost_binding`.
    lost: bool,
    /// The lambdas open around the node being lowered, innermost last:
    /// frame `k` is `open[k - 1]`, frame 0 the function's own.
    open: Vec<Open>,
    /// What each type parameter stands for in this instance.
    map: Vec<(ParamId, Ty)>,
    /// While an `ensures` clause is lowered: the slot `result` reads, and
    /// each `old(e)` met so far with its slot, all in the function's own
    /// frame.
    ensures: Option<(u32, Vec<(u32, Expr)>)>,
    /// While the argument of an `old(e)` is lowered.
    in_old: bool,
    /// The slot of the innermost `Err(...)` match arm around the node being
    /// lowered, in this function or lambda body: an `Err(...)` there
    /// continues the matched error's return trace (decision TR-3).
    err_arm: Option<u32>,
    /// The type of each slot of the function's own frame that a binding
    /// or the receiver fills, in this instance (design 707).
    slot_tys: HashMap<u32, Ty>,
    /// What the source calls each slot of that frame that it binds.
    names: HashMap<u32, ir::SlotName>,
    /// The types of the lambdas lowered so far (design 713).
    lambda_tys: Vec<ir::LambdaTypes>,
    /// The fields captured by the `update` bodies open around the node
    /// being lowered.
    captured: Vec<captures::Captured>,
}

use mono::not_built;

/// A use of std member `owner.name`, with what each type parameter in scope
/// of its signature stands for.
#[derive(Clone, Copy)]
struct StdAt<'t> {
    owner: &'static str,
    name: &'t str,
    targs: &'t [(ParamId, Ty)],
}

impl<'t> StdAt<'t> {
    /// What the parameter named `param` stands for.
    fn targ(self, param: &str) -> Option<&'t Ty> {
        self.targs
            .iter()
            .find(|(p, _)| &*p.name == param)
            .map(|(_, t)| t)
    }

    /// The type of the capability its `C` is, for a member over `C`.
    fn caller(self) -> Option<&'t Ty> {
        let mut all = self.targs.iter();
        all.find(|(p, _)| is_caller(p)).map(|(_, t)| t)
    }
}

/// What a std member runs besides its own code.
struct StdUses {
    ord: Option<OrdBy>,
    codec: Option<ir::CodecId>,
    stream: Option<ir::StreamImpl>,
}

impl StdUses {
    /// The call of std member `op` of `Program::std`.
    fn expr(
        self,
        op: u32,
        args: Vec<Arg>,
        loc: Loc,
        overflow: Overflow,
        count: Option<Box<ir::Known>>,
    ) -> Expr {
        Expr::Std {
            op,
            args,
            loc,
            ord: self.ord,
            codec: self.codec,
            stream: self.stream,
            overflow,
            count,
        }
    }
}

/// Lowers function or method `f`, as the instance `map` gives its type
/// parameters (empty for one that has none).
pub(super) fn function(cx: &Cx<'_>, f: u32, name: String, map: Vec<(ParamId, Ty)>) -> ir::Func {
    let mut b = Body::new(cx);
    b.map = map;
    let loc = b.loc(f);
    // A foreign function has no body, so the walk binds no parameter: each
    // gets a slot of its own, which its stand-in receives.
    let foreign = cx.ast.kind(f) == Some(SyntaxKind::ForeignDecl);
    let unit = cx.file as usize;
    let scope = cx.env.item_scope(unit, f);
    let sig = cx.env.sig(unit, f, scope.as_ref());
    let mut params = Vec::new();
    let mut names = Vec::new();
    if let Some(list) = cx.ast.node_of(f, SyntaxKind::ParamList) {
        for p in cx.ast.nodes(list) {
            if cx.ast.kind(p) != Some(SyntaxKind::Param) {
                continue;
            }
            let mode = if cx.ast.has_keyword(p, Keyword::Mut) {
                Mode::Mut
            } else if cx.ast.has_keyword(p, Keyword::Take) {
                Mode::Take
            } else {
                Mode::Read
            };
            let slot = if cx.ast.has_keyword(p, Keyword::SelfValue) {
                let s = b.fresh();
                b.self_slot = Some(s);
                b.name_slot(s, p);
                if let Some((_, t)) = &sig.receiver {
                    let t = b.ty(t);
                    b.slot_tys.insert(s, t);
                }
                s
            } else if foreign {
                b.fresh()
            } else {
                b.binding(p)
            };
            params.push(ir::Param { slot, mode });
            let shown = if cx.ast.has_keyword(p, Keyword::SelfValue) {
                "self".to_string()
            } else {
                cx.ast
                    .lower(p)
                    .map_or_else(String::new, |t| cx.ast.text(t).to_string())
            };
            names.push((shown, slot));
        }
    }
    let foreign = foreign
        .then(|| cx.ids.funcs.get(&(cx.file as usize, f)).copied())
        .flatten();
    let body = match (cx.ast.node_of(f, SyntaxKind::Block), foreign) {
        (Some(blk), _) => b.expr(blk),
        (None, Some(func)) => Expr::Foreign {
            func,
            private: !cx.ast.has_keyword(f, Keyword::Pub)
                && cx
                    .env
                    .units
                    .get(cx.file as usize)
                    .is_some_and(|u| u.package != 0),
            loc,
        },
        (None, None) => Expr::Unsupported {
            what: not_built("a function with no body", "foreign code"),
            loc,
        },
    };
    let contract = b.contract(f, names);
    let unsupported = b.lost.then(lost_binding);
    let types = Some(b.frame_types(&sig.result));
    ir::Func {
        name,
        loc,
        params,
        slots: b.next,
        body,
        unsupported,
        contract,
        types,
    }
}

/// A function of one parameter of type `ty` that returns its `Show` text:
/// how `agl run` shows the error `main`, declaration `f`, returns
/// (decision AR-2).
pub(super) fn show_err(cx: &Cx<'_>, f: u32, ty: &Ty) -> ir::Func {
    let mut b = Body::new(cx);
    let loc = b.loc(f);
    let slot = b.fresh();
    let target = mono::resolve(cx, &Def::Prelude("Show"), "show", ty);
    let body = b.run(target, vec![Arg::Value(Expr::Local(slot))], loc);
    b.slot_tys.insert(slot, ty.clone());
    let types = Some(b.frame_types(&Ty::Prim(Prim::String)));
    ir::Func {
        types,
        name: "main.show_err".to_string(),
        loc,
        params: vec![ir::Param {
            slot,
            mode: Mode::Read,
        }],
        slots: b.next,
        body,
        unsupported: None,
        contract: None,
    }
}

/// The text of string literal `n` with no interpolation; `None` for one
/// with any.
pub(super) fn plain_text(ast: &Ast<'_>, n: u32) -> Option<String> {
    if ast.node_of(n, SyntaxKind::Interp).is_some() {
        return None;
    }
    let mut s = String::new();
    for t in ast.tokens(n) {
        let tok = ast.token(t)?;
        match tok.kind {
            TokenKind::StrStart(_) | TokenKind::StrEnd => {}
            TokenKind::StrPart => match &tok.value {
                Some(v) => s.push_str(v),
                None => s.push_str(ast.text(t)),
            },
            _ => return None,
        }
    }
    Some(s)
}

/// The C symbol a `foreign` declaration `n` binds.
pub(super) fn foreign_symbol(ast: &Ast<'_>, n: u32) -> Option<String> {
    plain_text(ast, ast.node_of(n, SyntaxKind::StringLit)?)
}

/// The reason a body with a binding the name walk did not record cannot
/// run: its reads and writes would go to a slot no name shares.
fn lost_binding() -> String {
    "internal error: a binding with no name".into()
}

fn is_contract(ast: &Ast<'_>, clause: u32) -> bool {
    ast.has_keyword(clause, Keyword::Requires) || ast.has_keyword(clause, Keyword::Ensures)
}

/// The initializer of `ConstDecl` node `c`: its last child that is not a
/// type.
pub(crate) fn const_value(ast: &Ast<'_>, c: u32) -> Option<u32> {
    ast.nodes(c)
        .filter(|&n| !ast.kind(n).is_some_and(SyntaxKind::is_type))
        .last()
}

/// Constant `c`, of declared type `ty`.
pub(super) fn constant(cx: &Cx<'_>, c: u32, name: String, ty: &Ty) -> ir::Const {
    let mut b = Body::new(cx);
    let loc = b.loc(c);
    let body = match const_value(&cx.ast, c) {
        Some(v) => {
            let e = b.expr(v);
            if b.lost {
                Expr::Unsupported {
                    what: lost_binding(),
                    loc,
                }
            } else {
                e
            }
        }
        None => Expr::Unsupported {
            what: "internal error: a constant with no value".into(),
            loc,
        },
    };
    ir::Const {
        name,
        loc,
        slots: b.next,
        body,
        types: Some(b.frame_types(ty)),
    }
}

impl<'c, 'a> Body<'c, 'a> {
    fn new(cx: &'c Cx<'a>) -> Self {
        Body {
            cx,
            slots: HashMap::new(),
            next: 0,
            self_slot: None,
            depth: 0,
            lost: false,
            open: Vec::new(),
            map: Vec::new(),
            ensures: None,
            in_old: false,
            err_arm: None,
            slot_tys: HashMap::new(),
            names: HashMap::new(),
            lambda_tys: Vec::new(),
            captured: Vec::new(),
        }
    }

    /// The frame's types, the result's `ret` (design 707).
    fn frame_types(&self, ret: &Ty) -> Box<ir::FuncTypes> {
        let one = |t: Option<&Ty>| {
            t.map_or_else(valty::untyped, |t| {
                valty::val_ty(self.cx.ids, self.cx.env, t, &[])
            })
        };
        Box::new(ir::FuncTypes {
            slots: (0..self.next).map(|s| one(self.slot_tys.get(&s))).collect(),
            names: (0..self.next)
                .map(|s| self.names.get(&s).cloned())
                .collect(),
            ret: one(Some(&self.ty(ret))),
            lambdas: self.lambda_tys.clone(),
        })
    }

    /// The types of lambda `id`, node `n`, whose frame `open` is (design
    /// 713), its first parameter what `hand` hands it. A lambda the type
    /// pass did not type gets none.
    fn lambda_types(&mut self, n: u32, id: usize, open: &Open, hand: Option<caller::Hand>) {
        let Some(Ty::Fn(mut ps, ret)) = self.facts().and_then(|f| f.lambda_tys.get(&n)).cloned()
        else {
            return;
        };
        if let (Some(hand), Some((_, t))) = (hand, ps.first_mut()) {
            *t = hand.token();
        }
        self.lambda_frame(id, open, &ps, &ret);
    }

    /// Records the types of lambda `id`, whose frame `open` is, of
    /// parameters `ps` and result `ret`.
    fn lambda_frame(&mut self, id: usize, open: &Open, ps: &[(TyMode, Ty)], ret: &Ty) {
        let Ok(lambda) = u32::try_from(id) else {
            return;
        };
        let one = |t: &Ty| valty::val_ty(self.cx.ids, self.cx.env, &self.ty(t), &[]);
        let slots = (0..open.next)
            .map(|s| open.slot_tys.get(&s).map_or_else(valty::untyped, one))
            .collect();
        let params = ps
            .iter()
            .map(|(m, t)| (valty::ir_mode(*m), one(t)))
            .collect();
        let ret = one(ret);
        self.lambda_tys.push(ir::LambdaTypes {
            lambda,
            params,
            frame: ir::FuncTypes {
                slots,
                names: (0..open.next)
                    .map(|s| open.names.get(&s).cloned())
                    .collect(),
                ret,
                lambdas: Vec::new(),
            },
        });
    }

    /// Fact type `t` in this instance.
    fn ty(&self, t: &Ty) -> Ty {
        mono::apply(&self.map, t)
    }

    /// The function that runs item `it` called or named at `n`: its one
    /// lowering, or for a generic one the instance `n`'s type arguments
    /// give.
    fn func_of(&self, it: &Item, n: u32) -> Result<FuncId, String> {
        let pairs: Vec<(ParamId, Ty)> = self
            .facts()
            .and_then(|f| f.targs.get(&n))
            .map(|ps| ps.iter().map(|(p, t)| (p.clone(), self.ty(t))).collect())
            .unwrap_or_default();
        if self.cx.ids.generic.contains(&(it.unit, it.node)) && pairs.is_empty() {
            return Err("internal error: a generic call with no type arguments".into());
        }
        mono::instance(self.cx, it.unit, it.node, pairs)
    }

    /// The order std member `s` sorts and searches by (design 034, decision DI-2): its key's `Ord` for `SortedMap`
    /// and `sort_by`, its item's for the rest that order; `Ok(None)` for
    /// a member that uses none.
    fn std_ord(&self, s: StdAt<'_>) -> Result<Option<OrdBy>, String> {
        let name = s.name;
        let Some(param) = StdSigs::orders_by(s.owner, name) else {
            return Ok(None);
        };
        let Some(t) = s.targ(param) else {
            return Err(format!("internal error: no type for the order of `{name}`"));
        };
        // The checker reports an undecided item type (E0210, decision
        // T-9d), so checked input never reaches here.
        if mono::undecided(t) {
            return Err(format!(
                "internal error: the order of `{name}` at a type the checker did not settle"
            ));
        }
        match mono::resolve(self.cx, &Def::Prelude("Ord"), "cmp", t) {
            Target::Func(f) => Ok(Some(OrdBy::Func(f))),
            Target::Builtin(_) => Ok(Some(OrdBy::Builtin)),
            Target::Std { .. } | Target::Union(_) => {
                Err("internal error: an order that is no function".into())
            }
            Target::Fail(why) => Err(why),
        }
    }

    /// The JSON codec of std member `s`: its type argument `T`'s, for `json.encode`, `json.decode` and
    /// `http.json` (design 038); `Ok(None)` for every other member.
    fn std_codec(&self, s: StdAt<'_>) -> Result<Option<ir::CodecId>, String> {
        let (owner, name) = (s.owner, s.name);
        if !super::is_json_codec(owner, name) {
            return Ok(None);
        }
        match s.targ("T") {
            // Past the size limit, `codec` gives the limit's error.
            Some(t) if mono::concrete(t) || mono::too_big(t) => {
                // Before the codec, so a part it does not build is still
                // on the wire (design 167).
                if let Some(roots) = self.cx.mono.borrow_mut().json_roots.as_mut() {
                    roots.push(t.clone());
                }
                let id = codec::codec(self.cx, t);
                match codec::unbuilt(self.cx, id) {
                    Some(why) => Err(why),
                    None => Ok(Some(id)),
                }
            }
            // The checker reports an undecided `T` (E0210, decision T-9d),
            // so checked input never reaches here.
            Some(t) if mono::undecided(t) => Err(format!(
                "internal error: `{owner}.{name}` of a type the checker did not settle"
            )),
            _ => Err(format!("internal error: no type for the codec of `{name}`")),
        }
    }

    /// The codec `t.forall<T>` at callee `callee` generates `T` by
    /// (designs 037 and 427), or why it cannot: a codec that is not built.
    fn forall_codec(&self, callee: u32) -> Result<ir::CodecId, String> {
        let t = self
            .facts()
            .and_then(|f| f.targs.get(&callee))
            .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == "T"))
            .map(|(_, t)| self.ty(t));
        let Some(t) = t else {
            return Err("internal error: no type for `t.forall`".into());
        };
        // The checker reports an undecided `T` (E0210) and makes it
        // `Unknown`, so checked input never reaches here.
        if !mono::concrete(&t) && !mono::too_big(&t) {
            return Err("internal error: `t.forall` of a type the checker did not settle".into());
        }
        let id = codec::codec(self.cx, &t);
        match codec::unbuilt(self.cx, id) {
            Some(why) => Err(why),
            None => Ok(id),
        }
    }

    /// Runs `target` with `args`, the receiver first.
    fn run(&mut self, target: Target, args: Vec<Arg>, loc: Loc) -> Expr {
        let value = |a: Arg| match a {
            Arg::Value(e) => e,
            Arg::Mut(p) => place_expr(p),
        };
        match target {
            Target::Func(func) => Expr::Call {
                func,
                args,
                loc,
                proved: Box::default(),
            },
            Target::Fail(what) => mono::fail(what, loc),
            Target::Std { owner, name, targs } => {
                let s = StdAt {
                    owner,
                    name: &name,
                    targs: &targs,
                };
                let what = match self.std_uses(s) {
                    Ok(uses) => uses,
                    Err(why) => return Expr::Unsupported { what: why, loc },
                };
                let overflow = if crate::types::std_may_overflow(owner, &name) {
                    Overflow::Checked
                } else {
                    Overflow::None
                };
                let op = self.std_ref(ir::StdRef {
                    owner: owner.to_string(),
                    targs: self.std_targs(s),
                    made: None,
                    leading_io: false,
                    name: name.clone(),
                });
                what.expr(op, args, loc, overflow, None)
            }
            Target::Builtin(b) => {
                let mut it = args.into_iter().map(value);
                let (Some(lhs), rhs) = (it.next(), it.next()) else {
                    return Expr::Unsupported {
                        what: "internal error: a built-in method with no receiver".into(),
                        loc,
                    };
                };
                match (b, rhs) {
                    (Builtin::Show, _) => Expr::Show(Box::new(lhs)),
                    (Builtin::Cmp, Some(rhs)) => Expr::Cmp {
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                        loc,
                    },
                    (Builtin::Arith(op, overflow), Some(rhs)) => Expr::Binary {
                        op,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                        loc,
                        op_at: loc,
                        overflow,
                        divisor: None,
                    },
                    _ => Expr::Unsupported {
                        what: "internal error: a built-in method with one operand".into(),
                        loc,
                    },
                }
            }
            // DOC-SPEC 9: "a `match` the compiler writes", on the member
            // the receiver holds. Each argument is evaluated once, first.
            Target::Union(arms) => {
                let mut stmts = Vec::new();
                let mut bound = Vec::new();
                for a in args {
                    match a {
                        Arg::Value(e) => {
                            let s = self.fresh();
                            stmts.push(Stmt::Let(Pat::Bind(s), e));
                            bound.push(Arg::Value(Expr::Local(s)));
                        }
                        m @ Arg::Mut(_) => bound.push(m),
                    }
                }
                let Some(first) = bound.first().cloned() else {
                    return Expr::Unsupported {
                        what: "internal error: a union method with no receiver".into(),
                        loc,
                    };
                };
                let mut out = Vec::new();
                for (ty, targs, t) in arms {
                    let pat = Pat::Is {
                        ty,
                        targs,
                        pat: Box::new(Pat::Wild),
                    };
                    out.push((pat, self.run(t, bound.clone(), loc)));
                }
                out.push((
                    Pat::Wild,
                    Expr::Unsupported {
                        what: "internal error: a union value of no member".into(),
                        loc,
                    },
                ));
                Expr::Block {
                    stmts,
                    tail: Some(Box::new(Expr::Match {
                        scrutinee: Box::new(value(first)),
                        arms: out,
                        loc,
                    })),
                }
            }
        }
    }

    /// A call through an interface (design 034): the implementation for
    /// this instance's `Self`, chosen here.
    /// Through a value of the interface's type it is a call of the function
    /// value the value holds.
    fn dispatch_call(&mut self, n: u32, callee: u32, d: &Dispatch, args: &[u32]) -> Expr {
        let loc = self.loc(n);
        let self_ty = self.ty(&d.self_ty);
        if self.cx.env.is_iface_type(&self_ty) {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            let f = Expr::Field {
                base: Box::new(self.expr(recv)),
                name: d.member.clone(),
                loc,
            };
            return self.value_call(f, args, loc);
        }
        let target = mono::resolve(self.cx, &d.iface, &d.member, &self_ty);
        let mut out = Vec::new();
        if d.receiver {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            match self.receiver_arg(callee, recv) {
                Ok(a) => out.push(a),
                Err(e) => return e,
            }
        }
        match self.call_args(args) {
            Ok(mut more) => out.append(&mut more),
            Err(e) => return e,
        }
        self.run(target, out, loc)
    }

    /// Call `n`, which makes a value of interface type `made` from one of
    /// type `of`, both in this instance (decision IF-2): the record of one
    /// lambda for each function of the interface, each capturing the value.
    fn iface_make(&mut self, n: u32, made: &Ty, of: &Ty, args: &[u32]) -> Expr {
        let env = self.cx.env;
        let (Ty::Named(iface @ Def::Pkg { module, name }, targs), [arg]) = (made, args) else {
            return self.unsupported(n, "internal error: a value of no interface".into());
        };
        let id = self.cx.ids.types.get(&(*module, name.to_string())).copied();
        let (Some(ty), Some(fields)) = (id, env.iface_fields(made)) else {
            return self.unsupported(n, "internal error: an interface that is no type".into());
        };
        let value = self.arg_value(*arg);
        let slot = self.typed_slot(of);
        let mut lambdas = Vec::new();
        for (member, t) in fields {
            let Ty::Fn(params, ret) = t else { continue };
            let target = mono::resolve(self.cx, iface, &member, of);
            lambdas.push(self.method_lambda(self.loc(n), slot, target, &params, &ret));
        }
        Expr::Block {
            stmts: vec![Stmt::Let(Pat::Bind(slot), value)],
            tail: Some(Box::new(Expr::Construct {
                ty,
                targs: mono::type_args(self.cx, targs),
                variant: None,
                args: lambdas,
            })),
        }
    }

    /// `fn(…) { held.method(…) }`, where `held` is slot `held` of the
    /// frame around it and `target` what the method runs.
    fn method_lambda(
        &mut self,
        loc: Loc,
        held: u32,
        target: Target,
        params: &[(TyMode, Ty)],
        ret: &Ty,
    ) -> Expr {
        let outer = self.open.len();
        self.open.push(Open::default());
        let mut args = vec![Arg::Value(Expr::Local(self.carry(outer, held)))];
        let mut pats = Vec::new();
        for (mode, t) in params {
            let root = self.typed_slot(t);
            pats.push(Pat::Bind(root));
            let place = Place {
                root,
                fields: Vec::new(),
            };
            args.push(match mode {
                TyMode::Mut => Arg::Mut(place),
                // A resource is moved out of the parameter, as a `take`
                // argument is.
                TyMode::Take if self.cx.env.holds_resource(t) != Tri::No => {
                    Arg::Value(Expr::Move(place))
                }
                TyMode::Take | TyMode::Read => Arg::Value(Expr::Local(root)),
            });
        }
        let body = self.run(target, args, loc);
        let open = self.open.pop().unwrap_or_default();
        let id = self.cx.lambdas.borrow().len();
        self.lambda_frame(id, &open, params, ret);
        self.cx.lambdas.borrow_mut().push(ir::Lambda {
            loc,
            params: pats,
            captures: open.captures,
            takes: Vec::new(),
            slots: open.next,
            body,
        });
        Expr::Closure(u32::try_from(id).unwrap_or(u32::MAX))
    }

    /// A new slot of the innermost frame, for a value of type `t`.
    fn typed_slot(&mut self, t: &Ty) -> u32 {
        let s = self.fresh();
        match self.open.last_mut() {
            Some(o) => o.slot_tys.insert(s, t.clone()),
            None => self.slot_tys.insert(s, t.clone()),
        };
        s
    }

    /// The receiver of method callee `callee`: a place for `mut self`.
    fn receiver_arg(&mut self, callee: u32, recv: u32) -> Result<Arg, Expr> {
        let mut_self = self
            .facts()
            .is_some_and(|f| f.mut_receivers.contains(&callee));
        if !mut_self {
            return Ok(Arg::Value(self.expr(recv)));
        }
        match self.place(recv) {
            Some(p) => Ok(Arg::Mut(p)),
            None => Err(self.unsupported(
                recv,
                "internal error: a `mut self` receiver that is no place".into(),
            )),
        }
    }

    /// A call's arguments, a `mut` one as a place.
    fn call_args(&mut self, args: &[u32]) -> Result<Vec<Arg>, Expr> {
        let mut out = Vec::new();
        for &a in args {
            if !self.ast().has_keyword(a, Keyword::Mut) {
                out.push(Arg::Value(self.arg_value(a)));
                continue;
            }
            let Some(e) = self.exprs(a).first().copied() else {
                continue;
            };
            match self.place(e) {
                Some(p) => out.push(Arg::Mut(p)),
                None => {
                    return Err(self.unsupported(
                        e,
                        "internal error: a `mut` argument that is no place".into(),
                    ));
                }
            }
        }
        Ok(out)
    }

    /// The `requires` and `ensures` clauses of function `f`, whose
    /// parameters are `params`, that the program checks; `None` when there are
    /// none (DOC-SPEC 12). An `ensures` the interval rules prove is not one
    /// (design 1092).
    fn contract(&mut self, f: u32, params: Vec<(String, u32)>) -> Option<Box<ir::Contract>> {
        let checks = self.cx.checks;
        let requires = checks.keeps(self.ast(), f);
        let clauses: Vec<u32> = self
            .ast()
            .nodes(f)
            .filter(|&c| {
                self.ast().kind(c) == Some(SyntaxKind::Clause) && is_contract(self.ast(), c)
            })
            .filter(|&c| {
                if self.ast().has_keyword(c, Keyword::Ensures) {
                    checks == Checks::All
                        && !(self.facts()).is_some_and(|f| f.ensures_proved.contains(&c))
                } else {
                    requires
                }
            })
            .collect();
        if clauses.is_empty() {
            return None;
        }
        let mut contract = ir::Contract {
            result: self.fresh(),
            params,
            ..ir::Contract::default()
        };
        for c in clauses {
            let Some(cond) = self.exprs(c).first().copied() else {
                continue;
            };
            let ensures = self.ast().has_keyword(c, Keyword::Ensures);
            if ensures {
                self.ensures = Some((contract.result, std::mem::take(&mut contract.olds)));
            }
            let clause = ir::Clause {
                cond: self.expr(cond),
                text: self.ast().one_line(self.ast().span(c)),
                loc: self.loc(c),
            };
            if let Some((_, olds)) = self.ensures.take() {
                contract.olds = olds;
            }
            if ensures {
                contract.ensures.push(clause);
            } else {
                contract.requires.push(clause);
            }
        }
        Some(Box::new(contract))
    }

    /// Inside an `ensures` clause: `result`, or `old(e)` as the slot that
    /// holds `e`'s value on entry. `None` for any other node.
    /// The checker decides which nodes these are (`Facts::old_calls`,
    /// `Facts::clause_results`; decision OL-2).
    fn ensures_word(&mut self, n: u32) -> Option<Expr> {
        let facts = self.facts()?;
        if facts.clause_results.contains(&n) {
            let &(result, _) = self.ensures.as_ref()?;
            return Some(Expr::Local(self.carry(0, result)));
        }
        if !facts.old_calls.contains(&n) {
            return None;
        }
        let arg = self
            .ast()
            .node_of(n, SyntaxKind::ArgList)
            .and_then(|l| {
                self.ast()
                    .nodes(l)
                    .find(|&a| self.ast().kind(a) == Some(SyntaxKind::Arg))
            })
            .and_then(|a| self.exprs(a).first().copied())?;
        // `old` inside `old` is the outer one's entry value (OL-3).
        if self.in_old {
            return Some(self.expr(arg));
        }
        // `e` is evaluated on entry, in the function's own frame: a lambda
        // around this `old` reads its slot as a capture.
        let open = std::mem::take(&mut self.open);
        let arm = if open.is_empty() { self.err_arm } else { None };
        let arm = std::mem::replace(&mut self.err_arm, arm);
        self.in_old = true;
        let e = self.expr(arg);
        self.in_old = false;
        let slot = self.fresh();
        self.open = open;
        self.err_arm = arm;
        if let Some((_, olds)) = self.ensures.as_mut() {
            olds.push((slot, e));
        }
        Some(Expr::Local(self.carry(0, slot)))
    }

    /// Slot `s` of frame `frame` (0 the function's own, `k` the `k`th
    /// open lambda's), as the innermost frame reads it: each lambda inside
    /// `frame` captures it, outermost first.
    fn carry(&mut self, frame: usize, mut s: u32) -> u32 {
        let mut ty = match frame.checked_sub(1) {
            None => self.slot_tys.get(&s).cloned(),
            Some(k) => self.open.get(k).and_then(|o| o.slot_tys.get(&s).cloned()),
        };
        for o in self.open.iter_mut().skip(frame) {
            s = match o.captures.iter().find(|(outer, _)| *outer == s) {
                Some(&(_, inner)) => inner,
                None => {
                    let inner = o.next;
                    o.next += 1;
                    o.captures.push((s, inner));
                    if let Some(t) = &ty {
                        o.slot_tys.insert(inner, t.clone());
                    }
                    inner
                }
            };
            ty = o.slot_tys.get(&s).cloned();
        }
        s
    }

    /// The innermost frame that holds binding `id`, and its slot there.
    fn find(&self, id: usize) -> Option<(usize, u32)> {
        let open = self.open.iter().enumerate().rev();
        open.map(|(k, o)| (k + 1, &o.slots))
            .chain(std::iter::once((0, &self.slots)))
            .find_map(|(k, slots)| Some((k, *slots.get(&id)?)))
    }

    /// The binding map of the innermost frame.
    fn frame_slots(&mut self) -> &mut HashMap<usize, u32> {
        match self.open.last_mut() {
            Some(o) => &mut o.slots,
            None => &mut self.slots,
        }
    }

    /// The slot of local binding `id`, read here. A read of a binding no
    /// frame holds means the walk missed it: the body cannot run.
    fn local(&mut self, id: usize) -> u32 {
        match self.find(id) {
            Some((frame, s)) => self.carry(frame, s),
            None => {
                self.lost = true;
                self.bind_id(id)
            }
        }
    }

    fn ast(&self) -> &Ast<'a> {
        &self.cx.ast
    }

    fn loc(&self, n: u32) -> Loc {
        self.loc_at(self.ast().span(n))
    }

    fn loc_at(&self, s: Span) -> Loc {
        let lc = self.cx.source.line_col(s.start);
        Loc {
            file: self.cx.file,
            line: lc.line,
            col: lc.col,
        }
    }

    fn unsupported(&self, n: u32, what: String) -> Expr {
        mono::fail(what, self.loc(n))
    }

    /// A new slot in the innermost frame.
    fn fresh(&mut self) -> u32 {
        let next = match self.open.last_mut() {
            Some(o) => &mut o.next,
            None => &mut self.next,
        };
        let s = *next;
        *next += 1;
        s
    }

    /// The slot of binding `id` in the innermost frame, made there if it
    /// has none.
    fn bind_id(&mut self, id: usize) -> u32 {
        if let Some(&s) = self.frame_slots().get(&id) {
            return s;
        }
        let s = self.fresh();
        self.frame_slots().insert(id, s);
        if let Some(t) = self.facts().and_then(|f| f.bindings.get(&id)) {
            let t = self.ty(t);
            match self.open.last_mut() {
                Some(o) => o.slot_tys.insert(s, t),
                None => self.slot_tys.insert(s, t),
            };
        }
        s
    }

    /// Names slot `s` of the innermost frame as its binding node `n` does:
    /// `self` for a receiver.
    fn name_slot(&mut self, s: u32, n: u32) {
        let ast = self.ast();
        let token = ast.lower(n).or_else(|| {
            let mut all = ast.tokens(n);
            all.find(|&t| {
                ast.token(t)
                    .is_some_and(|k| k.kind == TokenKind::Keyword(Keyword::SelfValue))
            })
        });
        let Some(t) = token else { return };
        let Some(span) = ast.token(t).map(|k| k.span) else {
            return;
        };
        let name = ir::SlotName {
            name: ast.text(t).to_string(),
            loc: self.loc_at(span),
        };
        match self.open.last_mut() {
            Some(o) => o.names.insert(s, name),
            None => self.names.insert(s, name),
        };
    }

    /// The slot of binding node `n` (a `BindPat`, `VarStmt`, `Param`, …).
    fn binding(&mut self, n: u32) -> u32 {
        match self.cx.res.and_then(|r| r.binds.get(&n)).copied() {
            Some(id) => {
                let s = self.bind_id(id);
                self.name_slot(s, n);
                s
            }
            // A binding the walk did not record: the body cannot run.
            None => {
                self.lost = true;
                self.fresh()
            }
        }
    }

    fn facts(&self) -> Option<&'a Facts> {
        self.cx.facts
    }

    fn has_punct(&self, n: u32, p: Punct) -> bool {
        self.ast().tokens(n).any(|t| {
            self.ast()
                .token(t)
                .is_some_and(|k| k.kind == TokenKind::Punct(p))
        })
    }

    /// How many loops the `break` or `continue` at `n` leaves before the one
    /// it acts on (spec section 7, "Loop labels").
    fn outer(&self, n: u32) -> u32 {
        self.ast().parsed.loops.target(n).map_or(0, |t| t.outer)
    }

    /// The expression children of `n`.
    fn exprs(&self, n: u32) -> Vec<u32> {
        self.ast()
            .nodes(n)
            .filter(|&c| self.ast().kind(c).is_some_and(is_expr))
            .collect()
    }

    // ---- expressions ----

    fn expr(&mut self, n: u32) -> Expr {
        if self.depth >= MAX_DEPTH {
            return self.unsupported(n, "the expression nests too deeply".into());
        }
        self.depth += 1;
        let e = self.expr_inner(n);
        self.depth -= 1;
        e
    }

    fn expr_inner(&mut self, n: u32) -> Expr {
        // A place the linearity pass saw given away: moved out, so the
        // giver's dead name holds no copy of the resource (design 048).
        if self.facts().is_some_and(|f| f.moves.contains(&n))
            && let Some(p) = self.place(n)
        {
            return Expr::Move(p);
        }
        let Some(kind) = self.ast().kind(n) else {
            return self.unsupported(n, "internal error: a missing node".into());
        };
        match kind {
            SyntaxKind::Literal => self.literal(n),
            SyntaxKind::StringLit => self.string(n),
            SyntaxKind::NameExpr => self.name(n),
            SyntaxKind::FieldExpr => self.field(n),
            SyntaxKind::CallExpr => self.call(n),
            SyntaxKind::UnitExpr => Expr::Unit,
            SyntaxKind::TodoExpr => Expr::Todo(self.loc(n)),
            SyntaxKind::ParenExpr | SyntaxKind::ExprStmt => match self.exprs(n).first() {
                Some(&e) => self.expr(e),
                None => Expr::Unit,
            },
            SyntaxKind::TupleExpr => Expr::Tuple(self.all(n)),
            SyntaxKind::ListExpr => Expr::List(self.all(n)),
            SyntaxKind::PrefixExpr => self.prefix(n),
            SyntaxKind::BinExpr => self.binary(n),
            SyntaxKind::IfExpr => self.if_expr(n),
            SyntaxKind::MatchExpr => self.match_expr(n),
            SyntaxKind::SelectExpr => self.select_expr(n),
            SyntaxKind::Block => self.block(n),
            SyntaxKind::ReturnStmt => {
                let v = self.exprs(n).first().map(|&e| Box::new(self.expr(e)));
                Expr::Return(v)
            }
            // How many loops the jump leaves before the one it acts on.
            SyntaxKind::BreakStmt => Expr::Break(self.outer(n)),
            SyntaxKind::ContinueStmt => Expr::Continue(self.outer(n)),
            SyntaxKind::TryExpr => match self.exprs(n).first() {
                Some(&e) => {
                    // The trace records the `?` itself, the node's last token.
                    let loc = match self.ast().tokens(n).last() {
                        Some(t) => self.loc_at(self.ast().token_span(t)),
                        None => self.loc(n),
                    };
                    Expr::Try {
                        value: Box::new(self.expr(e)),
                        loc,
                    }
                }
                None => self.unsupported(n, "internal error: `?` with no operand".into()),
            },
            SyntaxKind::Lambda => self.lambda(n),
            _ => self.unsupported(
                n,
                format!("internal error: no lowering for {}", kind.name()),
            ),
        }
    }

    fn all(&mut self, n: u32) -> Vec<Expr> {
        self.exprs(n).into_iter().map(|e| self.expr(e)).collect()
    }

    fn literal(&mut self, n: u32) -> Expr {
        let Some(t) = self.ast().tokens(n).next() else {
            return self.unsupported(n, "internal error: an empty literal".into());
        };
        let Some(tok) = self.ast().token(t) else {
            return self.unsupported(n, "internal error: an empty literal".into());
        };
        let text = tok
            .value
            .clone()
            .unwrap_or_else(|| self.ast().text(t).to_string());
        let ty = self.facts().and_then(|f| f.lits.get(&n));
        match tok.kind {
            TokenKind::Keyword(Keyword::True) => Expr::Bool(true),
            TokenKind::Keyword(Keyword::False) => Expr::Bool(false),
            TokenKind::Char => match text.chars().next() {
                Some(c) => Expr::Char(c),
                None => self.unsupported(n, "internal error: a character literal".into()),
            },
            TokenKind::Int => match parse_int(&text) {
                Some(v) => Expr::Int(v, int_ty(ty)),
                None => self.unsupported(n, "internal error: an integer literal".into()),
            },
            TokenKind::Float => {
                let digits = text.replace('_', "");
                // Binary32 literals are read as binary32, never rounded
                // twice through binary64.
                let v = match float_ty(ty) {
                    FloatTy::Float32 => digits.parse::<f32>().map(f64::from),
                    FloatTy::Float => digits.parse::<f64>(),
                };
                match v {
                    Ok(v) => Expr::Float(v, float_ty(ty)),
                    Err(_) => self.unsupported(n, "internal error: a float literal".into()),
                }
            }
            _ => self.unsupported(n, "internal error: a literal".into()),
        }
    }

    /// A plain string literal, or an `f` literal's parts joined: its text
    /// and each placeholder's `Show` text (spec section 1).
    fn string(&mut self, n: u32) -> Expr {
        if let Some(s) = self.plain_text(n) {
            return Expr::Str(s);
        }
        let mut parts = Vec::new();
        for c in self.ast().children(n) {
            match *c {
                Child::Token(t) => {
                    let Some(tok) = self.ast().token(t) else {
                        continue;
                    };
                    if tok.kind == TokenKind::StrPart {
                        let text = match &tok.value {
                            Some(v) => v.clone(),
                            None => self.ast().text(t).to_string(),
                        };
                        parts.push(Expr::Str(text));
                    }
                }
                Child::Node(i) if self.ast().kind(i) == Some(SyntaxKind::Interp) => {
                    match self.exprs(i).first() {
                        Some(&e) => {
                            let shown = self.show(e);
                            parts.push(shown);
                        }
                        None => {
                            parts.push(
                                self.unsupported(i, "internal error: an empty placeholder".into()),
                            );
                        }
                    }
                }
                Child::Node(_) => {}
            }
        }
        Expr::Format(parts)
    }

    /// The `Show` text of placeholder expression `e`.
    /// `Show` is chosen for the placeholder's type in this instance
    /// (design 034); what has none built keeps its owner's message.
    fn show(&mut self, e: u32) -> Expr {
        let facts = self.facts();
        let Some(t) = facts.and_then(|f| f.show_tys.get(&e)).map(|t| self.ty(t)) else {
            return self.unsupported(e, "internal error: a placeholder with no type".into());
        };
        let target = mono::resolve(self.cx, &Def::Prelude("Show"), "show", &t);
        if let Target::Fail(why) = &target {
            if let Some(name) = facts.and_then(|f| f.show_names.get(&e)) {
                let head = name.split('<').next().unwrap_or_default();
                // A type the checker could not settle: a std body's field or
                // pattern (#149) or TY-2 (#49). Its value is shown by what it
                // holds at run time, when that has a built-in `Show`.
                if head == "_" {
                    let v = self.expr(e);
                    return Expr::Show(Box::new(v));
                }
            }
            return self.unsupported(e, why.clone());
        }
        let loc = self.loc(e);
        let v = Arg::Value(self.expr(e));
        self.run(target, vec![v], loc)
    }

    /// The index of std member `name` of `owner` in `Program::std`.
    fn std_op(&self, owner: &str, name: &str) -> u32 {
        self.std_ref(ir::StdRef {
            owner: owner.to_string(),
            name: name.to_string(),
            made: None,
            leading_io: false,
            targs: 0,
        })
    }

    /// [`Body::std_op`] of the member called or named at `callee`: with
    /// what it makes for `testing.handle`, for `testing.stand_in` whether
    /// the checker took its replacement in the leading-`Io` form, and for
    /// a member that makes a `collections` value the type arguments of
    /// what it makes.
    fn std_op_at(&self, callee: u32, s: StdAt<'_>) -> u32 {
        let (owner, name) = (s.owner, s.name);
        let testing = owner == "testing";
        self.std_ref(ir::StdRef {
            owner: owner.to_string(),
            name: name.to_string(),
            made: (testing && name == "handle").then(|| self.made(callee)),
            leading_io: testing
                && name == "stand_in"
                && self.facts().is_some_and(|f| f.leading_io.contains(&callee)),
            targs: self.std_targs(s),
        })
    }

    /// The interned type arguments of what std member `s` makes, for one
    /// that makes a `collections` value; 0 for any other.
    fn std_targs(&self, s: StdAt<'_>) -> ir::TypeArgs {
        match (s.owner, s.name) {
            ("Slots", "empty")
            | ("Deque" | "Heap" | "SortedMap" | "SortedSet", "empty" | "from")
            | ("Lru", "sized") => {
                let args: Vec<Ty> = s.targs.iter().map(|(_, t)| t.clone()).collect();
                mono::type_args(self.cx, &args)
            }
            _ => 0,
        }
    }

    /// The type arguments of the generic item named at `n`, in this
    /// instance, by parameter.
    fn targs(&self, n: u32) -> Vec<(ParamId, Ty)> {
        self.facts()
            .and_then(|f| f.targs.get(&n))
            .map(|ps| ps.iter().map(|(p, t)| (p.clone(), self.ty(t))).collect())
            .unwrap_or_default()
    }

    /// What a use of std member `s` needs of its type arguments, or why
    /// that is not built.
    fn std_uses(&self, s: StdAt<'_>) -> Result<StdUses, String> {
        Ok(StdUses {
            ord: self.std_ord(s)?,
            codec: self.std_codec(s)?,
            // A stream maker's package stream, from the value's type
            // argument (#201).
            stream: self.std_stream(s)?,
        })
    }

    /// The interned type arguments of the generic item named at `n`, in
    /// this instance (design 034).
    fn targs_at(&self, n: u32) -> ir::TypeArgs {
        let args: Vec<Ty> = self
            .facts()
            .and_then(|f| f.targs.get(&n))
            .map(|ps| ps.iter().map(|(_, t)| self.ty(t)).collect())
            .unwrap_or_default();
        mono::type_args(self.cx, &args)
    }

    /// What `testing.handle` at callee `callee` makes, by its type argument
    /// `R`: a foreign resource type of the program, or anything else, which
    /// fails the test that calls it (decision SH-1).
    fn made(&self, callee: u32) -> ir::Made {
        let t = self
            .facts()
            .and_then(|f| f.targs.get(&callee))
            .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == "R"))
            .map(|(_, t)| self.ty(t));
        let Some(t) = t else {
            return ir::Made::Not("_".into());
        };
        if let Ty::Named(Def::Pkg { module, name }, _) = &t
            && let Some(&id) = self.cx.ids.types.get(&(*module, name.to_string()))
            && matches!(
                self.cx.prog_types.get(id as usize).map(|i| &i.shape),
                Some(Shape::Foreign { .. })
            )
        {
            return ir::Made::Foreign(id);
        }
        ir::Made::Not(self.cx.env.show_ty(self.cx.file as usize, &t))
    }

    /// The index of `r` in `Program::std`, added when new.
    fn std_ref(&self, r: ir::StdRef) -> u32 {
        let mut all = self.cx.std.borrow_mut();
        let at = match all.iter().position(|x| *x == r) {
            Some(i) => i,
            None => {
                all.push(r);
                all.len() - 1
            }
        };
        u32::try_from(at).unwrap_or(u32::MAX)
    }

    fn plain_text(&self, n: u32) -> Option<String> {
        plain_text(self.ast(), n)
    }

    fn name(&mut self, n: u32) -> Expr {
        if let Some(e) = self.ensures_word(n) {
            return e;
        }
        if self.ast().has_keyword(n, Keyword::SelfValue) {
            return match self.self_slot {
                Some(s) => Expr::Local(self.carry(0, s)),
                None => self.unsupported(n, "internal error: `self` outside a method".into()),
            };
        }
        if let Some(id) = self.cx.res.and_then(|r| r.locals.get(&n)).copied() {
            return Expr::Local(self.local(id));
        }
        self.item_or_ctor(n)
    }

    /// A node naming a constant, a function as a value, or a constructor
    /// with no fields.
    fn item_or_ctor(&mut self, n: u32) -> Expr {
        let facts = self.facts();
        if let Some(it) = facts.and_then(|f| f.items.get(&n)) {
            return match it.kind {
                ItemKind::Const => match self.cx.ids.consts.get(&(it.unit, it.node)) {
                    Some(&id) => Expr::Const(id),
                    None => self.unsupported(n, "internal error: an unknown constant".into()),
                },
                ItemKind::Fn | ItemKind::Foreign => match self.func_of(it, n) {
                    Ok(f) => Expr::Func(f),
                    Err(why) => self.unsupported(n, why),
                },
                _ => self.unsupported(n, "internal error: an item used as a value".into()),
            };
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&n)) {
            // A record has a field, so its constructor here is a function.
            if let Some(maker) = self.checked_maker(n, owner) {
                return maker;
            }
            return match self.construct(n, owner, Vec::new()) {
                Expr::Construct {
                    ty, targs, variant, ..
                } => match self.field_count(ty, variant) {
                    0 => Expr::Construct {
                        ty,
                        targs,
                        variant,
                        args: Vec::new(),
                    },
                    1 => Expr::CtorFunc {
                        ty,
                        targs,
                        variant,
                        fn_ty: self.value_fn_ty(n, "a constructor", true),
                        loc: self.loc(n),
                    },
                    // The checker rejects one with two or more fields
                    // (E0199), so this is never reached.
                    _ => self.unsupported(
                        n,
                        "internal error: a constructor of two or more fields as a value".into(),
                    ),
                },
                e => e,
            };
        }
        self.unsupported(n, "internal error: a name with no fact".into())
    }

    fn field(&mut self, n: u32) -> Expr {
        let facts = self.facts();
        if facts.is_some_and(|f| f.fields.contains(&n)) {
            if let Some(e) = self.captured_field(n) {
                return e;
            }
            let base = match self.exprs(n).first() {
                Some(&b) => self.expr(b),
                None => return self.unsupported(n, "internal error: a field of nothing".into()),
            };
            // `g.io` of a group opened through a capability type.
            let opened = self.targs(n);
            let opened = opened.iter().find(|(p, _)| is_caller(p));
            if let Some(x) = opened.and_then(|(_, t)| self.caller(t)) {
                return self.group_io(&x, base, self.loc(n));
            }
            return Expr::Field {
                base: Box::new(base),
                name: self.member_name(n),
                loc: self.loc(n),
            };
        }
        if facts.is_some_and(|f| f.items.contains_key(&n) || f.ctors.contains_key(&n)) {
            return self.item_or_ctor(n);
        }
        if let Some((m, c)) = facts.and_then(|f| f.std_ctors.get(&n)).cloned() {
            return self.std_ctor(n, m, &c, None);
        }
        // `t.io`, a capability's accessor, a field of a std record: read by
        // name (design 037).
        let io = facts
            .and_then(|f| f.test_methods.get(&n))
            .is_some_and(|m| m == "io");
        if io || facts.is_some_and(|f| f.loose_fields.contains(&n)) {
            let base = match self.exprs(n).first() {
                Some(&b) => self.expr(b),
                None => return self.unsupported(n, "internal error: a field of nothing".into()),
            };
            return Expr::Field {
                base: Box::new(base),
                name: self.member_name(n),
                loc: self.loc(n),
            };
        }
        if let Some(&(v, p)) = facts.and_then(|f| f.int_consts.get(&n)) {
            return Expr::Int(v, int_ty(Some(&Ty::Prim(p))));
        }
        if let Some(s) = facts.and_then(|f| f.std.get(&n)) {
            if !s.built {
                return self.unsupported(n, io_not_built(s.owner, &s.name));
            }
            if s.constant {
                return Expr::Std {
                    op: self.std_op(s.owner, &s.name),
                    args: Vec::new(),
                    loc: self.loc(n),
                    ord: None,
                    codec: None,
                    stream: None,
                    overflow: Overflow::None,
                    count: None,
                };
            }
            if s.method {
                return self.unsupported(n, "internal error: a std method used as a value".into());
            }
            let targs = self.targs(n);
            let at = StdAt {
                owner: s.owner,
                name: &s.name,
                targs: &targs,
            };
            let uses = match self.std_uses(at) {
                Ok(uses) => uses,
                Err(why) => return self.unsupported(n, why),
            };
            if let Some(x) = at.caller().and_then(|t| self.caller(t)) {
                return self.caller_value(n, &x, at, uses);
            }
            let StdUses { ord, codec, stream } = uses;
            // A value form is called later, with operands the prover does
            // not see: never proved.
            let overflow = if crate::types::std_may_overflow(s.owner, &s.name) {
                Overflow::Checked
            } else {
                Overflow::None
            };
            return Expr::StdFunc {
                op: self.std_op_at(n, at),
                ord,
                codec,
                stream,
                ty: self.std_value_ty(n, at),
                loc: self.loc(n),
                overflow,
            };
        }
        if let Some(r) = facts.and_then(|f| f.refine_of.get(&n)).copied() {
            return self.refine_value(n, r);
        }
        let m = self.member_name(n);
        if facts.is_some_and(|f| f.test_methods.contains_key(&n)) {
            let issue = if m == "io" { "step 5" } else { "step 6" };
            return self.unsupported(n, not_built(&format!("`t.{m}`"), issue));
        }
        // A member the checker left untyped on a type open to members.
        self.unsupported(n, open_member(&m))
    }

    fn member_name(&self, n: u32) -> String {
        self.ast()
            .tokens(n)
            .last()
            .map(|t| self.ast().text(t).to_string())
            .unwrap_or_default()
    }

    /// A std module's constructor at node `n` (`env.Platform`,
    /// `fs.NotFound`), its body untyped until #149 (design 037): applied
    /// to `args`, or as a value when `args` is `None`.
    fn std_ctor(
        &mut self,
        n: u32,
        module: &'static str,
        name: &str,
        args: Option<Vec<Expr>>,
    ) -> Expr {
        let Some(&(ty, variant)) = self.cx.ids.std_ctors.get(&(module, name.to_string())) else {
            return self.unsupported(
                n,
                format!("internal error: the constructor `{module}.{name}`"),
            );
        };
        if let Some(args) = args {
            return Expr::Construct {
                ty,
                targs: 0,
                variant,
                args,
            };
        }
        match self.field_count(ty, variant) {
            0 => Expr::Construct {
                ty,
                targs: 0,
                variant,
                args: Vec::new(),
            },
            _ => Expr::CtorFunc {
                ty,
                targs: 0,
                variant,
                fn_ty: self.value_fn_ty(n, &format!("`{module}.{name}`"), true),
                loc: self.loc(n),
            },
        }
    }

    /// The arguments of std constructor `module.name` in declaration
    /// order: the checker does not type its labels yet (#149), so they are
    /// placed by name, and a label the body lacks or a wrong count is not
    /// built.
    fn std_ctor_args(
        &mut self,
        module: &'static str,
        name: &str,
        args: &[u32],
    ) -> Result<Vec<Expr>, String> {
        let wrong = || not_built(&format!("this call of `{module}.{name}`"), "#149");
        let Some(&(ty, variant)) = self.cx.ids.std_ctors.get(&(module, name.to_string())) else {
            return Err(format!("internal error: the constructor `{module}.{name}`"));
        };
        let fields: Vec<String> = match self.cx.prog_types.get(ty as usize).map(|t| &t.shape) {
            Some(Shape::Record(fs)) => fs.clone(),
            Some(Shape::Sum(vs)) => variant
                .and_then(|v| vs.get(v as usize))
                .map(|v| v.fields.clone())
                .unwrap_or_default(),
            _ => vec!["value".to_string()],
        };
        if fields.len() != args.len() {
            return Err(wrong());
        }
        let mut slots: Vec<Option<Expr>> = (0..fields.len()).map(|_| None).collect();
        for (i, &a) in args.iter().enumerate() {
            let at = match self.label(a) {
                Some(l) => fields.iter().position(|f| *f == l).ok_or_else(wrong)?,
                None => i,
            };
            let v = self.arg_value(a);
            match slots.get_mut(at) {
                Some(slot @ None) => *slot = Some(v),
                _ => return Err(wrong()),
            }
        }
        slots.into_iter().map(|v| v.ok_or_else(wrong)).collect()
    }

    /// The label of argument node `a`, `os` in `os: env.Linux`.
    fn label(&self, a: u32) -> Option<String> {
        let mut toks = self.ast().tokens(a);
        let first = toks.next()?;
        let second = toks.next()?;
        let is_label = self.ast().token(first)?.kind == TokenKind::Lower
            && self.ast().token(second)?.kind == TokenKind::Punct(Punct::Colon);
        is_label.then(|| self.ast().text(first).to_string())
    }

    /// A record, newtype or variant value of `owner`, the constructor at
    /// node `n`.
    fn construct(&mut self, n: u32, owner: &Ty, args: Vec<Expr>) -> Expr {
        let name = match self.ast().kind(n) {
            Some(SyntaxKind::FieldExpr) => self.member_name(n),
            _ => self
                .ast()
                .upper(n)
                .map(|t| self.ast().text(t).to_string())
                .unwrap_or_default(),
        };
        let ty = match owner {
            Ty::Named(Def::Pkg { module, name }, _) => {
                self.cx.ids.types.get(&(*module, name.to_string())).copied()
            }
            Ty::Named(Def::Prelude(p), _) => self.cx.ids.prelude.get(p).copied(),
            Ty::Named(Def::Std(m, t), _) => self.cx.ids.std.get(&(*m, (*t).to_string())).copied(),
            _ => None,
        };
        let Some(ty) = ty else {
            return self.unsupported(n, format!("internal error: the constructor `{name}`"));
        };
        // A package type's arguments name it as a union member (design 034).
        let targs = match owner {
            Ty::Named(Def::Pkg { .. }, _) => self.targs_at(n),
            _ => 0,
        };
        let variant = match self.cx.prog_types.get(ty as usize).map(|t| &t.shape) {
            Some(Shape::Sum(vs)) => match vs.iter().position(|v| v.name == name) {
                Some(i) => u32::try_from(i).ok(),
                None => {
                    return self.unsupported(n, "internal error: an unknown variant".into());
                }
            },
            _ => None,
        };
        Expr::Construct {
            ty,
            targs,
            variant,
            args,
        }
    }

    /// The record update that writes the fields `args` over `base`, an
    /// `ArgRest`, by the record constructor at node `callee` (design 934).
    /// The only maker of [`Expr::Update`]. [`Self::call`] checks the type's
    /// invariant on the result.
    fn record_update(&mut self, callee: u32, args: &[u32], base: u32) -> Expr {
        let facts = self.facts();
        let made = if let Some(owner) = facts.and_then(|f| f.ctors.get(&callee)) {
            self.construct(callee, owner, Vec::new())
        } else if let Some((m, c)) = facts.and_then(|f| f.std_ctors.get(&callee)).cloned() {
            self.std_ctor(callee, m, &c, Some(Vec::new()))
        } else {
            self.unsupported(callee, "internal error: an update of no record".into())
        };
        let Expr::Construct { ty, targs, .. } = made else {
            return made;
        };
        let names = match self.cx.prog_types.get(ty as usize).map(|t| &t.shape) {
            Some(Shape::Record(names)) => names.clone(),
            _ => return self.unsupported(callee, "internal error: an update of no record".into()),
        };
        let mut fields = Vec::with_capacity(args.len());
        for &a in args {
            let at = self
                .label(a)
                .and_then(|l| names.iter().position(|f| *f == l))
                .and_then(|i| u32::try_from(i).ok());
            let Some(at) = at else {
                return self.unsupported(a, "internal error: an update of an unknown field".into());
            };
            fields.push((at, self.arg_value(a)));
        }
        Expr::Update {
            ty,
            targs,
            fields,
            base: Box::new(self.arg_value(base)),
        }
    }

    /// `value` as an `Err(...)` that starts or continues a return trace at
    /// `loc` when it builds the prelude `Result`'s `Err` (DOC-SPEC 9).
    fn err_at(&self, value: Expr, loc: Loc) -> Expr {
        let result = self.cx.ids.prelude.get("Result").copied();
        match &value {
            Expr::Construct {
                ty,
                variant: Some(1),
                ..
            } if Some(*ty) == result => Expr::ErrAt {
                value: Box::new(value),
                from: self.err_arm,
                loc,
            },
            _ => value,
        }
    }

    /// A call of function value `f` with `args`: a `mut` argument is
    /// copied in and gets the callee's final value back (DOC-SPEC 5, CL-3).
    fn value_call(&mut self, f: Expr, args: &[u32], loc: Loc) -> Expr {
        match self.call_args(args) {
            Ok(args) => Expr::CallValue {
                callee: Box::new(f),
                args,
                loc,
                forward: false,
            },
            Err(e) => e,
        }
    }

    /// Call `n`, with the check of each record it makes or changes.
    fn call(&mut self, n: u32) -> Expr {
        let value = self.bare_call(n);
        self.checked_call(n, value)
    }

    fn bare_call(&mut self, n: u32) -> Expr {
        if let Some(e) = self.ensures_word(n) {
            return e;
        }
        let Some(callee) = self.exprs(n).first().copied() else {
            return self.unsupported(n, "internal error: a call with no callee".into());
        };
        let args: Vec<u32> = self
            .ast()
            .node_of(n, SyntaxKind::ArgList)
            .map(|l| {
                self.ast()
                    .nodes(l)
                    .filter(|&a| self.ast().kind(a) == Some(SyntaxKind::Arg))
                    .collect()
            })
            .unwrap_or_default();
        let loc = self.loc(n);
        let base = (self.ast().node_of(n, SyntaxKind::ArgList))
            .and_then(|l| self.ast().node_of(l, SyntaxKind::ArgRest));
        if let Some(base) = base {
            let made = self.facts().and_then(|f| f.ctors.get(&callee));
            if let Some(x) = made.and_then(|t| self.caller(t)) {
                return self.caller_update(&x, &args, base, loc);
            }
            return self.record_update(callee, &args, base);
        }
        let facts = self.facts();
        if let Some(op) = facts.and_then(|f| f.test_methods.get(&callee)) {
            return self.test_call(n, callee, op, &args);
        }
        if let Some(&to) = facts.and_then(|f| f.conversions.get(&callee)) {
            return self.widen(n, to, &args);
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&callee)) {
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            if let Some(x) = self.caller(owner) {
                return self.assemble(&x, values, loc);
            }
            let value = self.construct(callee, owner, values);
            return self.err_at(value, loc);
        }
        if let Some((made, of)) = facts.and_then(|f| f.iface_makes.get(&callee)) {
            let (made, of) = (self.ty(made), self.ty(of));
            return self.iface_make(n, &made, &of, &args);
        }
        if let Some((m, c)) = facts.and_then(|f| f.std_ctors.get(&callee)).cloned() {
            let values = self.std_ctor_args(m, &c, &args);
            return match values {
                Ok(v) => self.std_ctor(callee, m, &c, Some(v)),
                Err(why) => self.unsupported(n, why),
            };
        }
        if let Some(s) = facts.and_then(|f| f.std.get(&callee)) {
            if !s.built {
                return self.unsupported(n, io_not_built(s.owner, &s.name));
            }
            let owner = crate::std_lib::wide_owner(s.owner);
            return self.std_call(n, callee, (owner, &s.name), s.method, &args);
        }
        if let Some(r) = facts.and_then(|f| f.refine_of.get(&callee)).copied() {
            return self.refine_of(n, r, &args);
        }
        if let Some(id) = self.cx.res.and_then(|r| r.locals.get(&callee)).copied() {
            let f = Expr::Local(self.local(id));
            return self.value_call(f, &args, loc);
        }
        // Any other callee that is no name or member (a call's result, a
        // lambda, an index) is a function value.
        if !matches!(
            self.ast().kind(callee),
            Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
        ) {
            let f = self.expr(callee);
            return self.value_call(f, &args, loc);
        }
        if let Some(d) = facts.and_then(|f| f.dispatch.get(&callee)) {
            return self.dispatch_call(n, callee, d, &args);
        }
        if let Some((e, want)) = facts.and_then(|f| f.causes.get(&callee)) {
            return self.find_cause(n, callee, e, want);
        }
        let Some(it) = facts.and_then(|f| f.items.get(&callee)).copied() else {
            // A member the checker left untyped on a type open to members.
            let what = match self.ast().kind(callee) {
                Some(SyntaxKind::FieldExpr) => open_member(&self.member_name(callee)),
                _ => "internal error: a call of a name with no fact".into(),
            };
            return self.unsupported(callee, what);
        };
        if it.kind == ItemKind::Const {
            // A constant of function type is called as a function value.
            let f = self.expr(callee);
            return self.value_call(f, &args, loc);
        }
        let func = match self.func_of(&it, callee) {
            Ok(f) => f,
            Err(why) => return self.unsupported(callee, why),
        };
        let mut out = Vec::new();
        if facts.is_some_and(|f| f.receivers.contains(&callee)) {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            match self.receiver_arg(callee, recv) {
                Ok(a) => out.push(a),
                Err(e) => return e,
            }
        }
        match self.call_args(&args) {
            Ok(mut more) => out.append(&mut more),
            Err(e) => return e,
        }
        Expr::Call {
            func,
            args: out,
            loc,
            proved: facts
                .and_then(|f| f.proved.get(&n))
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// `e.find_cause<T>()` (DOC-SPEC 9): the traversal made for `e`'s
    /// declared type and `T` in this instance.
    fn find_cause(&mut self, n: u32, callee: u32, e: &Ty, want: &Ty) -> Expr {
        let (e, want) = (self.ty(e), self.ty(want));
        let func = match mono::cause_fn(self.cx, &e, &want) {
            Ok(f) => f,
            Err(why) => return self.unsupported(n, why),
        };
        let Some(recv) = self.exprs(callee).first().copied() else {
            return self.unsupported(n, "internal error: `find_cause` with no receiver".into());
        };
        Expr::Call {
            func,
            args: vec![Arg::Value(self.expr(recv))],
            loc: self.loc(n),
            proved: Box::default(),
        }
    }

    /// A std call: the receiver first for a method, a `mut self` one as
    /// a place.
    fn std_call(
        &mut self,
        n: u32,
        callee: u32,
        (owner, name): (&'static str, &str),
        method: bool,
        args: &[u32],
    ) -> Expr {
        let targs = self.targs(callee);
        let at = StdAt {
            owner,
            name,
            targs: &targs,
        };
        let uses = match self.std_uses(at) {
            Ok(uses) => uses,
            Err(why) => return self.unsupported(n, why),
        };
        if let Some(x) = at.caller().and_then(|t| self.caller(t)) {
            let recv = method.then(|| self.exprs(callee).first().copied());
            let values = args.iter().map(|&a| self.exprs(a).first().copied());
            let Some(given) = recv.into_iter().chain(values).collect::<Option<Vec<_>>>() else {
                return self.unsupported(n, "internal error: a call with an empty argument".into());
            };
            let given = given.into_iter().map(caller::Given::Node).collect();
            return self.over_caller(self.loc(n), &x, (callee, at), uses, given);
        }
        let mut out = Vec::new();
        if method {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            match self.receiver_arg(callee, recv) {
                Ok(a) => out.push(a),
                Err(e) => return e,
            }
        }
        match self.facts().and_then(|f| f.update_body(self.ast(), n)) {
            Some(body) => out.extend(self.update_args(args, body)),
            None => match self.call_args(args) {
                Ok(a) => out.extend(a),
                Err(e) => return e,
            },
        }
        let overflow = if !crate::types::std_may_overflow(owner, name) {
            Overflow::None
        } else if name == "abs" && self.facts().is_some_and(|f| f.fits.contains(&n)) {
            Overflow::Proved
        } else {
            Overflow::Checked
        };
        let count = match (method, name) {
            (true, "shift_left" | "shift_right") => {
                self.ast().first_arg(n).and_then(|e| self.known(e))
            }
            _ => None,
        };
        uses.expr(
            self.std_op_at(callee, at),
            out,
            self.loc(n),
            overflow,
            count,
        )
    }

    /// The function type the type pass gave node `n`, a std function or a
    /// constructor used as a value, in this instance (BK-63).
    /// [`ir::ValTy::Other`] naming `what` when it has none or holds an
    /// `Unknown`, and naming the resource when a parameter may hold one,
    /// unless `ctor` (a constructor) and that parameter is `take`: the
    /// value moves it into what it builds (decision RS-27). A
    /// function-typed parameter holds none: its environment is counted
    /// (BK-15).
    fn value_fn_ty(&self, n: u32, what: &str, ctor: bool) -> ir::ValTy {
        let other = || ir::ValTy::Other(format!("{what} as a value"));
        let Some(t) = self.facts().and_then(|f| f.value_tys.get(&n)) else {
            return other();
        };
        let t = self.ty(t);
        let Ty::Fn(ps, _) = &t else {
            return other();
        };
        if crate::types::has_unknown(&t, 0) {
            return other();
        }
        let moved = |m: &crate::types::Mode| ctor && *m == crate::types::Mode::Take;
        if (ps.iter()).any(|(m, p)| !moved(m) && self.cx.env.may_hold_resource(p)) {
            return ir::ValTy::Other(format!(
                "{what} as a value over a parameter that may hold a resource"
            ));
        }
        valty::val_ty(self.cx.ids, self.cx.env, &t, &[])
    }

    /// The function type of std member `owner.name` used as a value at
    /// node `callee`: a stream maker's, from its source or sink type
    /// argument (ST-15); any other member's the type pass's
    /// ([`Self::value_fn_ty`]).
    fn std_value_ty(&self, callee: u32, s: StdAt<'_>) -> ir::ValTy {
        let (owner, name) = (s.owner, s.name);
        let param = match (owner, name) {
            ("Reader", "over" | "sized") => "S",
            ("Writer", "over") => "K",
            _ => return self.value_fn_ty(callee, &format!("`{owner}.{name}`"), false),
        };
        let Some(t) = s.targ(param) else {
            return ir::ValTy::Other(format!("`{owner}.{name}` as a value"));
        };
        let mut ps = vec![(Mode::Take, valty::val_ty(self.cx.ids, self.cx.env, t, &[]))];
        if name == "sized" {
            ps.push((Mode::Read, ir::ValTy::Int(IntTy::Int)));
        }
        let made = if owner == "Writer" {
            ir::ValTy::Writer
        } else {
            ir::ValTy::Reader
        };
        ir::ValTy::Fn(ps, Box::new(made))
    }

    /// The package stream that `Reader.over`, `Reader.sized` or
    /// `Writer.over` is made over: the type's `fill`,
    /// or `drain` and `finish`, for its type argument (design 044). For a
    /// `Reader` member that can refill, and `Group.lines` or
    /// `Group.chunks` of a reader, the `fill` of the reader's innermost
    /// source, `Reader<Reader<…<S>>>` unwrapped to `S`, which the
    /// compiled code calls directly (design 759). `Ok(None)` for a std
    /// source or sink (`Boxed` included), which the native knows by its
    /// value, and for every other member.
    fn std_stream(&self, s: StdAt<'_>) -> Result<Option<ir::StreamImpl>, String> {
        let (owner, name) = (s.owner, s.name);
        let (param, iface, inner) = match (owner, name) {
            ("Reader", "over" | "sized") => ("S", "Source", false),
            ("Writer", "over") => ("K", "Sink", false),
            (
                "Reader",
                "read" | "read_line" | "peek" | "read_exact" | "read_until" | "read_all"
                | "read_into" | "fill" | "copy_to" | "boxed",
            )
            | ("Group", "lines" | "chunks") => ("S", "Source", true),
            _ => return Ok(None),
        };
        let Some(mut t) = s.targ(param).cloned() else {
            return Err(format!(
                "internal error: no type for the stream of `{name}`"
            ));
        };
        while inner && let Ty::Named(Def::Std("stream", "Reader"), args) = &t {
            let Some(s) = args.first() else {
                return Err(format!(
                    "internal error: a reader with no source type at `{name}`"
                ));
            };
            t = s.clone();
        }
        if matches!(t, Ty::Named(Def::Std(..), _)) {
            return Ok(None);
        }
        let def = Def::Std("stream", iface);
        let func = |member: &str| match mono::resolve(self.cx, &def, member, &t) {
            Target::Func(f) => Ok(f),
            Target::Fail(why) => Err(why),
            Target::Builtin(_) | Target::Std { .. } | Target::Union(_) => Err(format!(
                "internal error: `{member}` of a stream that is no package type"
            )),
        };
        Ok(Some(if iface == "Source" {
            ir::StreamImpl::Source {
                fill: func("fill")?,
            }
        } else {
            ir::StreamImpl::Sink {
                drain: func("drain")?,
                finish: func("finish")?,
            }
        }))
    }

    /// `R.of` as a value: a function of one argument doing what
    /// `R.of(value)` does.
    fn refine_value(&mut self, n: u32, r: RefineOf) -> Expr {
        let Some(check) = self.refine_check(r) else {
            return self.unsupported(n, refine_not_built());
        };
        let mut all = self.cx.lambdas.borrow_mut();
        let id = all.len();
        all.push(ir::Lambda {
            loc: self.loc(n),
            params: vec![Pat::Bind(0)],
            captures: Vec::new(),
            takes: Vec::new(),
            slots: 1,
            body: Expr::RefineOf {
                check,
                value: Box::new(Expr::Local(0)),
            },
        });
        drop(all);
        Expr::Closure(u32::try_from(id).unwrap_or(u32::MAX))
    }

    /// What `.of` of refinement `r` checks, when it is built.
    fn refine_check(&self, r: RefineOf) -> Option<ir::Refine> {
        match r {
            RefineOf::Pkg { unit, decl } => self.cx.ids.refines.get(&(unit, decl)).cloned(),
            RefineOf::Prelude(name) => codec::prelude_refine(name),
            RefineOf::Std(m, name) => self.cx.env.std.refinement_check(m, name),
        }
    }

    /// `R.of(value)` for refinement `r`.
    fn refine_of(&mut self, n: u32, r: RefineOf, args: &[u32]) -> Expr {
        let Some(check) = self.refine_check(r) else {
            return self.unsupported(n, refine_not_built());
        };
        let Some(&a) = args.first() else {
            return self.unsupported(n, "internal error: `.of` with no value".into());
        };
        Expr::RefineOf {
            check,
            value: Box::new(self.arg_value(a)),
        }
    }

    /// `T(value)`, a lossless conversion to `to` (design 050).
    fn widen(&mut self, n: u32, to: Prim, args: &[u32]) -> Expr {
        let [a] = args else {
            return self.unsupported(n, "internal error: a conversion of no single value".into());
        };
        Expr::Widen {
            value: Box::new(self.arg_value(*a)),
            to: num(to),
            loc: self.loc(n),
        }
    }

    /// Whether constructor `variant` of type `ty` takes fields, so that
    /// named alone it is a function.
    fn field_count(&self, ty: ir::TypeId, variant: Option<u32>) -> usize {
        match (
            self.cx.prog_types.get(ty as usize).map(|t| &t.shape),
            variant,
        ) {
            (Some(Shape::Record(fs)), _) => fs.len(),
            (Some(Shape::Newtype), _) => 1,
            (Some(Shape::Sum(vs)), Some(v)) => vs.get(v as usize).map_or(0, |v| v.fields.len()),
            _ => 0,
        }
    }

    /// A lambda: its parameters and body lower in a frame of its own, and
    /// it captures the slots it reads that are bound outside it
    /// (DOC-SPEC 5; decision CL-1, design 348).
    fn lambda(&mut self, n: u32) -> Expr {
        self.lambda_over(n, None)
    }

    /// Lambda `n`; `over`: the body of a std call over a capability type,
    /// which the std call hands its scope alone.
    fn lambda_over(&mut self, n: u32, over: Option<&caller::Handed<'_>>) -> Expr {
        let loc = self.loc(n);
        let around = self.open.len();
        self.open.push(Open::default());
        let mut params = Vec::new();
        // A `mut` parameter is a slot like any other: the caller reads its
        // final value back (design 045, CL-3).
        if let Some(list) = self.ast().node_of(n, SyntaxKind::LamParamList) {
            for p in self.ast().nodes(list).collect::<Vec<_>>() {
                let pat = match self.ast().node_of(p, SyntaxKind::TuplePat) {
                    Some(tp) => self.pattern(tp),
                    None => Pat::Bind(self.binding(p)),
                };
                params.push(pat);
            }
        }
        let first = over.and_then(|h| self.take_handed(h, around, params.first_mut()?, loc));
        // A lambda body starts fresh traces, even inside an `Err` arm.
        let outer = self.err_arm.take();
        let body = match self.ast().node_of(n, SyntaxKind::Block) {
            Some(b) => self.expr(b),
            None => self.unsupported(n, "internal error: a lambda with no body".into()),
        };
        self.err_arm = outer;
        let body = match first {
            Some(s) => Expr::Block {
                stmts: vec![s],
                tail: Some(Box::new(body)),
            },
            None => body,
        };
        let open = self.open.pop().unwrap_or_default();
        let taken = self
            .facts()
            .and_then(|f| f.lambda_takes.get(&n))
            .cloned()
            .unwrap_or_default();
        let takes = taken
            .into_iter()
            .filter_map(|id| self.held(id))
            .filter(|s| open.captures.iter().any(|(outer, _)| outer == s))
            .collect();
        let id = self.cx.lambdas.borrow().len();
        self.lambda_types(n, id, &open, over.map(|h| h.hand));
        let mut all = self.cx.lambdas.borrow_mut();
        all.push(ir::Lambda {
            loc,
            params,
            captures: open.captures,
            takes,
            slots: open.next,
            body,
        });
        drop(all);
        Expr::Closure(u32::try_from(id).unwrap_or(u32::MAX))
    }

    /// The slot binding `id` has in the innermost frame, if that frame
    /// binds or captures it; captures nothing.
    fn held(&self, id: usize) -> Option<u32> {
        let (frame, mut s) = self.find(id)?;
        for o in self.open.iter().skip(frame) {
            s = o.captures.iter().find(|(outer, _)| *outer == s)?.1;
        }
        Some(s)
    }

    fn arg_value(&mut self, a: u32) -> Expr {
        match self.exprs(a).first() {
            Some(&e) => self.expr(e),
            None => self.unsupported(a, "internal error: an empty argument".into()),
        }
    }

    fn test_call(&mut self, n: u32, callee: u32, op: &str, args: &[u32]) -> Expr {
        let op = match op {
            "equal" => TestOp::Equal,
            "not_equal" => TestOp::NotEqual,
            "check" => TestOp::Check,
            "fail" => TestOp::Fail,
            "simulated" => TestOp::Simulated,
            "forall" => match self.forall_codec(callee) {
                Ok(c) => TestOp::Forall(c),
                Err(why) => return self.unsupported(n, why),
            },
            other => return self.unsupported(n, not_built(&format!("`t.{other}`"), "step 5")),
        };
        let Some(base) = self.exprs(callee).first().copied() else {
            return self.unsupported(n, "internal error: a test call with no handle".into());
        };
        let test = Box::new(self.expr(base));
        let values = args.iter().map(|&a| self.arg_value(a)).collect();
        Expr::Test {
            op,
            test,
            args: values,
            loc: self.loc(n),
        }
    }

    /// The place expression `n` names: a local or `self`, then fields.
    fn place(&mut self, n: u32) -> Option<Place> {
        let mut fields = Vec::new();
        let mut cur = n;
        loop {
            match self.ast().kind(cur)? {
                SyntaxKind::FieldExpr => {
                    fields.push(self.member_name(cur));
                    cur = self.exprs(cur).first().copied()?;
                }
                SyntaxKind::ParenExpr => cur = self.exprs(cur).first().copied()?,
                SyntaxKind::NameExpr => {
                    let root = if self.ast().has_keyword(cur, Keyword::SelfValue) {
                        let s = self.self_slot?;
                        self.carry(0, s)
                    } else {
                        let id = self.cx.res?.locals.get(&cur).copied()?;
                        self.local(id)
                    };
                    fields.reverse();
                    return Some(Place { root, fields });
                }
                _ => return None,
            }
        }
    }

    fn op(&self, n: u32) -> Option<Punct> {
        self.ast()
            .tokens(n)
            .find_map(|t| match self.ast().token(t)?.kind {
                TokenKind::Punct(p) => Some(p),
                _ => None,
            })
    }

    /// The position of operator expression `n`'s operator token.
    fn op_loc(&self, n: u32) -> Loc {
        self.ast()
            .tokens(n)
            .find_map(|t| {
                let tok = self.ast().token(t)?;
                matches!(tok.kind, TokenKind::Punct(_)).then_some(tok.span)
            })
            .map_or_else(|| self.loc(n), |s| self.loc_at(s))
    }

    /// Whether operator expression `n` checks its result's range: `Checked`
    /// on a built-in integer operand, `Proved` when the checker proved the
    /// result fits, `None` on any other (design 437).
    fn overflow(&self, n: u32) -> Overflow {
        self.facts().map_or(Overflow::None, |f| {
            f.overflow(n, |t| self.cx.env.root(&self.ty(t)))
        })
    }

    fn prefix(&mut self, n: u32) -> Expr {
        let Some(&e) = self.exprs(n).first() else {
            return self.unsupported(n, "internal error: a prefix with no operand".into());
        };
        let op = match self.op(n) {
            Some(Punct::Minus) => UnOp::Neg,
            Some(Punct::Bang) => UnOp::Not,
            _ => return self.unsupported(n, "internal error: a prefix operator".into()),
        };
        Expr::Unary {
            op,
            expr: Box::new(self.expr(e)),
            loc: self.loc(n),
            overflow: self.overflow(n),
        }
    }

    fn binary(&mut self, n: u32) -> Expr {
        let kids = self.exprs(n);
        let (Some(&l), Some(&r)) = (kids.first(), kids.get(1)) else {
            return self.unsupported(n, "internal error: a binary operator".into());
        };
        let op = match self.op(n) {
            Some(Punct::AndAnd) => {
                return Expr::And(Box::new(self.expr(l)), Box::new(self.expr(r)));
            }
            Some(Punct::OrOr) => {
                return Expr::Or(Box::new(self.expr(l)), Box::new(self.expr(r)));
            }
            Some(Punct::Plus) => BinOp::Add,
            Some(Punct::Minus) => BinOp::Sub,
            Some(Punct::Star) => BinOp::Mul,
            Some(Punct::Slash) => BinOp::Div,
            Some(Punct::Percent) => BinOp::Rem,
            Some(Punct::EqEq) => BinOp::Eq,
            Some(Punct::NotEq) => BinOp::Ne,
            Some(Punct::Lt) => BinOp::Lt,
            Some(Punct::Le) => BinOp::Le,
            Some(Punct::Gt) => BinOp::Gt,
            Some(Punct::Ge) => BinOp::Ge,
            _ => return self.unsupported(n, "internal error: a binary operator".into()),
        };
        let loc = self.loc(n);
        // `+ - *` and `< <= > >=` on a type with no built-in one call its
        // `Add`, `Sub`, `Mul` or `Ord` (DOC-SPEC 6).
        let iface = match op {
            BinOp::Add => Some(("Add", "add")),
            BinOp::Sub => Some(("Sub", "sub")),
            BinOp::Mul => Some(("Mul", "mul")),
            BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => Some(("Ord", "cmp")),
            _ => None,
        };
        let operand = self
            .facts()
            .and_then(|f| f.ops.get(&n))
            .map(|t| self.ty(t))
            .filter(|t| !matches!(self.cx.env.root(t), Ty::Prim(_) | Ty::Unit));
        let op_at = self.op_loc(n);
        if let (Some((i, m)), Some(t)) = (iface, operand) {
            let target = mono::resolve(self.cx, &Def::Prelude(i), m, &t);
            let args = vec![Arg::Value(self.expr(l)), Arg::Value(self.expr(r))];
            let mut call = self.run(target, args, loc);
            if let Expr::Binary { op_at: at, .. } = &mut call {
                *at = op_at;
            }
            return if i == "Ord" {
                Expr::OrdTest {
                    op,
                    ord: Box::new(call),
                    loc,
                }
            } else {
                call
            };
        }
        let lhs = Box::new(self.expr(l));
        let rhs = Box::new(self.expr(r));
        let overflow = match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div => self.overflow(n),
            _ => Overflow::None,
        };
        let divisor = match op {
            BinOp::Div | BinOp::Rem => self.known(r),
            _ => None,
        };
        Expr::Binary {
            op,
            lhs,
            rhs,
            loc,
            op_at,
            overflow,
            divisor,
        }
    }

    /// The interval the checker proved for divisor or shift count `n`
    /// (design 716); `None` keeps every guard.
    fn known(&self, n: u32) -> Option<Box<Known>> {
        let &(lo, hi) = self.facts()?.known.get(&n)?;
        Some(Box::new(Known { lo, hi }))
    }

    fn if_expr(&mut self, n: u32) -> Expr {
        let kids: Vec<u32> = self.ast().nodes(n).collect();
        let (Some(&c), Some(&t)) = (kids.first(), kids.get(1)) else {
            return self.unsupported(n, "internal error: an `if`".into());
        };
        let cond = Box::new(self.expr(c));
        let then = Box::new(self.expr(t));
        let els = kids.get(2).map(|&e| Box::new(self.expr(e)));
        Expr::If { cond, then, els }
    }

    fn match_expr(&mut self, n: u32) -> Expr {
        let Some(&s) = self.exprs(n).first() else {
            return self.unsupported(n, "internal error: a `match`".into());
        };
        let scrutinee = Box::new(self.expr(s));
        let mut arms = Vec::new();
        for arm in self.ast().nodes(n).collect::<Vec<_>>() {
            if self.ast().kind(arm) != Some(SyntaxKind::MatchArm) {
                continue;
            }
            let kids: Vec<u32> = self.ast().nodes(arm).collect();
            let (Some(&p), Some(&b)) = (kids.first(), kids.get(1)) else {
                continue;
            };
            let pat = self.pattern(p);
            // A top-level `Err(...)` arm keeps the matched error's trace for
            // an `Err(...)` in its body (decision TR-3). No other type may
            // name a variant `Err` (E0196), so the name decides.
            let (pat, arm) = match pat {
                Pat::Ctor { ref name, .. } if name == "Err" => {
                    let slot = self.fresh();
                    let pat = Pat::Traced {
                        slot,
                        pat: Box::new(pat),
                    };
                    (pat, Some(slot))
                }
                pat => (pat, self.err_arm),
            };
            let outer = std::mem::replace(&mut self.err_arm, arm);
            let body = self.expr(b);
            self.err_arm = outer;
            arms.push((pat, body));
        }
        Expr::Match {
            scrutinee,
            arms,
            loc: self.loc(n),
        }
    }

    /// `select` (spec section 11, "Select"). The checker has proved each
    /// arm's channel expression a std `Receiver.recv` or `Sender.send`
    /// (E0620), so it lowers to an `Expr::Std` whose arguments are the
    /// handle, the capability and the message; those are taken apart.
    fn select_expr(&mut self, n: u32) -> Expr {
        let mut arms = Vec::new();
        let mut els = None;
        for a in self.ast().nodes(n).collect::<Vec<_>>() {
            let kind = self.ast().kind(a);
            let parts = crate::syntax::arm_parts(self.ast(), a);
            if kind == Some(SyntaxKind::SelectElse) {
                if let Some(b) = parts.body {
                    els = Some(Box::new(self.expr(b)));
                }
                continue;
            }
            if kind != Some(SyntaxKind::SelectArm) {
                continue;
            }
            let (Some(p), Some(op), Some(b)) = (parts.pattern, parts.op, parts.body) else {
                return self.unsupported(n, "internal error: a `select` arm".into());
            };
            let guard = parts
                .guard
                .and_then(|g| self.exprs(g).first().copied())
                .map(|g| self.expr(g));
            let Some((chan, io, message)) = self.channel_op(op) else {
                return self.unsupported(
                    op,
                    "internal error: a `select` arm that is no channel operation".into(),
                );
            };
            let pat = self.pattern(p);
            let body = self.expr(b);
            arms.push(ir::SelectArm {
                guard,
                chan,
                io,
                message,
                pat,
                body,
            });
        }
        Expr::Select {
            arms,
            els,
            loc: self.loc(n),
        }
    }

    /// The handle, capability and message (for `send`) of a select arm's
    /// channel call; `None` when it is not one.
    fn channel_op(&mut self, op: u32) -> Option<(Expr, Expr, Option<Expr>)> {
        let call = match self.expr(op) {
            Expr::Std { op, args, .. } => {
                let send = {
                    let all = self.cx.std.borrow();
                    let r = all.get(op as usize)?;
                    match (r.owner.as_str(), r.name.as_str()) {
                        ("Receiver", "recv") => false,
                        ("Sender", "send") => true,
                        _ => return None,
                    }
                };
                (send, args)
            }
            _ => return None,
        };
        let (send, args) = call;
        let mut values = args.into_iter().map(|a| match a {
            ir::Arg::Value(e) => Some(e),
            ir::Arg::Mut(_) => None,
        });
        let chan = values.next()??;
        let io = values.next()??;
        let message = if send { Some(values.next()??) } else { None };
        if values.next().is_some() {
            return None;
        }
        Some((chan, io, message))
    }

    fn block(&mut self, n: u32) -> Expr {
        let kids: Vec<u32> = self
            .ast()
            .nodes(n)
            .filter(|&c| self.ast().kind(c).is_some_and(is_stmt))
            .collect();
        let (tail, rest) = match kids.split_last() {
            Some((&last, rest)) if self.ast().kind(last) == Some(SyntaxKind::ExprStmt) => {
                (Some(last), rest)
            }
            _ => (None, kids.as_slice()),
        };
        let stmts = rest.iter().map(|&s| self.stmt(s)).collect();
        let tail = tail.map(|t| Box::new(self.expr(t)));
        Expr::Block { stmts, tail }
    }

    // ---- statements ----

    fn stmt(&mut self, n: u32) -> Stmt {
        let Some(kind) = self.ast().kind(n) else {
            return Stmt::Expr(self.unsupported(n, "internal error: a missing node".into()));
        };
        match kind {
            SyntaxKind::LetStmt => {
                let pat = self
                    .ast()
                    .nodes(n)
                    .find(|&c| self.ast().kind(c).is_some_and(is_pattern));
                let value = self.exprs(n).last().copied();
                match (pat, value) {
                    (Some(p), Some(v)) => {
                        let e = self.expr(v);
                        Stmt::Let(self.pattern(p), e)
                    }
                    _ => Stmt::Expr(self.unsupported(n, "internal error: a `let`".into())),
                }
            }
            SyntaxKind::VarStmt => {
                let slot = self.binding(n);
                match self.exprs(n).last() {
                    Some(&v) => Stmt::Let(Pat::Bind(slot), self.expr(v)),
                    None => Stmt::Expr(self.unsupported(n, "internal error: a `var`".into())),
                }
            }
            SyntaxKind::AssignStmt => {
                let kids = self.exprs(n);
                let (Some(&p), Some(&v)) = (kids.first(), kids.get(1)) else {
                    return Stmt::Expr(self.unsupported(n, "internal error: an assignment".into()));
                };
                let value = self.expr(v);
                match self.place(p) {
                    Some(place) => self.checked_store(n, Stmt::Assign(place, value)),
                    None => Stmt::Expr(
                        self.unsupported(p, "internal error: an assignment place".into()),
                    ),
                }
            }
            SyntaxKind::WhileStmt => {
                let kids = self.exprs(n);
                let (Some(&c), Some(&b)) = (kids.first(), kids.get(1)) else {
                    return Stmt::Expr(self.unsupported(n, "internal error: a `while`".into()));
                };
                Stmt::While {
                    cond: self.expr(c),
                    body: self.expr(b),
                    at: self.loc(n),
                }
            }
            SyntaxKind::WhileLetStmt => {
                let some = self.some_inner(n);
                let kids = self.exprs(n);
                let (Some(p), Some(&v), Some(&b)) = (some, kids.first(), kids.get(1)) else {
                    return Stmt::Expr(self.unsupported(n, "internal error: a `while let`".into()));
                };
                let value = self.expr(v);
                Stmt::WhileSome {
                    pat: self.pattern(p),
                    value,
                    body: self.expr(b),
                    at: self.loc(n),
                }
            }
            SyntaxKind::ForStmt => self.for_stmt(n),
            // `for { }` runs as `while true { }` would.
            SyntaxKind::LoopStmt => {
                let Some(&b) = self.exprs(n).first() else {
                    return Stmt::Expr(self.unsupported(n, "internal error: a `for { }`".into()));
                };
                Stmt::While {
                    cond: Expr::Bool(true),
                    body: self.expr(b),
                    at: self.loc(n),
                }
            }
            SyntaxKind::GuardStmt => self.guard(n),
            // A deferred call runs when its block exits normally (design
            // 044).
            SyntaxKind::DeferStmt => match self.exprs(n).first().copied() {
                Some(call) => Stmt::Defer(self.expr(call)),
                None => Stmt::Expr(self.unsupported(n, "internal error: an empty `defer`".into())),
            },
            SyntaxKind::AssertStmt => {
                let cond = self.exprs(n).first().copied();
                let msg = self.ast().node_of(n, SyntaxKind::StringLit);
                match (cond, msg) {
                    (Some(c), Some(m)) => {
                        let cond = self.expr(c);
                        Stmt::Assert {
                            cond,
                            message: self.string(m),
                            loc: self.loc(n),
                        }
                    }
                    _ => Stmt::Expr(self.unsupported(n, "internal error: an `assert`".into())),
                }
            }
            _ => Stmt::Expr(self.expr(n)),
        }
    }

    /// The pattern inside `Some(p)` or `Ok(p)` of a `while let` or `guard`.
    fn some_inner(&self, n: u32) -> Option<u32> {
        let ctor = self.ast().node_of(n, SyntaxKind::CtorPat)?;
        let list = self.ast().node_of(ctor, SyntaxKind::SubPatList)?;
        self.ast()
            .nodes(list)
            .find(|&c| self.ast().kind(c).is_some_and(is_pattern))
    }

    fn for_stmt(&mut self, n: u32) -> Stmt {
        let pat = self
            .ast()
            .nodes(n)
            .find(|&c| self.ast().kind(c).is_some_and(is_pattern));
        let kids = self.exprs(n);
        let Some(p) = pat else {
            return Stmt::Expr(self.unsupported(n, "internal error: a `for`".into()));
        };
        let op = self
            .ast()
            .tokens(n)
            .find_map(|t| match self.ast().token(t)?.kind {
                TokenKind::Punct(op) if op.is_range_op() => Some(op),
                _ => None,
            });
        if let Some(op) = op {
            let (Some(&lo), Some(&hi), Some(&b)) = (kids.first(), kids.get(1), kids.get(2)) else {
                return Stmt::Expr(self.unsupported(n, "internal error: a `for` range".into()));
            };
            let pat = self.pattern(p);
            let (low, high) = (self.expr(lo), self.expr(hi));
            return Stmt::ForRange {
                pat,
                low,
                high,
                inclusive: op.range_is_inclusive(),
                body: self.expr(b),
                at: self.loc(n),
            };
        }
        let (Some(&it), Some(&b)) = (kids.first(), kids.get(1)) else {
            return Stmt::Expr(self.unsupported(n, "internal error: a `for`".into()));
        };
        let pat = self.pattern(p);
        let items = self.expr(it);
        let body = self.expr(b);
        let release = if self.loops_over_data(n) {
            ItemRelease::Unseen
        } else if may_let_go(&items, &body) {
            ItemRelease::WithPassAlone
        } else {
            ItemRelease::WithPass
        };
        Stmt::ForEach {
            pat,
            release,
            items,
            body,
            loc: self.loc(it),
            at: self.loc(n),
        }
    }

    /// Whether the collection that `for` statement `n` walks is known to be
    /// `Data`, so no program can tell when it releases an item.
    fn loops_over_data(&self, n: u32) -> bool {
        let t = self.facts().and_then(|f| f.loop_tys.get(&n));
        t.is_some_and(|t| self.cx.env.is_data(&self.ty(t)) == Tri::Yes)
    }

    fn guard(&mut self, n: u32) -> Stmt {
        let inner = self.some_inner(n);
        let value = self.exprs(n).first().copied();
        let els = self.ast().node_of(n, SyntaxKind::Block);
        let (Some(p), Some(v), Some(b)) = (inner, value, els) else {
            return Stmt::Expr(self.unsupported(n, "internal error: a `guard`".into()));
        };
        let error = self
            .ast()
            .node_of(n, SyntaxKind::GuardElse)
            .and_then(|g| self.ast().node_of(g, SyntaxKind::BindPat))
            .map(|name| self.binding(name));
        let value = self.expr(v);
        let pat = self.pattern(p);
        // The `else` of an `Ok` guard acts as an `Err(_)` arm (DOC-SPEC 7),
        // so an `Err(...)` in it continues the error's trace (decision
        // TR-7). A `Some` guard leaves the arm around it in force.
        let is_ok = self
            .ast()
            .node_of(n, SyntaxKind::CtorPat)
            .and_then(|c| self.ast().upper(c))
            .is_some_and(|t| self.ast().text(t) == "Ok");
        let trace = is_ok.then(|| self.fresh());
        let outer = self.err_arm;
        if trace.is_some() {
            self.err_arm = trace;
        }
        let els = self.expr(b);
        self.err_arm = outer;
        Stmt::Guard {
            pat,
            value,
            error,
            trace,
            els,
        }
    }

    // ---- patterns ----

    fn pattern(&mut self, p: u32) -> Pat {
        let Some(kind) = self.ast().kind(p) else {
            return Pat::Wild;
        };
        let loc = self.loc(p);
        match kind {
            SyntaxKind::WildcardPat => Pat::Wild,
            SyntaxKind::BindPat => Pat::Bind(self.binding(p)),
            SyntaxKind::UnitPat => Pat::Unit,
            SyntaxKind::LiteralPat => self.literal_pattern(p),
            SyntaxKind::RangePat => self.range_pattern(p),
            SyntaxKind::TuplePat => {
                let kids: Vec<u32> = self
                    .ast()
                    .nodes(p)
                    .filter(|&c| self.ast().kind(c).is_some_and(is_pattern))
                    .collect();
                Pat::Tuple(kids.into_iter().map(|c| self.pattern(c)).collect())
            }
            SyntaxKind::CtorPat => self.ctor_pattern(p),
            SyntaxKind::IsPat => self.is_pattern(p, loc),
            _ => Pat::Unsupported {
                what: format!(
                    "internal error: no lowering for the pattern {}",
                    kind.name()
                ),
                loc,
            },
        }
    }

    /// `e is T`: the member `T` of an error union, by its type and type
    /// arguments in this instance (design 034).
    fn is_pattern(&mut self, p: u32, loc: Loc) -> Pat {
        let t = self
            .facts()
            .and_then(|f| f.is_pats.get(&p))
            .map(|t| self.ty(t));
        let Some((ty, targs)) = t.as_ref().and_then(|t| mono::member_key(self.cx, t)) else {
            return Pat::Unsupported {
                what: not_built(
                    "an `is` pattern on a member that is no package type",
                    "step 5",
                ),
                loc,
            };
        };
        let bound = self.cx.res.is_some_and(|r| r.binds.contains_key(&p));
        let pat = if bound {
            Pat::Bind(self.binding(p))
        } else {
            Pat::Wild
        };
        Pat::Is {
            ty,
            targs,
            pat: Box::new(pat),
        }
    }

    fn literal_pattern(&mut self, p: u32) -> Pat {
        if let Some(s) = self.ast().node_of(p, SyntaxKind::StringLit) {
            return match self.plain_text(s) {
                Some(t) => Pat::Str(t),
                None => Pat::Wild,
            };
        }
        if let [c] = self.ast().chars_of(p).as_slice() {
            return Pat::Chars {
                low: *c,
                high: *c,
                inclusive: true,
            };
        }
        let negative = self.has_punct(p, Punct::Minus);
        for t in self.ast().tokens(p) {
            let Some(tok) = self.ast().token(t) else {
                continue;
            };
            match tok.kind {
                TokenKind::Keyword(Keyword::True) => return Pat::Bool(true),
                TokenKind::Keyword(Keyword::False) => return Pat::Bool(false),
                TokenKind::Int => {
                    let text = tok
                        .value
                        .clone()
                        .unwrap_or_else(|| self.ast().text(t).to_string());
                    if let Some(v) = parse_int(&text) {
                        return Pat::Int(if negative { -v } else { v });
                    }
                }
                _ => {}
            }
        }
        Pat::Unsupported {
            what: "internal error: a literal pattern".into(),
            loc: self.loc(p),
        }
    }

    fn range_pattern(&mut self, p: u32) -> Pat {
        let mut bounds = Vec::new();
        let mut negative = false;
        let mut inclusive = false;
        for t in self.ast().tokens(p) {
            let Some(tok) = self.ast().token(t) else {
                continue;
            };
            match tok.kind {
                TokenKind::Punct(Punct::Minus) => negative = true,
                TokenKind::Punct(Punct::DotDotEq) => inclusive = true,
                TokenKind::Int => {
                    let text = tok
                        .value
                        .clone()
                        .unwrap_or_else(|| self.ast().text(t).to_string());
                    let v = parse_int(&text).unwrap_or_default();
                    bounds.push(if negative { -v } else { v });
                    negative = false;
                }
                _ => {}
            }
        }
        if let [low, high] = self.ast().chars_of(p).as_slice() {
            return Pat::Chars {
                low: *low,
                high: *high,
                inclusive,
            };
        }
        match bounds.as_slice() {
            [low, high] => Pat::Range {
                low: *low,
                high: *high,
                inclusive,
            },
            _ => Pat::Unsupported {
                what: "internal error: a range pattern".into(),
                loc: self.loc(p),
            },
        }
    }

    fn ctor_pattern(&mut self, p: u32) -> Pat {
        let name = self
            .ast()
            .upper(p)
            .map(|t| self.ast().text(t).to_string())
            .unwrap_or_default();
        // The one part of a capability type is not its record's only field.
        let part = self.only_part(p);
        let mut fields = Vec::new();
        if let Some(list) = self.ast().node_of(p, SyntaxKind::SubPatList) {
            let kids: Vec<u32> = self
                .ast()
                .nodes(list)
                .filter(|&c| self.ast().kind(c) != Some(SyntaxKind::RestPat))
                .collect();
            let single = kids.len() == 1;
            for c in kids {
                match self.ast().kind(c) {
                    Some(SyntaxKind::FieldPat) => {
                        let field = self
                            .ast()
                            .lower(c)
                            .map(|t| self.ast().text(t).to_string())
                            .unwrap_or_default();
                        let sub = self
                            .ast()
                            .nodes(c)
                            .find(|&s| self.ast().kind(s).is_some_and(is_pattern));
                        let pat = match sub {
                            Some(s) => self.pattern(s),
                            None => Pat::Wild,
                        };
                        fields.push((FieldKey::Name(field), pat));
                    }
                    // A bare name: the one positional field, or the field
                    // of that name when the constructor has several.
                    Some(SyntaxKind::BindPat) => {
                        let field = self
                            .ast()
                            .lower(c)
                            .map(|t| self.ast().text(t).to_string())
                            .unwrap_or_default();
                        let pat = self.pattern(c);
                        let key = match &part {
                            Some(part) => FieldKey::Name(part.clone()),
                            None if single => FieldKey::Bare(field),
                            None => FieldKey::Name(field),
                        };
                        fields.push((key, pat));
                    }
                    _ => {
                        let pat = self.pattern(c);
                        let key = part.clone().map_or(FieldKey::Only, FieldKey::Name);
                        fields.push((key, pat));
                    }
                }
            }
        }
        let ctor = Pat::Ctor { name, fields };
        // On an error union the pattern matches only the member owning
        // its variant (design 750): the member is named by type, never by
        // the variant's name.
        // A pattern with no fact must not match by name on any member.
        let Some(facts) = self.facts().filter(|f| f.ctor_pats.contains_key(&p)) else {
            return Pat::Unsupported {
                what: "internal error: a constructor pattern the checker did not type".into(),
                loc: self.loc(p),
            };
        };
        let Some(owner) = facts.ctor_member(p, |t| self.ty(t)) else {
            return ctor;
        };
        match mono::member_key(self.cx, &owner) {
            Some((ty, targs)) => Pat::Is {
                ty,
                targs,
                pat: Box::new(ctor),
            },
            // UN-10 admits only members `member_key` names: unreachable
            // from source.
            None => Pat::Unsupported {
                what: not_built(
                    "a constructor pattern on a member that is no package type",
                    "step 5",
                ),
                loc: self.loc(p),
            },
        }
    }
}

/// A typed std member the interpreter does not run yet: the I/O std of
/// build step 5 (design 036).
pub(super) fn io_not_built(owner: &str, name: &str) -> String {
    not_built(&format!("`{owner}.{name}`"), "step 5")
}

fn refine_not_built() -> String {
    not_built("`.of` on a refinement with no check", "step 6")
}

/// The value at place `p`.
fn place_expr(p: Place) -> Expr {
    p.fields
        .into_iter()
        .fold(Expr::Local(p.root), |base, name| Expr::Field {
            base: Box::new(base),
            name,
            loc: Loc::default(),
        })
}

/// Whether what holds `items`, the collection a `for` walks, may let go of
/// it while the loop runs `body`: the body can change the place `items`
/// reads, something it is in or something in it, or `items` reads no place
/// at all.
fn may_let_go(items: &Expr, body: &Expr) -> bool {
    let Some((root, path)) = read_place(items) else {
        return true;
    };
    let Expr::Local(root) = root else {
        return false;
    };
    // The shorter path being the start of the other is one place in the
    // other, or both the same.
    changed(body)
        .iter()
        .any(|p| p.root == *root && p.fields.iter().zip(&path).all(|(a, b)| a == b))
}

fn is_expr(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::Literal
            | SyntaxKind::StringLit
            | SyntaxKind::NameExpr
            | SyntaxKind::TodoExpr
            | SyntaxKind::UnitExpr
            | SyntaxKind::ParenExpr
            | SyntaxKind::TupleExpr
            | SyntaxKind::ListExpr
            | SyntaxKind::IfExpr
            | SyntaxKind::MatchExpr
            | SyntaxKind::SelectExpr
            | SyntaxKind::Lambda
            | SyntaxKind::BinExpr
            | SyntaxKind::PrefixExpr
            | SyntaxKind::FieldExpr
            | SyntaxKind::CallExpr
            | SyntaxKind::TryExpr
            | SyntaxKind::Block
            | SyntaxKind::ReturnStmt
            | SyntaxKind::BreakStmt
            | SyntaxKind::ContinueStmt
            | SyntaxKind::ErrorExpr
    )
}

/// Why member `m` is not lowered: the checker left it untyped, on a
/// type it does not close to members.
fn open_member(m: &str) -> String {
    format!(
        "not built yet in the bootstrap interpreter: `.{m}`, a member the checker leaves untyped"
    )
}

fn is_stmt(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::LetStmt
            | SyntaxKind::VarStmt
            | SyntaxKind::AssignStmt
            | SyntaxKind::ForStmt
            | SyntaxKind::LoopStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt
            | SyntaxKind::GuardStmt
            | SyntaxKind::ReturnStmt
            | SyntaxKind::BreakStmt
            | SyntaxKind::ContinueStmt
            | SyntaxKind::AssertStmt
            | SyntaxKind::DeferStmt
            | SyntaxKind::ExprStmt
    )
}

fn is_pattern(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::WildcardPat
            | SyntaxKind::BindPat
            | SyntaxKind::LiteralPat
            | SyntaxKind::RangePat
            | SyntaxKind::CtorPat
            | SyntaxKind::TuplePat
            | SyntaxKind::IsPat
            | SyntaxKind::UnitPat
    )
}

pub(super) fn parse_int(text: &str) -> Option<i128> {
    let t = text.replace('_', "");
    let v = if let Some(h) = t.strip_prefix("0x") {
        u64::from_str_radix(h, 16).ok()?
    } else if let Some(b) = t.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()?
    } else {
        t.parse::<u64>().ok()?
    };
    Some(i128::from(v))
}

/// The IR type of a numeric prelude type.
fn num(p: Prim) -> ir::Num {
    let t = Ty::Prim(p);
    if p.is_float() {
        ir::Num::Float(float_ty(Some(&t)))
    } else {
        ir::Num::Int(int_ty(Some(&t)))
    }
}

fn int_ty(t: Option<&Ty>) -> IntTy {
    match t {
        Some(Ty::Prim(p)) => match p {
            Prim::Int8 => IntTy::Int8,
            Prim::Int16 => IntTy::Int16,
            Prim::Int32 => IntTy::Int32,
            Prim::UInt8 => IntTy::UInt8,
            Prim::UInt16 => IntTy::UInt16,
            Prim::UInt32 => IntTy::UInt32,
            Prim::UInt64 => IntTy::UInt64,
            _ => IntTy::Int,
        },
        // A refinement's literal: the prelude ones and those in reach are
        // over `Int`.
        _ => IntTy::Int,
    }
}

fn float_ty(t: Option<&Ty>) -> FloatTy {
    match t {
        Some(Ty::Prim(Prim::Float32)) => FloatTy::Float32,
        _ => FloatTy::Float,
    }
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, lower_package};
    use agl_ir::{Expr, ItemRelease, Stmt};
    use std::fmt::Write;

    /// No output shows a loop that copies its list for nothing, so the
    /// loops that must not are asked here, and each kind that must beside
    /// them (decision MS-16).
    #[test]
    fn a_loop_lets_go_only_when_its_body_may_and_a_program_can_tell() {
        let src = "module app

type Box = { fs: Fs, n: Int }

let all: Fs = [fn(n: Int) -> Int { n }]

fn untouched(fs: Fs) {
  for _ in fs {}
}

fn constant() {
  for _ in all {}
}

fn field(b: Box) {
  for _ in b.fs {}
}

fn data(; xs: mut List<Int>) {
  for _ in xs {
    xs = []
  }
}

fn other(fs: Fs; more: mut Fs) {
  for _ in fs {
    more = []
  }
}

fn yes_assigned(; fs: mut Fs) {
  for _ in fs {
    fs = []
  }
}

fn yes_passed(; b: mut Box) {
  for _ in b.fs {
    yes_assigned(fs: mut b.fs)
  }
}

fn beside(; b: mut Box) {
  for _ in b.fs {
    b.n = 1
  }
}

fn yes_field(; b: mut Box) {
  for _ in b.fs {
    b.fs = []
  }
}

fn yes_record(other: Box; b: mut Box) {
  for _ in b.fs {
    b = other
  }
}

type Outer = { some: Option<Box>, n: Int }

fn yes_past_a_try(; o: mut Outer) -> Option<Int> {
  for _ in o.some?.fs {
    o.some = None
  }
  return None
}

fn yes_made(fs: Fs) {
  for _ in fs.slice(from: 0, to: 1) {}
}

fn walk<T>(; xs: mut List<T>) {
  for _ in xs {
    xs = []
  }
}

fn both(; xs: mut List<Int>, fs: mut Fs) {
  walk(xs: mut xs)
  walk(xs: mut fs)
}
"
        .replace("Fs", "List<fn(Int) -> Int>");
        let pkg = PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".into(), src.into())],
        };
        let (report, prog) = lower_package(pkg);
        let diags: Vec<_> = report.files.iter().map(|f| &f.diagnostics).collect();
        let prog = prog.unwrap_or_else(|| panic!("{diags:?} {:?}", report.internal));
        let mut loops = 0;
        for f in &prog.funcs {
            let Expr::Block { stmts, .. } = &f.body else {
                continue;
            };
            for s in stmts {
                if let Stmt::ForEach { release, .. } = s {
                    let over_fns = f.name.contains("fn");
                    let want = if f.name.contains("data") || f.name.contains("walk") && !over_fns {
                        ItemRelease::Unseen
                    } else if f.name.contains("yes_") || f.name.contains("walk") {
                        ItemRelease::WithPassAlone
                    } else {
                        ItemRelease::WithPass
                    };
                    assert_eq!(*release, want, "{}", f.name);
                    loops += 1;
                }
            }
        }
        assert_eq!(loops, 14, "twelve loops and two of `walk`");
    }

    /// Each slot the source binds has its name and place there, the ones
    /// the lowering makes have none, and each loop knows where it starts.
    #[test]
    fn slots_are_named_and_loops_are_placed() {
        let src = "module app

pub type P = { n: Int }

pub fn P.walk(mut self, xs: mut List<Int>; more: List<Int>) {
  let (a, _) = (1, 2)
  while self.n < a {
    self.n = self.n + 1
  }
  while let Some(x) = xs.pop() {
    self.n = x
  }
  for i in 0..<3 {
    self.n = i
  }
  out: for x in more {
    self.n = x
    for {
      break out
    }
  }
}
";
        let pkg = PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".into(), src.into())],
        };
        let run = move || lower_package(pkg);
        let lowered = std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(run)
            .expect("a thread");
        let (report, prog) = lowered.join().expect("no panic");
        let prog = prog.unwrap_or_else(|| panic!("{report:?}"));
        let f = prog
            .funcs
            .iter()
            .find(|f| f.name.ends_with("walk"))
            .expect("`walk`");
        let types = f.types.as_ref().expect("its types");
        assert_eq!(types.names.len(), types.slots.len());
        let named: Vec<(&str, u32, u32)> = (types.names.iter().flatten())
            .map(|n| (n.name.as_str(), n.loc.line, n.loc.col))
            .collect();
        assert_eq!(
            named,
            [
                ("self", 5, 19),
                ("xs", 5, 25),
                ("more", 5, 44),
                ("a", 6, 8),
                ("x", 10, 18),
                ("i", 13, 7),
                ("x", 16, 12),
            ]
        );
        let mut loops = Vec::new();
        let mut todo = vec![&f.body];
        while let Some(e) = todo.pop() {
            if let Expr::Block { stmts, .. } = e {
                for s in stmts {
                    if let Stmt::While { at, .. }
                    | Stmt::WhileSome { at, .. }
                    | Stmt::ForRange { at, .. }
                    | Stmt::ForEach { at, .. } = s
                    {
                        loops.push((at.line, at.col));
                    }
                }
            }
            agl_ir::walk::children(e, &mut todo);
        }
        loops.sort_unstable();
        assert_eq!(loops, [(7, 3), (10, 3), (13, 3), (16, 3), (18, 5)]);
    }

    /// A lambda's frame holds its captures, parameters and own bindings,
    /// however many bindings the body around it has (#378).
    #[test]
    fn lambda_frame_is_dense() {
        let mut src = String::from("module app\n\npub fn wide(k: Int) -> Int {\n  let v0 = k\n");
        for i in 1..1000 {
            writeln!(src, "  let v{i} = v{} + 1", i - 1).expect("a string takes text");
        }
        src.push_str("  let f = fn(n: Int) -> Int {\n    let m = n + v500\n    return m\n  }\n");
        src.push_str("  return f(v999)\n}\n");
        let run = move || {
            let pkg = PackageSource {
                manifest: b"[package]\nname = \"app\"\n".to_vec(),
                files: vec![("src/main.agl".into(), src.into_bytes())],
            };
            let (report, prog) = lower_package(pkg);
            let prog = prog.unwrap_or_else(|| {
                let diags: Vec<_> = report.files.iter().map(|f| &f.diagnostics).collect();
                panic!("the package lowers: {diags:?} {:?}", report.internal)
            });
            let l = prog.lambdas.first().expect("one lambda");
            assert_eq!(l.captures.len(), 1, "captures `v500` only");
            assert_eq!(l.params.len(), 1);
            assert_eq!(l.slots, 3, "one capture, one parameter, one binding");
            assert!(l.captures.iter().all(|&(_, inner)| inner < l.slots));
        };
        std::thread::Builder::new()
            .stack_size(256 << 20)
            .spawn(run)
            .expect("a thread")
            .join()
            .expect("no panic");
    }
}
