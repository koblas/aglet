//! The evaluator: a walk over the IR tree of one function, with an explicit
//! stack of frames (DOC-SPEC 15, "Interpreter"; design note 028).
//!
//! Control that leaves an expression is `Err(Flow)`. Every fault is a
//! [`Failure`] that ends the running test; nothing here panics on a
//! program, however it is written.

use crate::value::{self, Value, data_name, equal, field_index, float_cmp};
use agl_ir::{
    Arg, BinOp, Expr, FieldKey, FloatTy, FuncId, IntTy, Loc, MAX_DEPTH, Mode, Pat, Place, Program,
    Stmt, TestOp, UnOp,
};
use std::cmp::Ordering;
use std::rc::Rc;

/// Calls allowed on the frame stack at once.
const MAX_CALLS: usize = 10_000;

/// Why a test stopped early.
#[derive(Clone, Debug)]
pub(crate) enum Stop {
    /// `t.fail(reason)`.
    Fail(String),
    /// A trap: its kind (DOC-SPEC 9) and what happened.
    Trap(&'static str, String),
    /// A construct the bootstrap interpreter does not run yet.
    Unsupported(String),
}

#[derive(Clone, Debug)]
pub(crate) struct Failure {
    pub(crate) stop: Stop,
    pub(crate) loc: Option<Loc>,
}

pub(crate) enum Flow {
    Return(Value),
    Break,
    Continue,
    Fail(Failure),
}

type Eval<T> = Result<T, Flow>;

/// A failed check: where, and its lines of text.
#[derive(Clone, Debug)]
pub(crate) struct Report {
    pub(crate) loc: Loc,
    pub(crate) lines: Vec<String>,
}

enum ConstState {
    Unset,
    Running,
    Done(Value),
}

pub(crate) struct Interp<'p> {
    prog: &'p Program,
    frames: Vec<Vec<Value>>,
    consts: Vec<ConstState>,
    depth: u32,
    /// The place of the call last made, for a stop at a node with none.
    here: Loc,
    /// The failed checks of the running test.
    pub(crate) reports: Vec<Report>,
}

fn fail<T>(stop: Stop, loc: Loc) -> Eval<T> {
    Err(Flow::Fail(Failure {
        stop,
        loc: Some(loc),
    }))
}

fn trap<T>(kind: &'static str, what: impl Into<String>, loc: Loc) -> Eval<T> {
    fail(Stop::Trap(kind, what.into()), loc)
}

/// A broken lowering invariant: reported as a failure, never a panic.
fn internal<T>(what: &str) -> Eval<T> {
    Err(Flow::Fail(Failure {
        stop: Stop::Unsupported(format!("internal error: {what}")),
        loc: None,
    }))
}

impl<'p> Interp<'p> {
    pub(crate) fn new(prog: &'p Program) -> Self {
        Interp {
            prog,
            frames: Vec::new(),
            consts: prog.consts.iter().map(|_| ConstState::Unset).collect(),
            depth: 0,
            here: Loc::default(),
            reports: Vec::new(),
        }
    }

    pub(crate) fn program(&self) -> &'p Program {
        self.prog
    }

    /// Runs a test function with a fresh stack: its result, or why it
    /// stopped.
    pub(crate) fn run_test(&mut self, func: FuncId) -> Result<Value, Failure> {
        self.frames.clear();
        self.depth = 0;
        self.reports.clear();
        let loc = self
            .prog
            .funcs
            .get(func as usize)
            .map(|f| f.loc)
            .unwrap_or_default();
        match self.call(func, vec![Value::Test], &[], loc) {
            Ok(v) => Ok(v),
            Err(Flow::Fail(f)) => Err(f),
            Err(Flow::Return(v)) => Ok(v),
            Err(Flow::Break | Flow::Continue) => Err(Failure {
                stop: Stop::Unsupported("internal error: `break` outside a loop".into()),
                loc: None,
            }),
        }
    }

    // ---- frames ----

    fn slot(&self, s: u32) -> Eval<Value> {
        match self.frames.last().and_then(|f| f.get(s as usize)) {
            Some(v) => Ok(v.clone()),
            None => internal("a local outside its frame"),
        }
    }

    fn set_slot(&mut self, s: u32, v: Value) -> Eval<()> {
        match self.frames.last_mut().and_then(|f| f.get_mut(s as usize)) {
            Some(slot) => {
                *slot = v;
                Ok(())
            }
            None => internal("a local outside its frame"),
        }
    }

    fn read_place(&self, p: &Place) -> Eval<Value> {
        let mut v = self.slot(p.root)?;
        for name in &p.fields {
            v = self.field(&v, name)?;
        }
        Ok(v)
    }

    fn write_place(&mut self, p: &Place, new: Value) -> Eval<()> {
        let prog = self.prog;
        let Some(root) = self
            .frames
            .last_mut()
            .and_then(|f| f.get_mut(p.root as usize))
        else {
            return internal("a place outside its frame");
        };
        let mut cur = root;
        for name in &p.fields {
            let Value::Data(d) = cur else {
                return internal("a field of a value that has none");
            };
            let Some(i) = field_index(prog, d, name) else {
                return internal("an unknown field");
            };
            let Some(next) = Rc::make_mut(d).fields.get_mut(i) else {
                return internal("an unknown field");
            };
            cur = next;
        }
        *cur = new;
        Ok(())
    }

    fn field(&self, v: &Value, name: &str) -> Eval<Value> {
        let Value::Data(d) = v else {
            return internal("a field of a value that has none");
        };
        match field_index(self.prog, d, name).and_then(|i| d.fields.get(i)) {
            Some(f) => Ok(f.clone()),
            None => internal("an unknown field"),
        }
    }

    // ---- calls ----

    fn call(
        &mut self,
        func: FuncId,
        args: Vec<Value>,
        back: &[(usize, &Place)],
        loc: Loc,
    ) -> Eval<Value> {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return internal("an unknown function");
        };
        if let Some(why) = &f.unsupported {
            return fail(Stop::Unsupported(why.clone()), loc);
        }
        if self.frames.len() >= MAX_CALLS {
            return trap(
                "StackOverflow",
                format!("more than {MAX_CALLS} calls deep"),
                loc,
            );
        }
        let mut frame = vec![Value::Unit; f.slots as usize];
        for (p, a) in f.params.iter().zip(args) {
            if let Some(s) = frame.get_mut(p.slot as usize) {
                *s = a;
            }
        }
        self.frames.push(frame);
        let result = match self.eval(&f.body) {
            Ok(v) | Err(Flow::Return(v)) => Ok(v),
            Err(Flow::Break | Flow::Continue) => internal("`break` outside a loop"),
            Err(e) => Err(e),
        };
        let frame = self.frames.pop().unwrap_or_default();
        let v = result?;
        // Copy-out: each `mut` argument gets the callee's final value.
        for &(i, place) in back {
            let Some(p) = f.params.get(i) else { continue };
            if p.mode != Mode::Mut {
                continue;
            }
            let Some(out) = frame.get(p.slot as usize) else {
                continue;
            };
            self.write_place(place, out.clone())?;
        }
        Ok(v)
    }

    fn constant(&mut self, id: u32) -> Eval<Value> {
        let loc = Loc::default();
        match self.consts.get(id as usize) {
            Some(ConstState::Done(v)) => return Ok(v.clone()),
            Some(ConstState::Running) => {
                let (name, at) = self
                    .prog
                    .consts
                    .get(id as usize)
                    .map_or(("?", loc), |c| (c.name.as_str(), c.loc));
                return fail(
                    Stop::Unsupported(format!("the constant `{name}` needs its own value")),
                    at,
                );
            }
            Some(ConstState::Unset) => {}
            None => return internal("an unknown constant"),
        }
        let Some(c) = self.prog.consts.get(id as usize) else {
            return internal("an unknown constant");
        };
        if let Some(s) = self.consts.get_mut(id as usize) {
            *s = ConstState::Running;
        }
        self.frames.push(vec![Value::Unit; c.slots as usize]);
        let r = match self.eval(&c.body) {
            Ok(v) | Err(Flow::Return(v)) => Ok(v),
            Err(e) => Err(e),
        };
        self.frames.pop();
        let state = match &r {
            Ok(v) => ConstState::Done(v.clone()),
            Err(_) => ConstState::Unset,
        };
        if let Some(s) = self.consts.get_mut(id as usize) {
            *s = state;
        }
        r
    }

    // ---- expressions ----

    pub(crate) fn eval(&mut self, e: &Expr) -> Eval<Value> {
        if self.depth >= MAX_DEPTH {
            // Not `StackOverflow`: DOC-SPEC 9 counts calls, and this counts
            // the interpreter's own nesting (#96).
            return fail(
                Stop::Unsupported(format!(
                    "not built yet in the bootstrap interpreter: evaluation nested more than {MAX_DEPTH} deep (#96)"
                )),
                loc_of(e).unwrap_or(self.here),
            );
        }
        self.depth += 1;
        let r = self.eval_inner(e);
        self.depth -= 1;
        r
    }

    fn eval_inner(&mut self, e: &Expr) -> Eval<Value> {
        match e {
            Expr::Unit => Ok(Value::Unit),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Int(n, ty) => Ok(Value::Int(*n, *ty)),
            Expr::Float(f, ty) => Ok(Value::Float(*f, *ty)),
            Expr::Str(s) => Ok(Value::Str(Rc::from(s.as_str()))),
            Expr::Local(s) => self.slot(*s),
            Expr::Const(id) => self.constant(*id),
            Expr::Call { func, args, loc } => {
                self.here = *loc;
                // Every argument finishes before a `mut` place is read, so a
                // write made by an argument reaches the callee (DOC-SPEC 5).
                let mut values = Vec::with_capacity(args.len());
                let mut back = Vec::new();
                for (i, a) in args.iter().enumerate() {
                    match a {
                        Arg::Value(x) => values.push(self.eval(x)?),
                        Arg::Mut(p) => {
                            values.push(Value::Unit);
                            back.push((i, p));
                        }
                    }
                }
                for &(i, p) in &back {
                    let v = self.read_place(p)?;
                    if let Some(slot) = values.get_mut(i) {
                        *slot = v;
                    }
                }
                self.here = *loc;
                self.call(*func, values, &back, *loc)
            }
            Expr::Construct { ty, variant, args } => {
                let mut fields = Vec::with_capacity(args.len());
                for a in args {
                    fields.push(self.eval(a)?);
                }
                Ok(Value::data(*ty, *variant, fields))
            }
            Expr::Field { base, name, .. } => {
                let v = self.eval(base)?;
                self.field(&v, name)
            }
            Expr::Tuple(items) => Ok(Value::Tuple(Rc::new(self.eval_all(items)?))),
            Expr::List(items) => Ok(Value::List(Rc::new(self.eval_all(items)?))),
            Expr::Unary { op, expr, loc } => {
                let v = self.eval(expr)?;
                unary(*op, v, *loc)
            }
            Expr::Binary { op, lhs, rhs, loc } => {
                let a = self.eval(lhs)?;
                let b = self.eval(rhs)?;
                binary(*op, a, b, *loc)
            }
            Expr::And(a, b) => {
                if self.truth(a)? {
                    Ok(Value::Bool(self.truth(b)?))
                } else {
                    Ok(Value::Bool(false))
                }
            }
            Expr::Or(a, b) => {
                if self.truth(a)? {
                    Ok(Value::Bool(true))
                } else {
                    Ok(Value::Bool(self.truth(b)?))
                }
            }
            Expr::If { cond, then, els } => {
                if self.truth(cond)? {
                    self.eval(then)
                } else if let Some(e) = els {
                    self.eval(e)
                } else {
                    Ok(Value::Unit)
                }
            }
            Expr::Match {
                scrutinee,
                arms,
                loc,
            } => {
                let v = self.eval(scrutinee)?;
                for (p, body) in arms {
                    if self.bind(p, &v)? {
                        return self.eval(body);
                    }
                }
                fail(
                    Stop::Unsupported("internal error: no arm matched".into()),
                    *loc,
                )
            }
            Expr::Block { stmts, tail } => {
                for s in stmts {
                    self.stmt(s)?;
                }
                match tail {
                    Some(t) => self.eval(t),
                    None => Ok(Value::Unit),
                }
            }
            Expr::Return(v) => {
                let v = match v {
                    Some(x) => self.eval(x)?,
                    None => Value::Unit,
                };
                Err(Flow::Return(v))
            }
            Expr::Break => Err(Flow::Break),
            Expr::Continue => Err(Flow::Continue),
            Expr::Try(x) => {
                let v = self.eval(x)?;
                let Value::Data(d) = &v else {
                    return internal("`?` on a value that is no Option or Result");
                };
                let ok = d.ty == self.prog.prelude.result || d.ty == self.prog.prelude.option;
                if !ok {
                    return internal("`?` on a value that is no Option or Result");
                }
                if d.variant == Some(0) {
                    match d.fields.first() {
                        Some(inner) => Ok(inner.clone()),
                        None => internal("a `Some` with no value"),
                    }
                } else {
                    Err(Flow::Return(v.clone()))
                }
            }
            Expr::Todo(loc) => trap("Todo", "reached `todo`", *loc),
            Expr::Test {
                op,
                test,
                args,
                loc,
            } => {
                self.eval(test)?;
                let vals = self.eval_all(args)?;
                self.test_op(*op, &vals, *loc)
            }
            Expr::Unsupported { what, loc } => fail(Stop::Unsupported(what.clone()), *loc),
        }
    }

    fn eval_all(&mut self, items: &[Expr]) -> Eval<Vec<Value>> {
        let mut out = Vec::with_capacity(items.len());
        for x in items {
            out.push(self.eval(x)?);
        }
        Ok(out)
    }

    fn truth(&mut self, e: &Expr) -> Eval<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            _ => internal("a condition that is no Bool"),
        }
    }

    // ---- statements ----

    fn stmt(&mut self, s: &Stmt) -> Eval<()> {
        match s {
            Stmt::Let(p, e) => {
                let v = self.eval(e)?;
                if self.bind(p, &v)? {
                    Ok(())
                } else {
                    internal("a `let` pattern that did not match")
                }
            }
            Stmt::Assign(place, e) => {
                let v = self.eval(e)?;
                self.write_place(place, v)
            }
            Stmt::While { cond, body } => {
                while self.truth(cond)? {
                    if !self.loop_body(body)? {
                        break;
                    }
                }
                Ok(())
            }
            Stmt::WhileSome { pat, value, body } => loop {
                let v = self.eval(value)?;
                let Some(inner) = self.some(&v)? else {
                    return Ok(());
                };
                self.bind(pat, &inner)?;
                if !self.loop_body(body)? {
                    return Ok(());
                }
            },
            Stmt::ForRange {
                pat,
                low,
                high,
                inclusive,
                body,
            } => {
                let (Value::Int(lo, ty), Value::Int(hi, _)) = (self.eval(low)?, self.eval(high)?)
                else {
                    return internal("a range bound that is no integer");
                };
                let mut i = lo;
                while i < hi || (*inclusive && i == hi) {
                    self.bind(pat, &Value::Int(i, ty))?;
                    if !self.loop_body(body)? {
                        break;
                    }
                    i += 1;
                }
                Ok(())
            }
            Stmt::ForEach { pat, items, body } => {
                let list = self.eval(items)?;
                let Value::List(items) = &list else {
                    return fail(
                        Stop::Unsupported(
                            "not built yet in the bootstrap interpreter: `for` over a Set, Map or Seq (#94, #95)".into(),
                        ),
                        loc_of(body).unwrap_or_default(),
                    );
                };
                for item in items.iter() {
                    self.bind(pat, item)?;
                    if !self.loop_body(body)? {
                        break;
                    }
                }
                Ok(())
            }
            Stmt::Guard {
                pat,
                value,
                error,
                els,
            } => {
                let v = self.eval(value)?;
                let Value::Data(d) = &v else {
                    return internal("`guard` on a value that is no Option or Result");
                };
                let inner = d.fields.first().cloned().unwrap_or(Value::Unit);
                if d.variant == Some(0) {
                    self.bind(pat, &inner)?;
                    return Ok(());
                }
                if let Some(slot) = error {
                    self.set_slot(*slot, inner)?;
                }
                self.eval(els)?;
                internal("a `guard` whose `else` fell through")
            }
            Stmt::Assert { cond, message, loc } => {
                if self.truth(cond)? {
                    Ok(())
                } else {
                    trap("Assertion", message.clone(), *loc)
                }
            }
            Stmt::Expr(e) => self.eval(e).map(|_| ()),
        }
    }

    /// Runs a loop body: `false` when it breaks.
    fn loop_body(&mut self, body: &Expr) -> Eval<bool> {
        match self.eval(body) {
            Ok(_) | Err(Flow::Continue) => Ok(true),
            Err(Flow::Break) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// The value inside a `Some`, or `None` for `None`.
    fn some(&self, v: &Value) -> Eval<Option<Value>> {
        match v {
            Value::Data(d) if d.ty == self.prog.prelude.option => Ok(if d.variant == Some(0) {
                d.fields.first().cloned()
            } else {
                None
            }),
            _ => internal("`while let` on a value that is no Option"),
        }
    }

    // ---- patterns ----

    /// Matches `v` against `p`, binding its names: whether it matched.
    fn bind(&mut self, p: &Pat, v: &Value) -> Eval<bool> {
        match p {
            Pat::Wild => Ok(true),
            Pat::Bind(s) => {
                self.set_slot(*s, v.clone())?;
                Ok(true)
            }
            Pat::Int(n) => Ok(matches!(v, Value::Int(m, _) if m == n)),
            Pat::Str(s) => Ok(matches!(v, Value::Str(t) if **t == **s)),
            Pat::Bool(b) => Ok(matches!(v, Value::Bool(c) if c == b)),
            Pat::Unit => Ok(true),
            Pat::Range {
                low,
                high,
                inclusive,
            } => Ok(match v {
                Value::Int(n, _) => n >= low && (n < high || (*inclusive && n == high)),
                _ => false,
            }),
            Pat::Tuple(ps) => {
                let Value::Tuple(vs) = v else {
                    return Ok(false);
                };
                if ps.len() != vs.len() {
                    return Ok(false);
                }
                for (p, x) in ps.iter().zip(vs.iter()) {
                    if !self.bind(p, x)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Pat::Ctor { name, fields } => {
                let Value::Data(d) = v else {
                    return Ok(false);
                };
                if data_name(self.prog, d) != name {
                    return Ok(false);
                }
                for (key, p) in fields {
                    let x = match key {
                        FieldKey::Only => d.fields.first(),
                        FieldKey::Name(n) => {
                            field_index(self.prog, d, n).and_then(|i| d.fields.get(i))
                        }
                        FieldKey::Bare(n) if d.fields.len() != 1 => {
                            field_index(self.prog, d, n).and_then(|i| d.fields.get(i))
                        }
                        FieldKey::Bare(_) => d.fields.first(),
                    };
                    let Some(x) = x.cloned() else {
                        return internal("a pattern field the value lacks");
                    };
                    if !self.bind(p, &x)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            Pat::Unsupported { what, loc } => fail(Stop::Unsupported(what.clone()), *loc),
        }
    }

    // ---- the Test API ----

    fn test_op(&mut self, op: TestOp, args: &[Value], loc: Loc) -> Eval<Value> {
        let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Unit);
        match op {
            TestOp::Equal => {
                let (got, want) = (arg(0), arg(1));
                if !equal(&got, &want) {
                    self.reports.push(Report {
                        loc,
                        lines: vec![
                            "t.equal: the values differ".into(),
                            format!("  got:  {}", value::debug(self.prog, &got)),
                            format!("  want: {}", value::debug(self.prog, &want)),
                        ],
                    });
                }
            }
            TestOp::NotEqual => {
                let (got, unwanted) = (arg(0), arg(1));
                if equal(&got, &unwanted) {
                    self.reports.push(Report {
                        loc,
                        lines: vec![
                            "t.not_equal: the values are equal".into(),
                            format!("  got:  {}", value::debug(self.prog, &got)),
                        ],
                    });
                }
            }
            TestOp::Check => {
                if !matches!(arg(0), Value::Bool(true)) {
                    let reason = match &arg(1) {
                        Value::Str(s) => s.to_string(),
                        _ => String::new(),
                    };
                    self.reports.push(Report {
                        loc,
                        lines: vec![format!("t.check: {reason}")],
                    });
                }
            }
            TestOp::Fail => {
                let reason = match &arg(0) {
                    Value::Str(s) => s.to_string(),
                    _ => String::new(),
                };
                return fail(Stop::Fail(reason), loc);
            }
        }
        Ok(Value::Unit)
    }
}

fn loc_of(e: &Expr) -> Option<Loc> {
    match e {
        Expr::Call { loc, .. }
        | Expr::Field { loc, .. }
        | Expr::Unary { loc, .. }
        | Expr::Binary { loc, .. }
        | Expr::Match { loc, .. }
        | Expr::Test { loc, .. }
        | Expr::Unsupported { loc, .. }
        | Expr::Todo(loc) => Some(*loc),
        _ => None,
    }
}

// ---- operators ----

/// An integer result, trapped with `Overflow` outside its type's range.
fn int(n: Option<i128>, ty: IntTy, loc: Loc) -> Eval<Value> {
    let (lo, hi) = ty.range();
    match n {
        Some(n) if lo <= n && n <= hi => Ok(Value::Int(n, ty)),
        _ => trap(
            "Overflow",
            format!("the result does not fit `{}`", ty.name()),
            loc,
        ),
    }
}

/// A float result, rounded to binary32 for `Float32`.
fn float(f: f64, ty: FloatTy) -> Value {
    #[allow(clippy::cast_possible_truncation)]
    let f = match ty {
        FloatTy::Float32 => f64::from(f as f32),
        FloatTy::Float => f,
    };
    Value::Float(f, ty)
}

fn unary(op: UnOp, v: Value, loc: Loc) -> Eval<Value> {
    match (op, v) {
        (UnOp::Neg, Value::Int(n, ty)) => int(n.checked_neg(), ty, loc),
        (UnOp::Neg, Value::Float(f, ty)) => Ok(float(-f, ty)),
        (UnOp::Not, Value::Bool(b)) => Ok(Value::Bool(!b)),
        _ => internal("an operator on a value of the wrong type"),
    }
}

fn binary(op: BinOp, a: Value, b: Value, loc: Loc) -> Eval<Value> {
    match op {
        BinOp::Eq => return Ok(Value::Bool(equal(&a, &b))),
        BinOp::Ne => return Ok(Value::Bool(!equal(&a, &b))),
        BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge => {
            let ord = match (&a, &b) {
                (Value::Int(x, _), Value::Int(y, _)) => x.cmp(y),
                (Value::Float(x, _), Value::Float(y, _)) => float_cmp(*x, *y),
                (Value::Str(x), Value::Str(y)) => x.cmp(y),
                _ => {
                    return fail(
                        Stop::Unsupported(
                            "not built yet in the bootstrap interpreter: comparing values through `Ord` (#95)".into(),
                        ),
                        loc,
                    );
                }
            };
            let r = match op {
                BinOp::Lt => ord == Ordering::Less,
                BinOp::Le => ord != Ordering::Greater,
                BinOp::Gt => ord == Ordering::Greater,
                _ => ord != Ordering::Less,
            };
            return Ok(Value::Bool(r));
        }
        _ => {}
    }
    match (a, b) {
        (Value::Int(x, ty), Value::Int(y, _)) => {
            let r = match op {
                BinOp::Add => x.checked_add(y),
                BinOp::Sub => x.checked_sub(y),
                BinOp::Mul => x.checked_mul(y),
                // E0710 should have rejected the program (DOC-SPEC 9: a
                // zero divisor is no trap); it is not built yet (IN-7).
                BinOp::Div | BinOp::Rem if y == 0 => {
                    return fail(
                        Stop::Unsupported(
                            "not built yet in the bootstrap compiler: E0710, a divisor that may be zero (#103)".into(),
                        ),
                        loc,
                    );
                }
                BinOp::Div => x.checked_div(y),
                BinOp::Rem => x.checked_rem(y),
                _ => None,
            };
            int(r, ty, loc)
        }
        (Value::Float(x, ty), Value::Float(y, _)) => {
            let r = match op {
                BinOp::Add => x + y,
                BinOp::Sub => x - y,
                BinOp::Mul => x * y,
                BinOp::Div => x / y,
                _ => x % y,
            };
            Ok(float(r, ty))
        }
        (Value::Data(_), Value::Data(_)) => fail(
            Stop::Unsupported(
                "not built yet in the bootstrap interpreter: arithmetic through `Add`, `Sub` or `Mul` (#95)".into(),
            ),
            loc,
        ),
        _ => internal("an operator on values of the wrong type"),
    }
}
