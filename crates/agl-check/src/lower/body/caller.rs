//! Capability types (DOC-SPEC 8, "Capability types"; design 1095). One is
//! an ordinary record to a backend: its parts, then the scope they belong
//! to ([`super::super::SCOPE`]). A `Group<X>` is `X`'s record too: the
//! parts of the value it was opened through, and the group as the scope.
//!
//! A std function over `C` takes only a scope. Where `C` is a capability
//! type, its call gets the scope of the value, and each body it runs is
//! handed a value of the type made there, from the parts of the value the
//! caller passed and the scope the std function gives ([`Handed`]). Two
//! operations no listing has do that, both of owner `Io`:
//!
//! - `in(part, s)`: `part` with its limits, in scope `s`;
//! - `scope(parts…)`: the scope the first part is in. Parts of two
//!   simulated worlds end the test.

use super::super::SCOPE;
use super::{Body, Open, StdAt, StdUses, TyMode};
use crate::std_lib;
use crate::types::std_sigs::is_caller;
use crate::types::{ACCESSORS, Def, Tri, Ty};
use agl_ir::{self as ir, Arg, Expr, FuncId, Loc, Mode, Overflow, Pat, Place, Stmt};
use agl_syntax::SyntaxKind;

/// A capability type.
pub(super) struct Caller {
    ty: Ty,
    id: ir::TypeId,
    parts: Vec<(String, Ty)>,
}

/// What a std function over `C` gives a body it runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Hand {
    /// A `C`, in the scope the body runs in.
    Scope,
    /// A `Group<C>`.
    Group,
}

impl Hand {
    /// The type of what the std function itself passes.
    pub(super) fn token(self) -> Ty {
        let scope = Ty::prelude("TaskScope", Vec::new());
        match self {
            Hand::Scope => scope,
            Hand::Group => Ty::prelude("Group", vec![scope]),
        }
    }
}

/// How a body gets its `C` or `Group<C>`.
pub(super) struct Handed<'x> {
    caller: &'x Caller,
    /// The slot, in the frame around the body, of the value whose parts
    /// it gets.
    opener: u32,
    pub(super) hand: Hand,
}

/// An argument of a std call over `C`: the expression node, or a value
/// lowered already.
pub(super) enum Given {
    Node(u32),
    Value(Expr),
}

/// What a std function over `C` does with one of its arguments.
enum Role {
    /// Takes it as it is.
    Plain,
    /// It is the caller's `C` or `Group<C>`.
    Caller,
    /// Runs it, a function of these parameters and result.
    Body(Hand, Vec<(TyMode, Ty)>, Ty),
}

/// What a listing's parameter type `t` is in terms of `C`.
fn hand_of(t: &Ty) -> Option<Hand> {
    match t {
        Ty::Param(p) if is_caller(p) => Some(Hand::Scope),
        Ty::Named(Def::Prelude("Group"), a) => match a.as_slice() {
            [Ty::Param(p)] if is_caller(p) => Some(Hand::Group),
            _ => None,
        },
        _ => None,
    }
}

fn field(base: Expr, name: &str, loc: Loc) -> Expr {
    Expr::Field {
        base: Box::new(base),
        name: name.to_string(),
        loc,
    }
}

/// `tail` after `stmts`; `tail` alone when there are none.
fn block(stmts: Vec<Stmt>, tail: Expr) -> Expr {
    if stmts.is_empty() {
        return tail;
    }
    Expr::Block {
        stmts,
        tail: Some(Box::new(tail)),
    }
}

impl Body<'_, '_> {
    /// Capability type `t`; `None` for any other type.
    pub(super) fn caller(&self, t: &Ty) -> Option<Caller> {
        if !self.cx.env.capability_type(t) {
            return None;
        }
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return None;
        };
        Some(Caller {
            ty: t.clone(),
            id: *self.cx.ids.types.get(&(*module, name.to_string()))?,
            parts: self.cx.env.fields(t).unwrap_or_default(),
        })
    }

    /// The name of the one part of the capability type that constructor
    /// pattern `p` matches; `None` when `p` matches anything else.
    pub(super) fn only_part(&self, p: u32) -> Option<String> {
        let (owner, _) = self.facts()?.ctor_pats.get(&p)?;
        match self.caller(owner)?.parts.as_slice() {
            [(name, _)] => Some(name.clone()),
            _ => None,
        }
    }

    /// The slot of value `e` of type `t`: its own when it is a local, else
    /// a new one, which `stmts` fills.
    fn held_value(&mut self, e: Expr, t: &Ty, stmts: &mut Vec<Stmt>) -> u32 {
        if let Expr::Local(s) = e {
            return s;
        }
        let s = self.typed_slot(t);
        stmts.push(Stmt::Let(Pat::Bind(s), e));
        s
    }

    /// The call of one of the two operations of owner `Io`.
    fn io_op(&self, name: &str, args: Vec<Expr>, loc: Loc) -> Expr {
        Expr::Std {
            op: self.std_op("Io", name),
            args: args.into_iter().map(Arg::Value).collect(),
            loc,
            ord: None,
            codec: None,
            stream: None,
            overflow: Overflow::None,
            count: None,
        }
    }

    /// The value of `x` in scope `scope`, with the parts of the value in
    /// slot `of`: in that scope, or for [`Hand::Group`] as they are.
    fn remade(&self, x: &Caller, hand: Hand, of: u32, scope: &Expr, loc: Loc) -> Expr {
        let part = |(name, _): &(String, Ty)| {
            let part = field(Expr::Local(of), name, loc);
            match hand {
                Hand::Group => part,
                Hand::Scope => self.io_op("in", vec![part, scope.clone()], loc),
            }
        };
        let mut args: Vec<Expr> = x.parts.iter().map(part).collect();
        args.push(scope.clone());
        self.record(x, args)
    }

    fn record(&self, x: &Caller, args: Vec<Expr>) -> Expr {
        Expr::Construct {
            ty: x.id,
            targs: super::mono::type_args(self.cx, &[]),
            variant: None,
            args,
        }
    }

    /// The constructor of `x` called with `parts`, one for each in order.
    pub(super) fn assemble(&mut self, x: &Caller, parts: Vec<Expr>, loc: Loc) -> Expr {
        let mut stmts = Vec::new();
        let mut args = Vec::with_capacity(parts.len() + 1);
        for (e, (_, t)) in parts.into_iter().zip(&x.parts) {
            args.push(Expr::Local(self.held_value(e, t, &mut stmts)));
        }
        args.push(self.io_op(SCOPE, args.clone(), loc));
        block(stmts, self.record(x, args))
    }

    /// The record update `x(args…, ..base)`, checked as a construction is.
    pub(super) fn caller_update(&mut self, x: &Caller, args: &[u32], base: u32, loc: Loc) -> Expr {
        let mut stmts = Vec::new();
        let mut given = Vec::with_capacity(args.len());
        for &a in args {
            let part = self.label(a);
            let Some((name, t)) = x.parts.iter().find(|(p, _)| Some(p) == part.as_ref()) else {
                return self.unsupported(a, "internal error: an update of an unknown part".into());
            };
            let e = self.arg_value(a);
            given.push((name, self.held_value(e, t, &mut stmts)));
        }
        let e = self.arg_value(base);
        let base = self.held_value(e, &x.ty, &mut stmts);
        let part = |(name, _): &(String, Ty)| match given.iter().find(|(g, _)| *g == name) {
            Some((_, s)) => Expr::Local(*s),
            None => field(Expr::Local(base), name, loc),
        };
        let parts = x.parts.iter().map(part).collect();
        let made = self.assemble(x, parts, loc);
        block(stmts, made)
    }

    /// `g.io` of the `Group<x>` that `group` gives.
    pub(super) fn group_io(&mut self, x: &Caller, group: Expr, loc: Loc) -> Expr {
        let mut stmts = Vec::new();
        let g = self.held_value(group, &Ty::prelude("Group", vec![x.ty.clone()]), &mut stmts);
        let scope = field(Expr::Local(g), SCOPE, loc);
        let made = self.remade(x, Hand::Scope, g, &scope, loc);
        block(stmts, made)
    }

    /// What std function `at` over `C` does with each argument, its
    /// receiver first.
    fn roles(&self, at: StdAt<'_>) -> Vec<Role> {
        let std = &self.cx.env.std;
        // A member over `C` is called as `Io`'s (`std_lib::wide_owner`).
        let sig = match at.owner {
            "Io" => std.listed(std_lib::CALLER, at.name),
            o => std.listed(o, at.name),
        };
        let Some(sig) = sig else {
            return Vec::new();
        };
        let one = |t: &Ty| {
            if hand_of(t).is_some() {
                return Role::Caller;
            }
            match t {
                Ty::Fn(ps, ret) => match ps.first().and_then(|(_, p)| hand_of(p)) {
                    Some(hand) => {
                        let ty = |t: &Ty| super::mono::apply(at.targs, t);
                        let ps = ps.iter().map(|(m, p)| (*m, ty(p))).collect();
                        Role::Body(hand, ps, ty(ret))
                    }
                    None => Role::Plain,
                },
                _ => Role::Plain,
            }
        };
        let recv = sig.receiver.iter().map(|(_, t)| one(t));
        recv.chain(sig.params.iter().map(|p| one(&p.ty))).collect()
    }

    /// The call at `loc` of std function `at` over `x`, whose callee is
    /// `callee`.
    pub(super) fn over_caller(
        &mut self,
        loc: Loc,
        x: &Caller,
        (callee, at): (u32, StdAt<'_>),
        uses: StdUses,
        given: Vec<Given>,
    ) -> Expr {
        let (stmts, args) = self.caller_args(x, &self.roles(at), given, loc);
        let op = self.std_op_at(callee, at);
        block(stmts, uses.expr(op, args, loc, Overflow::None, None))
    }

    /// The arguments of a std call over `x`, in order, and what runs
    /// before it.
    fn caller_args(
        &mut self,
        x: &Caller,
        roles: &[Role],
        given: Vec<Given>,
        loc: Loc,
    ) -> (Vec<Stmt>, Vec<Arg>) {
        let hands = roles.iter().any(|r| matches!(r, Role::Body(..)));
        let (mut stmts, mut args) = (Vec::new(), Vec::new());
        // Every listing that runs a body takes its `C` first.
        let mut opener = 0;
        for (given, role) in given.into_iter().zip(roles) {
            if let (Role::Body(hand, ..), Given::Node(n)) = (role, &given)
                && self.ast().kind(*n) == Some(SyntaxKind::Lambda)
            {
                let handed = Handed {
                    caller: x,
                    opener,
                    hand: *hand,
                };
                args.push(Arg::Value(self.lambda_over(*n, Some(&handed))));
                continue;
            }
            let value = match given {
                Given::Node(n) => self.expr(n),
                Given::Value(e) => e,
            };
            args.push(Arg::Value(match role {
                Role::Plain => value,
                Role::Caller if hands => {
                    opener = self.held_value(value, &x.ty, &mut stmts);
                    field(Expr::Local(opener), SCOPE, loc)
                }
                Role::Caller => field(value, SCOPE, loc),
                Role::Body(hand, ps, ret) => {
                    let handed = Handed {
                        caller: x,
                        opener,
                        hand: *hand,
                    };
                    self.handing(&handed, value, ps, ret, loc)
                }
            }));
        }
        (stmts, args)
    }

    /// The first statement of a body whose first parameter is `first`: the
    /// body takes the scope in its place, and makes the value it is to get.
    /// `around` is the frame the body is written in.
    pub(super) fn take_handed(
        &mut self,
        h: &Handed<'_>,
        around: usize,
        first: &mut Pat,
        loc: Loc,
    ) -> Option<Stmt> {
        let (value, s) = self.handed_value(h, around, loc);
        let pat = std::mem::replace(first, Pat::Bind(s));
        Some(Stmt::Let(pat, value))
    }

    /// The value a body of frame `around` is to get, in the innermost
    /// frame, and the slot of the scope it is made in.
    fn handed_value(&mut self, h: &Handed<'_>, around: usize, loc: Loc) -> (Expr, u32) {
        let opener = self.carry(around, h.opener);
        let s = self.typed_slot(&h.hand.token());
        let scope = match h.hand {
            Hand::Scope => Expr::Local(s),
            Hand::Group => field(Expr::Local(s), "io", loc),
        };
        (self.remade(h.caller, h.hand, opener, &scope, loc), s)
    }

    /// A function that the std function can run, for body `f` of parameters
    /// `ps` and result `ret`: it calls `f`, evaluated once, where the
    /// argument stands. No frame of the program.
    fn handing(
        &mut self,
        h: &Handed<'_>,
        f: Expr,
        ps: &[(TyMode, Ty)],
        ret: &Ty,
        loc: Loc,
    ) -> Expr {
        let mut stmts = Vec::new();
        // A function's name is no value to hold.
        let held = match f {
            Expr::Func(_) => Err(f),
            f => {
                let t = Ty::Fn(ps.to_vec(), Box::new(ret.clone()));
                Ok(self.held_value(f, &t, &mut stmts))
            }
        };
        let around = self.open.len();
        self.open.push(Open::default());
        let callee = match held {
            Ok(s) => Expr::Local(self.carry(around, s)),
            Err(f) => f,
        };
        let (value, s) = self.handed_value(h, around, loc);
        let mut pats = vec![Pat::Bind(s)];
        let mut args = vec![Arg::Value(value)];
        let rest = ps.get(1..).unwrap_or_default();
        for (pat, value) in self.passed_on(rest) {
            pats.push(pat);
            args.push(Arg::Value(value));
        }
        let body = Expr::CallValue {
            callee: Box::new(callee),
            args,
            loc,
            forward: true,
        };
        let first = (TyMode::Read, h.hand.token());
        let ps: Vec<(TyMode, Ty)> = std::iter::once(first).chain(rest.iter().cloned()).collect();
        let made = self.close_lambda(pats, &ps, ret, body, loc);
        block(stmts, made)
    }

    /// A parameter of the innermost frame for each of `ps`, and the value
    /// that passes it on. None is `mut`: no listing over `C` has such a
    /// parameter, nor has a body it hands a `C`, nor `main`.
    fn passed_on(&mut self, ps: &[(TyMode, Ty)]) -> Vec<(Pat, Expr)> {
        let mut out = Vec::with_capacity(ps.len());
        for (mode, t) in ps {
            let root = self.typed_slot(t);
            // A resource is moved out of the parameter, as a `take`
            // argument is.
            let moved = *mode == TyMode::Take && self.cx.env.holds_resource(t) != Tri::No;
            let value = if moved {
                Expr::Move(Place {
                    root,
                    fields: Vec::new(),
                })
            } else {
                Expr::Local(root)
            };
            out.push((Pat::Bind(root), value));
        }
        out
    }

    /// Closes the innermost frame as a lambda of parameters `pats`, of types
    /// `ps`, that runs `body`.
    fn close_lambda(
        &mut self,
        pats: Vec<Pat>,
        ps: &[(TyMode, Ty)],
        ret: &Ty,
        body: Expr,
        loc: Loc,
    ) -> Expr {
        let open = self.open.pop().unwrap_or_default();
        let id = self.cx.lambdas.borrow().len();
        self.lambda_frame(id, &open, ps, ret);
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

    /// Std function `at` over `x`, named at `n` as a value: a function that
    /// calls it, at the site it is itself called from.
    pub(super) fn caller_value(
        &mut self,
        n: u32,
        x: &Caller,
        at: StdAt<'_>,
        uses: StdUses,
    ) -> Expr {
        let Some(sig) = self.cx.env.std.listed(at.owner, at.name).cloned() else {
            return self.unsupported(n, "internal error: a std function with no listing".into());
        };
        let ty = |t: &Ty| super::mono::apply(at.targs, t);
        let ps: Vec<(TyMode, Ty)> = sig.params.iter().map(|p| (p.mode, ty(&p.ty))).collect();
        self.open.push(Open::default());
        let (pats, values): (Vec<Pat>, Vec<Expr>) = self.passed_on(&ps).into_iter().unzip();
        let given = values.into_iter().map(Given::Value).collect();
        let body = self.over_caller(Loc::DYNAMIC, x, (n, at), uses, given);
        self.close_lambda(pats, &ps, &ty(&sig.result), body, self.loc(n))
    }
}

/// The function `agl run` calls for `main`, declaration `f` and function
/// `func`, when it takes a capability type: one of an `Io`, which passes
/// `main` a value whose parts have the limits of their types alone. It is
/// no frame of the program. `None` when `main` takes an `Io`.
pub(in crate::lower) fn main_over_io(cx: &super::Cx<'_>, f: u32, func: FuncId) -> Option<ir::Func> {
    let sig = cx.env.sig(cx.file as usize, f, None);
    let (first, rest) = sig.params.split_first()?;
    let mut b = Body::new(cx);
    let x = b.caller(&first.ty)?;
    let loc = b.loc(f);
    let io = b.typed_slot(&Ty::prelude("Io", Vec::new()));
    let rest: Vec<(TyMode, Ty)> = rest.iter().map(|p| (p.mode, p.ty.clone())).collect();
    let passed = b.passed_on(&rest);
    let parts = x.parts.iter().map(|(_, t)| b.part_of_io(io, t, loc));
    let mut made = parts.collect::<Option<Vec<Expr>>>()?;
    made.push(Expr::Local(io));
    let mut params = vec![ir::Param {
        slot: io,
        mode: Mode::Read,
    }];
    let mut args = vec![Arg::Value(b.record(&x, made))];
    for ((pat, value), (mode, _)) in passed.into_iter().zip(&rest) {
        if let Pat::Bind(slot) = pat {
            let mode = super::valty::ir_mode(*mode);
            params.push(ir::Param { slot, mode });
        }
        args.push(Arg::Value(value));
    }
    Some(ir::Func {
        name: "main.over_io".to_string(),
        loc,
        params,
        slots: b.next,
        body: Expr::CallValue {
            callee: Box::new(Expr::Func(func)),
            args,
            loc,
            forward: true,
        },
        unsupported: None,
        contract: None,
        types: Some(b.frame_types(&sig.result)),
    })
}

impl Body<'_, '_> {
    /// A part of type `t` got from the `Io` in slot `io`, limited by its
    /// type alone.
    fn part_of_io(&self, io: u32, t: &Ty, loc: Loc) -> Option<Expr> {
        let Ty::Named(Def::Prelude(name), _) = t else {
            return None;
        };
        let wide = std_lib::wide_owner(name);
        let (_, accessor, _) = ACCESSORS.iter().find(|(_, _, c)| *c == wide)?;
        let all = field(Expr::Local(io), accessor, loc);
        let Some(call) = std_lib::narrowing_call(wide, name) else {
            return Some(all);
        };
        Some(Expr::Std {
            op: self.std_op(wide, call),
            args: vec![Arg::Value(all)],
            loc,
            ord: None,
            codec: None,
            stream: None,
            overflow: Overflow::None,
            count: None,
        })
    }
}
