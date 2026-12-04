//! Lowering one function or constant body (design note 028).

use super::Ids;
use crate::items::ItemKind;
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Facts, Ty};
use agl_ir::{
    self as ir, Arg, BinOp, Expr, FieldKey, FloatTy, IntTy, Loc, MAX_DEPTH, Mode, Pat, Place,
    Shape, Stmt, TestOp, TypeInfo, UnOp,
};
use agl_syntax::{Keyword, Punct, SourceFile, Span, SyntaxKind, TokenKind};
use std::collections::HashMap;

/// What every body of one file reads.
pub(super) struct Cx<'a> {
    pub(super) ast: Ast<'a>,
    pub(super) file: u32,
    pub(super) source: &'a SourceFile,
    pub(super) res: Option<&'a Resolved>,
    pub(super) facts: Option<&'a Facts>,
    pub(super) ids: &'a Ids,
    pub(super) prog_types: &'a [TypeInfo],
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
}

fn not_built(what: &str, issue: &str) -> String {
    format!("not built yet in the bootstrap interpreter: {what} ({issue})")
}

pub(super) fn function(cx: &Cx<'_>, f: u32, name: String) -> ir::Func {
    let mut b = Body::new(cx);
    let loc = b.loc(f);
    let mut params = Vec::new();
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
        }
    }
    let body = match cx.ast.node_of(f, SyntaxKind::Block) {
        Some(blk) => b.expr(blk),
        None => Expr::Unsupported {
            what: not_built("a function with no body", "foreign code"),
            loc,
        },
    };
    let unsupported = cx
        .ast
        .nodes(f)
        .any(|c| cx.ast.kind(c) == Some(SyntaxKind::Clause) && is_contract(&cx.ast, c))
        .then(|| not_built("contract checks (`requires`, `ensures`)", "step 6"))
        .or_else(|| b.lost.then(lost_binding));
    ir::Func {
        name,
        loc,
        params,
        slots: b.next,
        body,
        unsupported,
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

pub(super) fn constant(cx: &Cx<'_>, c: u32, name: String) -> ir::Const {
    let mut b = Body::new(cx);
    let loc = b.loc(c);
    let value = cx
        .ast
        .nodes(c)
        .filter(|&n| !cx.ast.kind(n).is_some_and(SyntaxKind::is_type))
        .last();
    let body = match value {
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
        match self.cx.res.and_then(|r| r.binds.get(&n)).copied() {
            Some(id) => self.slot_of(id),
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
            SyntaxKind::Block => self.block(n),
            SyntaxKind::ReturnStmt => {
                let v = self.exprs(n).first().map(|&e| Box::new(self.expr(e)));
                Expr::Return(v)
            }
            SyntaxKind::BreakStmt => Expr::Break,
            SyntaxKind::ContinueStmt => Expr::Continue,
            SyntaxKind::TryExpr => match self.exprs(n).first() {
                Some(&e) => Expr::Try(Box::new(self.expr(e))),
                None => self.unsupported(n, "internal error: `?` with no operand".into()),
            },
            SyntaxKind::Lambda => self.unsupported(n, not_built("a closure", "#95")),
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

    /// A plain string literal; an `f` literal is #94's.
    fn string(&mut self, n: u32) -> Expr {
        match self.plain_text(n) {
            Some(s) => Expr::Str(s),
            None => self.unsupported(n, not_built("an `f` literal", "#94")),
        }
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
        if self.ast().has_keyword(n, Keyword::SelfValue) {
            return match self.self_slot {
                Some(s) => Expr::Local(s),
                None => self.unsupported(n, "internal error: `self` outside a method".into()),
            };
        }
        if let Some(id) = self.cx.res.and_then(|r| r.locals.get(&n)).copied() {
            return Expr::Local(self.slot_of(id));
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
                _ => self.unsupported(n, not_built("a function used as a value", "#95")),
            };
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&n)) {
            return self.construct(n, owner, Vec::new());
        }
        self.unsupported(n, not_built("this name", "#94"))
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
        let m = self.member_name(n);
        if facts.is_some_and(|f| f.test_methods.contains_key(&n)) {
            let issue = if m == "io" { "step 5" } else { "#94" };
            return self.unsupported(n, not_built(&format!("`t.{m}`"), issue));
        }
        self.unsupported(n, not_built(&format!("`.{m}`"), "#94"))
    }

    fn member_name(&self, n: u32) -> String {
        self.ast()
            .tokens(n)
            .last()
            .map(|t| self.ast().text(t).to_string())
            .unwrap_or_default()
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
            _ => None,
        };
        let Some(ty) = ty else {
            return self.unsupported(n, not_built(&format!("the constructor `{name}`"), "#94"));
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
        Expr::Construct { ty, variant, args }
    }

    fn call(&mut self, n: u32) -> Expr {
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
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&callee)) {
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            return self.construct(callee, owner, values);
        }
        let Some(it) = facts.and_then(|f| f.items.get(&callee)).copied() else {
            let what = match self.ast().kind(callee) {
                Some(SyntaxKind::FieldExpr) => format!("`.{}`", self.member_name(callee)),
                _ => "a call through a function value".into(),
            };
            // A method found through an interface or bound is dispatch
            // (#95); one with no recorded item is a std method (#94).
            let dispatch = facts.is_some_and(|f| f.receivers.contains(&callee));
            let issue = if what.starts_with('`') && !dispatch {
                "#94"
            } else {
                "#95"
            };
            return self.unsupported(callee, not_built(&what, issue));
        };
        let Some(&func) = self.cx.ids.funcs.get(&(it.unit, it.node)) else {
            return self.unsupported(
                callee,
                not_built("a call of a foreign function", "foreign code"),
            );
        };
        let mut out = Vec::new();
        if facts.is_some_and(|f| f.receivers.contains(&callee)) {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            let mut_self = facts.is_some_and(|f| f.mut_receivers.contains(&callee));
            out.push(if mut_self {
                match self.place(recv) {
                    Some(p) => Arg::Mut(p),
                    None => {
                        return self.unsupported(
                            recv,
                            "internal error: a `mut self` receiver that is no place".into(),
                        );
                    }
                }
            } else {
                Arg::Value(self.expr(recv))
            });
        }
        for a in args {
            if self.ast().has_keyword(a, Keyword::Mut) {
                let Some(e) = self.exprs(a).first().copied() else {
                    continue;
                };
                match self.place(e) {
                    Some(p) => out.push(Arg::Mut(p)),
                    None => {
                        return self.unsupported(
                            e,
                            "internal error: a `mut` argument that is no place".into(),
                        );
                    }
                }
            } else {
                out.push(Arg::Value(self.arg_value(a)));
            }
        }
        Expr::Call {
            func,
            args: out,
            loc,
        }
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
                        self.self_slot?
                    } else {
                        let id = self.cx.res?.locals.get(&cur).copied()?;
                        self.slot_of(id)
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
        let lhs = Box::new(self.expr(l));
        let rhs = Box::new(self.expr(r));
        Expr::Binary {
            op,
            lhs,
            rhs,
            loc: self.loc(n),
        }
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
            let body = self.expr(b);
            arms.push((pat, body));
        }
        Expr::Match {
            scrutinee,
            arms,
            loc: self.loc(n),
        }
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
            SyntaxKind::GuardStmt => self.guard(n),
            SyntaxKind::AssertStmt => {
                let cond = self.exprs(n).first().copied();
                let msg = self
                    .ast()
                    .node_of(n, SyntaxKind::StringLit)
                    .and_then(|s| self.plain_text(s));
                match (cond, msg) {
                    (Some(c), Some(message)) => Stmt::Assert {
                        cond: self.expr(c),
                        message,
                        loc: self.loc(n),
                    },
                    (Some(_), None) => Stmt::Expr(
                        self.unsupported(n, not_built("an `assert` with an `f` literal", "#94")),
                    ),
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
        Stmt::Guard {
            pat,
            value,
            error,
            els: self.expr(b),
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
            SyntaxKind::IsPat => Pat::Unsupported {
                what: not_built("an `is` pattern", "#95"),
                loc,
            },
            _ => Pat::Unsupported {
                what: format!(
                    "internal error: no lowering for the pattern {}",
                    kind.name()
                ),
                loc,
            },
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
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt
            | SyntaxKind::GuardStmt
            | SyntaxKind::ReturnStmt
            | SyntaxKind::BreakStmt
            | SyntaxKind::ContinueStmt
            | SyntaxKind::AssertStmt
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

fn parse_int(text: &str) -> Option<i128> {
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
