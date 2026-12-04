//! Lowering one function or constant body (design note 028).

use super::Ids;
use crate::items::ItemKind;
use crate::scope::Resolved;
use crate::syntax::Ast;
use crate::types::{Def, Facts, RefineOf, ShowFact, Ty};
use agl_ir::{
    self as ir, Arg, BinOp, Expr, FieldKey, FloatTy, IntTy, Loc, MAX_DEPTH, Mode, Pat, Place,
    Shape, Stmt, TestOp, TypeInfo, UnOp,
};
use agl_syntax::{Child, Keyword, Punct, SourceFile, Span, SyntaxKind, TokenKind};
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

/// The issues that own what this slice leaves out (design note 032).
const DISPATCH: &str = "#127";
const MUT_THROUGH_VALUE: &str = "#130";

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
    b.finish_lambdas();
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
        }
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
    fn show(&mut self, e: u32) -> Expr {
        let fact = self.facts().and_then(|f| f.shows.get(&e)).cloned();
        match fact {
            Some(ShowFact::Builtin) => Expr::Show(Box::new(self.expr(e))),
            Some(ShowFact::Item(it)) => match self.cx.ids.funcs.get(&(it.unit, it.node)) {
                Some(&func) => Expr::Call {
                    func,
                    args: vec![Arg::Value(self.expr(e))],
                    loc: self.loc(e),
                },
                None => self.unsupported(e, not_built("a foreign `show`", "foreign code")),
            },
            Some(ShowFact::Other(name)) => {
                let head = name.split('<').next().unwrap_or_default();
                let issue = match head {
                    "Option" | "Result" | "Seq" => "#121",
                    // A type the checker could not settle (TY-2).
                    "_" => "#49",
                    "Trap" => "#96",
                    "Cancelled" => "step 5",
                    _ => DISPATCH,
                };
                self.unsupported(e, not_built(&format!("`Show` of `{name}`"), issue))
            }
            None => self.unsupported(e, "internal error: a placeholder with no type".into()),
        }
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
                ItemKind::Fn => match self.cx.ids.funcs.get(&(it.unit, it.node)) {
                    Some(&f) => Expr::Func(f),
                    None => self.unsupported(
                        n,
                        not_built("a foreign function as a value", "foreign code"),
                    ),
                },
                _ => self.unsupported(n, "internal error: an item used as a value".into()),
            };
        }
        if let Some(owner) = facts.and_then(|f| f.ctors.get(&n)) {
            return match self.construct(n, owner, Vec::new()) {
                Expr::Construct { ty, variant, .. } => match self.field_count(ty, variant) {
                    0 => Expr::Construct {
                        ty,
                        variant,
                        args: Vec::new(),
                    },
                    1 => Expr::CtorFunc { ty, variant },
                    // Positional arguments would bind fields the spec says
                    // are labeled (DOC-SPEC 4; ruling #131, decision CL-4).
                    _ => self.unsupported(
                        n,
                        not_built("a constructor of two or more fields as a value", "#131"),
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
        if let Some(s) = facts.and_then(|f| f.std.get(&n)) {
            if s.constant {
                return Expr::Std {
                    op: self.std_op(s.owner, &s.name),
                    args: Vec::new(),
                    loc: self.loc(n),
                };
            }
            if s.method {
                return self.unsupported(n, "internal error: a std method used as a value".into());
            }
            return Expr::StdFunc(self.std_op(s.owner, &s.name));
        }
        let m = self.member_name(n);
        if facts.is_some_and(|f| f.test_methods.contains_key(&n)) {
            let issue = if m == "io" { "step 5" } else { "step 6" };
            return self.unsupported(n, not_built(&format!("`t.{m}`"), issue));
        }
        // What the std listing does not model: associated constants
        // (#98) and members the checker leaves open (#100).
        let issue = if m == "min_value" || m == "max_value" {
            "#98"
        } else {
            "#100"
        };
        self.unsupported(n, not_built(&format!("`.{m}`"), issue))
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
            return self.unsupported(n, format!("internal error: the constructor `{name}`"));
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

    /// Not built: a `mut` argument in call `n` through a function value
    /// (decision CL-3).
    fn mut_through_value(&mut self, n: u32, args: &[u32]) -> Option<Expr> {
        args.iter()
            .any(|&a| self.ast().has_keyword(a, Keyword::Mut))
            .then(|| {
                self.unsupported(
                    n,
                    not_built(
                        "a `mut` argument through a function value",
                        MUT_THROUGH_VALUE,
                    ),
                )
            })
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
        if let Some(s) = facts.and_then(|f| f.std.get(&callee)) {
            return self.std_call(n, callee, s.owner, &s.name.clone(), s.method, &args);
        }
        if let Some(r) = facts.and_then(|f| f.refine_of.get(&callee)).copied() {
            return self.refine_of(n, r, &args);
        }
        if let Some(id) = self.cx.res.and_then(|r| r.locals.get(&callee)).copied() {
            if let Some(e) = self.mut_through_value(n, &args) {
                return e;
            }
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            return Expr::CallValue {
                callee: Box::new(Expr::Local(self.local(id))),
                args: values,
                loc,
            };
        }
        // Any other callee that is no name or member (a call's result, a
        // lambda, an index) is a function value.
        if !matches!(
            self.ast().kind(callee),
            Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
        ) {
            if let Some(e) = self.mut_through_value(n, &args) {
                return e;
            }
            let f = self.expr(callee);
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            return Expr::CallValue {
                callee: Box::new(f),
                args: values,
                loc,
            };
        }
        let Some(it) = facts.and_then(|f| f.items.get(&callee)).copied() else {
            let what = match self.ast().kind(callee) {
                Some(SyntaxKind::FieldExpr) => format!("`.{}`", self.member_name(callee)),
                _ => "a call through a function value".into(),
            };
            // A method found through an interface or bound, or one of the
            // compiler-provided interfaces (`cmp`, `show`, …), is dispatch
            // (#127); any other is a member the std listing leaves open
            // (#100).
            let dispatch = facts.is_some_and(|f| f.receivers.contains(&callee))
                || ["cmp", "show", "eq", "hash"].contains(&self.member_name(callee).as_str());
            let issue = if what.starts_with('`') && !dispatch {
                "#100"
            } else {
                DISPATCH
            };
            return self.unsupported(callee, not_built(&what, issue));
        };
        if it.kind == ItemKind::Const {
            // A constant of function type is called as a function value.
            if let Some(e) = self.mut_through_value(n, &args) {
                return e;
            }
            let f = self.expr(callee);
            let values = args.iter().map(|&a| self.arg_value(a)).collect();
            return Expr::CallValue {
                callee: Box::new(f),
                args: values,
                loc,
            };
        }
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
        let mut out = Vec::new();
        if method {
            let Some(recv) = self.exprs(callee).first().copied() else {
                return self.unsupported(n, "internal error: a method with no receiver".into());
            };
            let mut_self = self
                .facts()
                .is_some_and(|f| f.mut_receivers.contains(&callee));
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
        for &a in args {
            out.push(Arg::Value(self.arg_value(a)));
        }
        Expr::Std {
            op: self.std_op(owner, name),
            args: out,
            loc: self.loc(n),
        }
    }

    /// `R.of(value)` for refinement `r`.
    fn refine_of(&mut self, n: u32, r: RefineOf, args: &[u32]) -> Expr {
        let check = match r {
            RefineOf::Pkg { unit, decl } => self.cx.ids.refines.get(&(unit, decl)).copied(),
            RefineOf::Prelude(name) => match name {
                "Natural" => Some(ir::Refine::Int {
                    low: Some(0),
                    high: None,
                }),
                "Positive" => Some(ir::Refine::Int {
                    low: Some(1),
                    high: None,
                }),
                "Byte" => Some(ir::Refine::Int {
                    low: Some(0),
                    high: Some(255),
                }),
                _ => None,
            },
        };
        let Some(check) = check else {
            return self.unsupported(
                n,
                not_built(
                    "`.of` on a `matching` refinement or one whose bounds are not literals",
                    "step 6",
                ),
            );
        };
        let Some(&a) = args.first() else {
            return self.unsupported(n, "internal error: `.of` with no value".into());
        };
        Expr::RefineOf {
            check,
            value: Box::new(self.arg_value(a)),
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
        let mut mut_param = false;
        if let Some(list) = self.ast().node_of(n, SyntaxKind::LamParamList) {
            for p in self.ast().nodes(list).collect::<Vec<_>>() {
                if self.ast().has_keyword(p, Keyword::Mut) {
                    mut_param = true;
                }
                let pat = match self.ast().node_of(p, SyntaxKind::TuplePat) {
                    Some(tp) => self.pattern(tp),
                    None => Pat::Bind(self.binding(p)),
                };
                params.push(pat);
            }
        }
        let body = match self.ast().node_of(n, SyntaxKind::Block) {
            Some(b) => self.expr(b),
            None => self.unsupported(n, "internal error: a lambda with no body".into()),
        };
        let open = self.open.pop().unwrap_or_default();
        if mut_param {
            return self.unsupported(
                n,
                not_built("a lambda with a `mut` parameter", MUT_THROUGH_VALUE),
            );
        }
        let captures = open.used.difference(&open.bound).copied().collect();
        let mut all = self.cx.lambdas.borrow_mut();
        let id = all.len();
        all.push(ir::Lambda {
            loc,
            params,
            captures,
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
                what: not_built("an `is` pattern", DISPATCH),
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
