//! Lowering one function or constant body (design note 028).

use super::Ids;
use super::codec;
use super::mono::{self, Builtin, Mono, Target};
use crate::items::{Item, ItemKind};
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Dispatch, Env, Facts, ParamId, Prim, RefineOf, Ty};
use agl_ir::{
    self as ir, Arg, BinOp, Expr, FieldKey, FloatTy, FuncId, IntTy, Loc, MAX_DEPTH, Mode, OrdBy,
    Pat, Place, Shape, Stmt, TestOp, TypeInfo, UnOp,
};
use agl_syntax::{Child, Keyword, Punct, SourceFile, Span, SyntaxKind, TokenKind};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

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
}

/// The slots a lambda being lowered reads, and those bound inside it.
#[derive(Default)]
struct Open {
    used: BTreeSet<u32>,
    bound: BTreeSet<u32>,
}

/// The state of one body: its frame's slots.
struct Body<'c, 'a> {
    cx: &'c Cx<'a>,
    /// Binding id to slot.
    slots: HashMap<usize, u32>,
    next: u32,
    /// The receiver's slot in a method.
    self_slot: Option<u32>,
    depth: u32,
    /// A binding the name walk did not record was met: see `lost_binding`.
    lost: bool,
    /// The lambdas open around the node being lowered, innermost last.
    open: Vec<Open>,
    /// The lambdas of this body, whose frame size is known at its end.
    own_lambdas: Vec<usize>,
    /// What each type parameter stands for in this instance.
    map: Vec<(ParamId, Ty)>,
    /// While an `ensures` clause is lowered: the slot `result` reads, and
    /// each `old(e)` met so far with its slot.
    ensures: Option<(u32, Vec<(u32, Expr)>)>,
    /// The slot of the innermost `Err(...)` match arm around the node being
    /// lowered, in this function or lambda body: an `Err(...)` there
    /// continues the matched error's return trace (decision TR-3).
    err_arm: Option<u32>,
}

use mono::not_built;

/// Lowers function or method `f`, as the instance `map` gives its type
/// parameters (empty for one that has none).
pub(super) fn function(cx: &Cx<'_>, f: u32, name: String, map: Vec<(ParamId, Ty)>) -> ir::Func {
    let mut b = Body::new(cx);
    b.map = map;
    let loc = b.loc(f);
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
                s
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
    let body = match cx.ast.node_of(f, SyntaxKind::Block) {
        Some(blk) => b.expr(blk),
        None => Expr::Unsupported {
            what: not_built("a function with no body", "foreign code"),
            loc,
        },
    };
    let contract = b.contract(f, names);
    let unsupported = b.lost.then(lost_binding);
    b.finish_lambdas();
    ir::Func {
        name,
        loc,
        params,
        slots: b.next,
        body,
        unsupported,
        contract,
    }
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

pub(super) fn constant(cx: &Cx<'_>, c: u32, name: String) -> ir::Const {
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
    b.finish_lambdas();
    ir::Const {
        name,
        loc,
        slots: b.next,
        body,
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
            own_lambdas: Vec::new(),
            map: Vec::new(),
            ensures: None,
            err_arm: None,
        }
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

    /// The order std member `owner.name` at callee `callee` sorts and
    /// searches by (design 034, decision DI-2): its key's `Ord` for `Map`
    /// and `sort_by`, its item's for the rest that order; `Ok(None)` for
    /// a member that uses none.
    fn std_ord(&self, callee: u32, owner: &str, name: &str) -> Result<Option<OrdBy>, String> {
        let param = match (owner, name) {
            ("List", "sort_by") | ("Map", "from" | "get" | "has" | "insert" | "remove") => "K",
            ("List", "sort")
            | ("Set", "from" | "has" | "insert" | "remove" | "union" | "intersect" | "minus")
            | ("Seq", "to_set" | "min" | "max") => "T",
            _ => return Ok(None),
        };
        let t = self
            .facts()
            .and_then(|f| f.targs.get(&callee))
            .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == param))
            .map(|(_, t)| self.ty(t));
        let Some(t) = t else {
            return Err(format!("internal error: no type for the order of `{name}`"));
        };
        // An item type the checker left open (`Seq.empty().min()`): no
        // package `cmp` can be meant, and the built-in order fails on a
        // value it does not know rather than guess.
        if mono::undecided(&t) {
            return Ok(Some(OrdBy::Builtin));
        }
        match mono::resolve(self.cx, &Def::Prelude("Ord"), "cmp", &t) {
            Target::Func(f) => Ok(Some(OrdBy::Func(f))),
            Target::Builtin(_) => Ok(Some(OrdBy::Builtin)),
            Target::Union(_) => Err("internal error: an order of an error union".into()),
            Target::Fail(why) => Err(why),
        }
    }

    /// The JSON codec of std member `owner.name` at callee `callee`: its
    /// type argument `T`'s, for `json.encode`, `json.decode` and
    /// `http.json` (design 038); `Ok(None)` for every other member.
    fn std_codec(
        &self,
        callee: u32,
        owner: &str,
        name: &str,
    ) -> Result<Option<ir::CodecId>, String> {
        if !matches!(
            (owner, name),
            ("json", "encode" | "decode") | ("http", "json")
        ) {
            return Ok(None);
        }
        let t = self
            .facts()
            .and_then(|f| f.targs.get(&callee))
            .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == "T"))
            .map(|(_, t)| self.ty(t));
        match t {
            Some(t) if mono::concrete(&t) => {
                let id = codec::codec(self.cx, &t);
                match codec::unbuilt(self.cx, id) {
                    Some(why) => Err(why),
                    None => Ok(Some(id)),
                }
            }
            // A std constructor's type is not settled yet (SL-19).
            Some(t) if mono::undecided(&t) => Err(not_built(
                &format!("`{owner}.{name}` of a type the checker has not settled"),
                "#149",
            )),
            _ => Err(format!("internal error: no type for the codec of `{name}`")),
        }
    }

    /// Runs `target` with `args`, the receiver first.
    fn run(&mut self, target: Target, args: Vec<Arg>, loc: Loc) -> Expr {
        let value = |a: Arg| match a {
            Arg::Value(e) => e,
            Arg::Mut(p) => place_expr(p),
        };
        match target {
            Target::Func(func) => Expr::Call { func, args, loc },
            Target::Fail(what) => Expr::Unsupported { what, loc },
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
                    (Builtin::Arith(op), Some(rhs)) => Expr::Binary {
                        op,
                        lhs: Box::new(lhs),
                        rhs: Box::new(rhs),
                        loc,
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
                            for o in &mut self.open {
                                o.bound.insert(s);
                            }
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
    fn dispatch_call(&mut self, n: u32, callee: u32, d: &Dispatch, args: &[u32]) -> Expr {
        let loc = self.loc(n);
        let self_ty = self.ty(&d.self_ty);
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
    /// parameters are `params`; `None` when it has none (DOC-SPEC 12).
    fn contract(&mut self, f: u32, params: Vec<(String, u32)>) -> Option<Box<ir::Contract>> {
        let clauses: Vec<u32> = self
            .ast()
            .nodes(f)
            .filter(|&c| {
                self.ast().kind(c) == Some(SyntaxKind::Clause) && is_contract(self.ast(), c)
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
    fn ensures_word(&mut self, n: u32) -> Option<Expr> {
        let (result, _) = self.ensures.as_ref()?;
        let result = *result;
        if self.cx.res.is_some_and(|r| r.locals.contains_key(&n)) {
            return None;
        }
        match self.ast().kind(n)? {
            SyntaxKind::NameExpr if self.word(n) == "result" => Some(Expr::Local(result)),
            SyntaxKind::CallExpr => {
                let callee = self.exprs(n).first().copied()?;
                let local = self.cx.res.is_some_and(|r| r.locals.contains_key(&callee));
                if local
                    || self.ast().kind(callee) != Some(SyntaxKind::NameExpr)
                    || self.word(callee) != "old"
                {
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
                // `old` inside `old` reads the entry value too.
                let saved = self.ensures.take();
                let e = self.expr(arg);
                self.ensures = saved;
                let slot = self.fresh();
                if let Some((_, olds)) = self.ensures.as_mut() {
                    olds.push((slot, e));
                }
                Some(Expr::Local(slot))
            }
            _ => None,
        }
    }

    /// The text of the name token of `NameExpr` node `n`.
    fn word(&self, n: u32) -> &str {
        self.ast().lower(n).map_or("", |t| self.ast().text(t))
    }

    /// Gives each lambda of this body the body's frame size.
    fn finish_lambdas(&self) {
        let mut all = self.cx.lambdas.borrow_mut();
        for &i in &self.own_lambdas {
            if let Some(l) = all.get_mut(i) {
                l.slots = self.next;
            }
        }
    }

    /// Records a read of slot `s` in every open lambda.
    fn read_slot(&mut self, s: u32) -> u32 {
        for o in &mut self.open {
            o.used.insert(s);
        }
        s
    }

    /// The slot of local binding `id`, read here.
    fn local(&mut self, id: usize) -> u32 {
        let s = self.slot_of(id);
        self.read_slot(s)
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
        Expr::Unsupported {
            what,
            loc: self.loc(n),
        }
    }

    fn fresh(&mut self) -> u32 {
        let s = self.next;
        self.next += 1;
        s
    }

    fn slot_of(&mut self, id: usize) -> u32 {
        if let Some(&s) = self.slots.get(&id) {
            return s;
        }
        let s = self.fresh();
        self.slots.insert(id, s);
        s
    }

    /// The slot of binding node `n` (a `BindPat`, `VarStmt`, `Param`, …).
    fn binding(&mut self, n: u32) -> u32 {
        let s = match self.cx.res.and_then(|r| r.binds.get(&n)).copied() {
            Some(id) => self.slot_of(id),
            // A binding the walk did not record: the body cannot run.
            None => {
                self.lost = true;
                self.fresh()
            }
        };
        for o in &mut self.open {
            o.bound.insert(s);
        }
        s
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
        self.refined(n, e)
    }

    /// `e`, checked against each refinement its value enters unproved
    /// (decision RC-1), and for a call, each refined `mut` place checked
    /// after the call writes it back (RC-5).
    fn refined(&mut self, n: u32, e: Expr) -> Expr {
        let e = if self.ast().kind(n) == Some(SyntaxKind::CallExpr) {
            self.written_back(n, e)
        } else {
            e
        };
        let Some(levels) = self.facts().and_then(|f| f.refine_in.get(&n)) else {
            return e;
        };
        let checks = self.checks_of(levels);
        if checks.is_empty() {
            return e;
        }
        Expr::Refined {
            value: Box::new(e),
            checks,
            loc: self.loc(n),
        }
    }

    /// The checks of `levels` that are built; a level whose check is not
    /// built is skipped (RC-2).
    fn checks_of(&self, levels: &[(RefineOf, String)]) -> Vec<(String, ir::Refine)> {
        levels
            .iter()
            .filter_map(|(r, name)| Some((name.clone(), self.refine_check(*r)?)))
            .collect()
    }

    /// Call `e` of node `n`, then a check of each `mut` argument or `mut
    /// self` receiver whose place has a refined type: a callee typed with
    /// the base may write any value of the base back (RC-5).
    fn written_back(&mut self, n: u32, e: Expr) -> Expr {
        let Some(facts) = self.facts() else {
            return e;
        };
        if facts.place_refine.is_empty() {
            return e;
        }
        let mut nodes: Vec<u32> = Vec::new();
        if let Some(callee) = self.exprs(n).first().copied()
            && facts.mut_receivers.contains(&callee)
            && let Some(recv) = self.exprs(callee).first().copied()
        {
            nodes.push(recv);
        }
        if let Some(list) = self.ast().node_of(n, SyntaxKind::ArgList) {
            for a in self.ast().nodes(list) {
                if self.ast().has_keyword(a, Keyword::Mut)
                    && let Some(x) = self.exprs(a).first().copied()
                {
                    nodes.push(x);
                }
            }
        }
        let mut stmts = Vec::new();
        for x in nodes {
            let Some(levels) = facts.place_refine.get(&x) else {
                continue;
            };
            let checks = self.checks_of(levels);
            if checks.is_empty() {
                continue;
            }
            let Some(p) = self.place(x) else {
                continue;
            };
            stmts.push(Stmt::Expr(Expr::Refined {
                value: Box::new(place_expr(p)),
                checks,
                loc: self.loc(x),
            }));
        }
        if stmts.is_empty() {
            return e;
        }
        let s = self.fresh();
        for o in &mut self.open {
            o.bound.insert(s);
        }
        stmts.insert(0, Stmt::Let(Pat::Bind(s), e));
        Expr::Block {
            stmts,
            tail: Some(Box::new(Expr::Local(s))),
        }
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
        let r = ir::StdRef {
            owner: owner.to_string(),
            name: name.to_string(),
        };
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
        if self.ast().node_of(n, SyntaxKind::Interp).is_some() {
            return None;
        }
        let mut s = String::new();
        for t in self.ast().tokens(n) {
            let tok = self.ast().token(t)?;
            match tok.kind {
                TokenKind::StrStart(_) | TokenKind::StrEnd => {}
                TokenKind::StrPart => match &tok.value {
                    Some(v) => s.push_str(v),
                    None => s.push_str(self.ast().text(t)),
                },
                _ => return None,
            }
        }
        Some(s)
    }

    fn name(&mut self, n: u32) -> Expr {
        if let Some(e) = self.ensures_word(n) {
            return e;
        }
        if self.ast().has_keyword(n, Keyword::SelfValue) {
            return match self.self_slot {
                Some(s) => Expr::Local(self.read_slot(s)),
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
                ItemKind::Fn => match self.func_of(it, n) {
                    Ok(f) => Expr::Func(f),
                    Err(why) => self.unsupported(n, why),
                },
                _ => self.unsupported(n, "internal error: an item used as a value".into()),
            };
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&n)) {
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
                    1 => Expr::CtorFunc { ty, targs, variant },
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
                };
            }
            if s.method {
                return self.unsupported(n, "internal error: a std method used as a value".into());
            }
            let ord = match self.std_ord(n, s.owner, &s.name) {
                Ok(o) => o,
                Err(why) => return self.unsupported(n, why),
            };
            let codec = match self.std_codec(n, s.owner, &s.name) {
                Ok(c) => c,
                Err(why) => return self.unsupported(n, why),
            };
            // The stream a maker is over is resolved at its call (#201).
            if matches!(
                (s.owner, s.name.as_str()),
                ("Reader", "over" | "sized") | ("Writer", "over")
            ) {
                let what = format!("`{}.{}` as a value", s.owner, s.name);
                return self.unsupported(n, not_built(&what, "#201"));
            }
            return Expr::StdFunc {
                op: self.std_op(s.owner, &s.name),
                ord,
                codec,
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
        // A member of a type the checker leaves open: a std record until
        // #149, a refinement's type path (#263).
        self.unsupported(n, not_built(&format!("`.{m}`"), "#149, #263"))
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
            Ty::Named(Def::Pkg { .. }, _) => {
                let args: Vec<Ty> = self
                    .facts()
                    .and_then(|f| f.targs.get(&n))
                    .map(|ps| ps.iter().map(|(_, t)| self.ty(t)).collect())
                    .unwrap_or_default();
                mono::type_args(self.cx, &args)
            }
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
            },
            Err(e) => e,
        }
    }

    fn call(&mut self, n: u32) -> Expr {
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
        let facts = self.facts();
        if let Some(op) = facts.and_then(|f| f.test_methods.get(&callee)) {
            return self.test_call(n, callee, op, &args);
        }
        if let Some(&to) = facts.and_then(|f| f.conversions.get(&callee)) {
            return self.widen(n, to, &args);
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&callee)) {
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            let value = self.construct(callee, owner, values);
            return self.err_at(value, loc);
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
            return self.std_call(n, callee, s.owner, &s.name.clone(), s.method, &args);
        }
        if let Some(r) = facts.and_then(|f| f.refine_of.get(&callee)).copied() {
            return self.refine_of(n, r, &args);
        }
        // `self(…)` in an impl for a function type (DOC-SPEC 6).
        let self_call = self.ast().kind(callee) == Some(SyntaxKind::NameExpr)
            && self.ast().has_keyword(callee, Keyword::SelfValue);
        if self_call {
            let f = self.expr(callee);
            return self.value_call(f, &args, loc);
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
            // A member of a type the checker leaves open (#149, #263).
            let what = match self.ast().kind(callee) {
                Some(SyntaxKind::FieldExpr) => {
                    not_built(&format!("`.{}`", self.member_name(callee)), "#149, #263")
                }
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
        }
    }

    /// A std call: the receiver first for a method, a `mut self` one as
    /// a place.
    fn std_call(
        &mut self,
        n: u32,
        callee: u32,
        owner: &str,
        name: &str,
        method: bool,
        args: &[u32],
    ) -> Expr {
        let ord = match self.std_ord(callee, owner, name) {
            Ok(o) => o,
            Err(why) => return self.unsupported(n, why),
        };
        let codec = match self.std_codec(callee, owner, name) {
            Ok(c) => c,
            Err(why) => return self.unsupported(n, why),
        };
        let stream = match self.std_stream(callee, owner, name) {
            Ok(s) => s,
            Err(why) => return self.unsupported(n, why),
        };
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
        match self.call_args(args) {
            Ok(a) => out.extend(a),
            Err(e) => return e,
        }
        Expr::Std {
            op: self.std_op(owner, name),
            args: out,
            loc: self.loc(n),
            ord,
            codec,
            stream,
        }
    }

    /// The package stream that `Reader.over`, `Reader.sized` or
    /// `Writer.over` at callee `callee` is made over: the impl's `fill`,
    /// or `drain` and `finish`, for its type argument (design 044).
    /// `Ok(None)` for a std source or sink, which the native knows by
    /// its value, and for every other member.
    fn std_stream(
        &self,
        callee: u32,
        owner: &str,
        name: &str,
    ) -> Result<Option<ir::StreamImpl>, String> {
        let (param, iface) = match (owner, name) {
            ("Reader", "over" | "sized") => ("S", "Source"),
            ("Writer", "over") => ("K", "Sink"),
            _ => return Ok(None),
        };
        let t = self
            .facts()
            .and_then(|f| f.targs.get(&callee))
            .and_then(|ps| ps.iter().find(|(p, _)| &*p.name == param))
            .map(|(_, t)| self.ty(t));
        let Some(t) = t else {
            return Err(format!(
                "internal error: no type for the stream of `{name}`"
            ));
        };
        if matches!(t, Ty::Named(Def::Std(..), _)) {
            return Ok(None);
        }
        let def = Def::Std("stream", iface);
        let func = |member: &str| match mono::resolve(self.cx, &def, member, &t) {
            Target::Func(f) => Ok(f),
            Target::Fail(why) => Err(why),
            Target::Builtin(_) | Target::Union(_) => Err(format!(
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
        let s = self.fresh();
        let mut all = self.cx.lambdas.borrow_mut();
        let id = all.len();
        all.push(ir::Lambda {
            loc: self.loc(n),
            params: vec![Pat::Bind(s)],
            captures: Vec::new(),
            takes: Vec::new(),
            slots: 0,
            body: Expr::RefineOf {
                check,
                value: Box::new(Expr::Local(s)),
            },
        });
        drop(all);
        self.own_lambdas.push(id);
        Expr::Closure(u32::try_from(id).unwrap_or(u32::MAX))
    }

    /// What `.of` of refinement `r` checks, when it is built.
    fn refine_check(&self, r: RefineOf) -> Option<ir::Refine> {
        match r {
            RefineOf::Pkg { unit, decl } => self.cx.ids.refines.get(&(unit, decl)).copied(),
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

    /// A lambda: its parameters and body lower in this body's frame
    /// numbering, and it captures the slots it reads that are bound
    /// outside it (DOC-SPEC 5; decision CL-1).
    fn lambda(&mut self, n: u32) -> Expr {
        let loc = self.loc(n);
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
        // A lambda body starts fresh traces, even inside an `Err` arm.
        let outer = self.err_arm.take();
        let body = match self.ast().node_of(n, SyntaxKind::Block) {
            Some(b) => self.expr(b),
            None => self.unsupported(n, "internal error: a lambda with no body".into()),
        };
        self.err_arm = outer;
        let open = self.open.pop().unwrap_or_default();
        let captures: Vec<u32> = open.used.difference(&open.bound).copied().collect();
        let taken = self
            .facts()
            .and_then(|f| f.lambda_takes.get(&n))
            .cloned()
            .unwrap_or_default();
        let takes = taken
            .into_iter()
            .map(|id| self.slot_of(id))
            .filter(|s| captures.contains(s))
            .collect();
        let mut all = self.cx.lambdas.borrow_mut();
        let id = all.len();
        all.push(ir::Lambda {
            loc,
            params,
            captures,
            takes,
            slots: 0,
            body,
        });
        drop(all);
        self.own_lambdas.push(id);
        Expr::Closure(u32::try_from(id).unwrap_or(u32::MAX))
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
            "forall" => return self.unsupported(n, not_built("`t.forall`", "step 6")),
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
                        self.read_slot(s)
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
            // An operand the checker left untyped (`old(e)` in an `ensures`
            // clause, decision TL-8) takes the built-in operator.
            .filter(|t| !matches!(self.cx.env.root(t), Ty::Prim(_) | Ty::Unit | Ty::Unknown));
        if let (Some((i, m)), Some(t)) = (iface, operand) {
            let target = mono::resolve(self.cx, &Def::Prelude(i), m, &t);
            let args = vec![Arg::Value(self.expr(l)), Arg::Value(self.expr(r))];
            let call = self.run(target, args, loc);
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
        Expr::Binary { op, lhs, rhs, loc }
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
                    Some(place) => Stmt::Assign(place, value),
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
        let range = self.has_punct(n, Punct::DotDot) || self.has_punct(n, Punct::DotDotEq);
        if range {
            let (Some(&lo), Some(&hi), Some(&b)) = (kids.first(), kids.get(1), kids.get(2)) else {
                return Stmt::Expr(self.unsupported(n, "internal error: a `for` range".into()));
            };
            let pat = self.pattern(p);
            let (low, high) = (self.expr(lo), self.expr(hi));
            return Stmt::ForRange {
                pat,
                low,
                high,
                inclusive: self.has_punct(n, Punct::DotDotEq),
                body: self.expr(b),
            };
        }
        let (Some(&it), Some(&b)) = (kids.first(), kids.get(1)) else {
            return Stmt::Expr(self.unsupported(n, "internal error: a `for`".into()));
        };
        let pat = self.pattern(p);
        let items = self.expr(it);
        Stmt::ForEach {
            pat,
            items,
            body: self.expr(b),
        }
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
                        let key = if single {
                            FieldKey::Bare(field)
                        } else {
                            FieldKey::Name(field)
                        };
                        fields.push((key, pat));
                    }
                    _ => {
                        let pat = self.pattern(c);
                        fields.push((FieldKey::Only, pat));
                    }
                }
            }
        }
        Pat::Ctor { name, fields }
    }
}

/// A typed std member the interpreter does not run yet: the I/O std of
/// build step 5 (design 036).
fn io_not_built(owner: &str, name: &str) -> String {
    not_built(&format!("`{owner}.{name}`"), "step 5")
}

fn refine_not_built() -> String {
    not_built(
        "`.of` on a `matching` refinement or one whose bounds are not literals",
        "step 6",
    )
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
        Some(Ty::Prim(p)) => match p.name() {
            "Int8" => IntTy::Int8,
            "Int16" => IntTy::Int16,
            "Int32" => IntTy::Int32,
            "UInt8" => IntTy::UInt8,
            "UInt16" => IntTy::UInt16,
            "UInt32" => IntTy::UInt32,
            "UInt64" => IntTy::UInt64,
            _ => IntTy::Int,
        },
        // A refinement's literal: the prelude ones and those in reach are
        // over `Int`.
        _ => IntTy::Int,
    }
}

fn float_ty(t: Option<&Ty>) -> FloatTy {
    match t {
        Some(Ty::Prim(p)) if p.name() == "Float32" => FloatTy::Float32,
        _ => FloatTy::Float,
    }
}
