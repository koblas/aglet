//! `agl query overflow <fn>` (DOC-SPEC 4, "Overflow", and 14; design
//! 437): the integer operations of a function that keep their range check.

pub mod copies;

use crate::{Arg, BinOp, Expr, Func, Loc, Overflow, Program, Stmt, UnOp};
use std::collections::{BTreeSet, HashSet};

/// Why a query names no one function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueryError {
    /// No lowered function has the name: an uninstantiated generic
    /// function has no lowered body.
    NoFunction,
    /// Functions from more than one declaration have it: their names.
    Ambiguous(Vec<String>),
}

/// One operation that keeps its overflow check.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    /// The file, relative to the package root.
    pub path: String,
    pub line: u32,
    pub col: u32,
    /// `+ - * /`, `neg`, or the std member's name (QY-1).
    pub op: String,
}

impl std::fmt::Display for Site {
    /// `path:line:col op` (QY-1).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}:{} {}", self.path, self.line, self.col, self.op)
    }
}

/// Each operation of function `name` that keeps its check, sorted by
/// position (QY-1). `name` is a qualified name or a suffix of one at a
/// `.`, type arguments ignored (QY-2). The instances of one generic
/// declaration are united. The walk covers the body, the contract and
/// every closure the body makes.
pub fn overflow_checks(prog: &Program, name: &str) -> Result<Vec<Site>, QueryError> {
    // A function with no source position was not lowered from a
    // declaration: the slot of a generic one, whose instances are lowered
    // instead, or one lowering builds.
    let matched: Vec<&Func> = prog
        .funcs
        .iter()
        .filter(|f| f.loc.line != 0 && names(&without_type_args(&f.name), name))
        .collect();
    let decls: BTreeSet<(u32, u32, u32)> = matched
        .iter()
        .map(|f| (f.loc.file, f.loc.line, f.loc.col))
        .collect();
    match decls.len() {
        0 => return Err(QueryError::NoFunction),
        1 => {}
        _ => {
            let shown: BTreeSet<String> =
                matched.iter().map(|f| without_type_args(&f.name)).collect();
            return Err(QueryError::Ambiguous(shown.into_iter().collect()));
        }
    }
    let mut sites: BTreeSet<Site> = BTreeSet::new();
    let mut walk = Walk {
        prog,
        stack: Vec::new(),
        seen: HashSet::new(),
    };
    for f in matched {
        walk.stack.push(&f.body);
        if let Some(c) = &f.contract {
            walk.stack
                .extend(c.requires.iter().chain(&c.ensures).map(|cl| &cl.cond));
            walk.stack.extend(c.olds.iter().map(|(_, e)| e));
        }
        while let Some(e) = walk.stack.pop() {
            if let Some((loc, op)) = walk.visit(e) {
                let path = prog
                    .files
                    .get(loc.file as usize)
                    .cloned()
                    .unwrap_or_default();
                sites.insert(Site {
                    path,
                    line: loc.line,
                    col: loc.col,
                    op,
                });
            }
        }
    }
    Ok(sites.into_iter().collect())
}

/// Whether qualified name `full` is `want` or ends with `.` + `want`.
fn names(full: &str, want: &str) -> bool {
    full == want
        || full
            .strip_suffix(want)
            .is_some_and(|head| head.ends_with('.'))
}

/// `name` with each `<…>` of type arguments removed: `app.twice<Int>` is
/// `app.twice`.
fn without_type_args(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut depth = 0usize;
    for c in name.chars() {
        match c {
            '<' => depth += 1,
            '>' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out
}

/// The walk over one function's expressions, with an explicit stack: an
/// operator chain nests as deep as the source does.
struct Walk<'p> {
    prog: &'p Program,
    stack: Vec<&'p Expr>,
    /// The lambdas already pushed.
    seen: HashSet<u32>,
}

impl<'p> Walk<'p> {
    /// Pushes `e`'s children; returns its position and operator when it is
    /// an operation that keeps its check.
    fn visit(&mut self, e: &'p Expr) -> Option<(Loc, String)> {
        let mut site = None;
        match e {
            Expr::Unit
            | Expr::Bool(_)
            | Expr::Char(_)
            | Expr::Int(..)
            | Expr::Float(..)
            | Expr::Str(_)
            | Expr::Local(_)
            | Expr::Move(_)
            | Expr::Const(_)
            | Expr::Func(_)
            | Expr::CtorFunc { .. }
            | Expr::Break(_)
            | Expr::Continue(_)
            | Expr::Todo(_)
            | Expr::Foreign { .. }
            | Expr::Trap { .. }
            | Expr::Unsupported { .. } => {}
            Expr::Call { args, .. } => self.args(args),
            // A member used as a value is listed where it is named (QY-3).
            Expr::StdFunc {
                op, loc, overflow, ..
            } => {
                if *overflow == Overflow::Checked {
                    let name = self.prog.std.get(*op as usize).map(|r| r.name.clone());
                    site = Some((*loc, name.unwrap_or_default()));
                }
            }
            Expr::Std {
                op,
                args,
                loc,
                overflow,
                ..
            } => {
                self.args(args);
                if *overflow == Overflow::Checked {
                    let name = self.prog.std.get(*op as usize).map(|r| r.name.clone());
                    site = Some((*loc, name.unwrap_or_default()));
                }
            }
            Expr::Closure(id) => {
                if self.seen.insert(*id)
                    && let Some(l) = self.prog.lambdas.get(*id as usize)
                {
                    self.stack.push(&l.body);
                }
            }
            Expr::CallValue { callee, args, .. } => {
                self.stack.push(callee);
                self.args(args);
            }
            Expr::Format(xs) | Expr::Tuple(xs) | Expr::List(xs) => self.stack.extend(xs),
            Expr::Construct { args, .. } => self.stack.extend(args),
            Expr::Update { fields, base, .. } => {
                self.stack.extend(fields.iter().map(|(_, x)| x));
                self.stack.push(base);
            }
            Expr::Show(x)
            | Expr::Widen { value: x, .. }
            | Expr::RefineOf { value: x, .. }
            | Expr::OrdTest { ord: x, .. }
            | Expr::Field { base: x, .. }
            | Expr::Try { value: x, .. }
            | Expr::ErrAt { value: x, .. } => self.stack.push(x),
            Expr::Return(x) => self.stack.extend(x.as_deref()),
            Expr::Cmp { lhs, rhs, .. } | Expr::And(lhs, rhs) | Expr::Or(lhs, rhs) => {
                self.stack.push(lhs);
                self.stack.push(rhs);
            }
            Expr::Unary {
                op,
                expr,
                loc,
                overflow,
            } => {
                self.stack.push(expr);
                if *overflow == Overflow::Checked && *op == UnOp::Neg {
                    site = Some((*loc, "neg".to_string()));
                }
            }
            Expr::Binary {
                op,
                lhs,
                rhs,
                op_at,
                overflow,
                ..
            } => {
                self.stack.push(lhs);
                self.stack.push(rhs);
                let sym = match op {
                    BinOp::Add => Some("+"),
                    BinOp::Sub => Some("-"),
                    BinOp::Mul => Some("*"),
                    BinOp::Div => Some("/"),
                    _ => None,
                };
                if let (Overflow::Checked, Some(sym)) = (overflow, sym) {
                    site = Some((*op_at, sym.to_string()));
                }
            }
            Expr::If { cond, then, els } => {
                self.stack.push(cond);
                self.stack.push(then);
                self.stack.extend(els.as_deref());
            }
            Expr::Match {
                scrutinee, arms, ..
            } => {
                self.stack.push(scrutinee);
                self.stack.extend(arms.iter().map(|(_, e)| e));
            }
            Expr::Block { stmts, tail } => {
                for s in stmts {
                    self.stmt(s);
                }
                self.stack.extend(tail.as_deref());
            }
            Expr::Test { test, args, .. } => {
                self.stack.push(test);
                self.stack.extend(args);
            }
            Expr::Select { arms, els, .. } => {
                for a in arms {
                    self.stack.extend(a.guard.as_ref());
                    self.stack.push(&a.chan);
                    self.stack.push(&a.io);
                    self.stack.extend(a.message.as_ref());
                    self.stack.push(&a.body);
                }
                self.stack.extend(els.as_deref());
            }
        }
        site
    }

    fn args(&mut self, args: &'p [Arg]) {
        self.stack.extend(args.iter().filter_map(|a| match a {
            Arg::Value(e) => Some(e),
            Arg::Mut(_) => None,
        }));
    }

    fn stmt(&mut self, s: &'p Stmt) {
        match s {
            Stmt::Let(_, e) | Stmt::Assign(_, e) | Stmt::Defer(e) | Stmt::Expr(e) => {
                self.stack.push(e);
            }
            Stmt::While { cond, body, .. } => {
                self.stack.push(cond);
                self.stack.push(body);
            }
            Stmt::WhileSome { value, body, .. }
            | Stmt::ForEach {
                items: value, body, ..
            } => {
                self.stack.push(value);
                self.stack.push(body);
            }
            Stmt::ForRange {
                low, high, body, ..
            } => {
                self.stack.push(low);
                self.stack.push(high);
                self.stack.push(body);
            }
            Stmt::Guard { value, els, .. } => {
                self.stack.push(value);
                self.stack.push(els);
            }
            Stmt::Assert { cond, message, .. } => {
                self.stack.push(cond);
                self.stack.push(message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn type_arguments_are_removed_at_any_depth() {
        assert_eq!(without_type_args("app.twice<Int>"), "app.twice");
        assert_eq!(without_type_args("app.Box<List<Int>>.get"), "app.Box.get");
    }

    #[test]
    fn a_name_matches_whole_or_at_a_dot() {
        assert!(names("app.Cart.grow", "grow"));
        assert!(names("app.Cart.grow", "Cart.grow"));
        assert!(names("app.grow", "app.grow"));
        assert!(!names("app.regrow", "grow"));
    }
}
