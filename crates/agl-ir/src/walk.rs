//! What lowering and a backend both ask of a body: the expressions inside
//! one, the slots it can change, and the place an expression reads. Walks
//! with an explicit stack, as every consumer of the IR does.

use crate::{Arg, Expr, Pat, Place, Slot, Stmt};
use std::collections::HashSet;

/// Pushes the expressions directly inside `e`, those of its statements
/// included, onto `out`.
pub fn children<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
    let args = |args: &'a [Arg], out: &mut Vec<&'a Expr>| {
        for a in args {
            if let Arg::Value(x) = a {
                out.push(x);
            }
        }
    };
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
        | Expr::StdFunc { .. }
        | Expr::Closure(_)
        | Expr::Break(_)
        | Expr::Continue(_)
        | Expr::Todo(_)
        | Expr::Foreign { .. }
        | Expr::Trap { .. }
        | Expr::Unsupported { .. } => {}
        Expr::Call { args: a, .. } | Expr::Std { args: a, .. } => args(a, out),
        Expr::CallValue {
            callee, args: a, ..
        } => {
            out.push(callee);
            args(a, out);
        }
        Expr::Format(xs) | Expr::Tuple(xs) | Expr::List(xs) | Expr::Construct { args: xs, .. } => {
            out.extend(xs.iter());
        }
        Expr::Update { fields, base, .. } => {
            out.extend(fields.iter().map(|(_, x)| x));
            out.push(base);
        }
        Expr::Show(x)
        | Expr::Widen { value: x, .. }
        | Expr::RefineOf { value: x, .. }
        | Expr::OrdTest { ord: x, .. }
        | Expr::Field { base: x, .. }
        | Expr::Unary { expr: x, .. }
        | Expr::Try { value: x, .. }
        | Expr::ErrAt { value: x, .. } => out.push(x),
        Expr::Cmp { lhs, rhs, .. } | Expr::Binary { lhs, rhs, .. } => {
            out.push(lhs);
            out.push(rhs);
        }
        Expr::And(a, b) | Expr::Or(a, b) => {
            out.push(a);
            out.push(b);
        }
        Expr::If { cond, then, els } => {
            out.push(cond);
            out.push(then);
            if let Some(x) = els {
                out.push(x);
            }
        }
        Expr::Match {
            scrutinee, arms, ..
        } => {
            out.push(scrutinee);
            out.extend(arms.iter().map(|(_, x)| x));
        }
        Expr::Block { stmts, tail } => {
            for s in stmts {
                stmt_children(s, out);
            }
            if let Some(t) = tail {
                out.push(t);
            }
        }
        Expr::Return(x) => {
            if let Some(x) = x {
                out.push(x);
            }
        }
        Expr::Test { test, args, .. } => {
            out.push(test);
            out.extend(args.iter());
        }
        Expr::Select { arms, els, .. } => {
            for a in arms {
                out.extend(a.guard.iter());
                out.push(&a.chan);
                out.push(&a.io);
                out.extend(a.message.iter());
                out.push(&a.body);
            }
            if let Some(x) = els {
                out.push(x);
            }
        }
    }
}

/// Pushes the expressions of statement `s` onto `out`.
pub fn stmt_children<'a>(s: &'a Stmt, out: &mut Vec<&'a Expr>) {
    match s {
        Stmt::Let(_, e) | Stmt::Assign(_, e) | Stmt::Defer(e) | Stmt::Expr(e) => out.push(e),
        Stmt::While { cond, body, .. } => {
            out.push(cond);
            out.push(body);
        }
        Stmt::WhileSome { value, body, .. }
        | Stmt::ForEach {
            items: value, body, ..
        } => {
            out.push(value);
            out.push(body);
        }
        Stmt::ForRange {
            low, high, body, ..
        } => {
            out.push(low);
            out.push(high);
            out.push(body);
        }
        Stmt::Guard { value, els, .. } => {
            out.push(value);
            out.push(els);
        }
        Stmt::Assert { cond, message, .. } => {
            out.push(cond);
            out.push(message);
        }
    }
}

/// Pushes the patterns directly inside `e`, those of its statements
/// included, onto `out`; not those nested in another pattern.
pub fn patterns<'a>(e: &'a Expr, out: &mut Vec<&'a Pat>) {
    match e {
        Expr::Match { arms, .. } => out.extend(arms.iter().map(|(p, _)| p)),
        Expr::Select { arms, .. } => out.extend(arms.iter().map(|a| &a.pat)),
        Expr::Block { stmts, .. } => {
            for s in stmts {
                match s {
                    Stmt::Let(pat, _)
                    | Stmt::WhileSome { pat, .. }
                    | Stmt::ForRange { pat, .. }
                    | Stmt::ForEach { pat, .. }
                    | Stmt::Guard { pat, .. } => out.push(pat),
                    Stmt::Assign(..)
                    | Stmt::While { .. }
                    | Stmt::Assert { .. }
                    | Stmt::Defer(_)
                    | Stmt::Expr(_) => {}
                }
            }
        }
        _ => {}
    }
}

/// The slots with a place `body` can change ([`changed`]). A slot not among
/// them keeps its value while `body` runs.
pub fn mutated(body: &Expr) -> HashSet<Slot> {
    changed(body).into_iter().map(|p| p.root).collect()
}

/// The places `body` can change: assigned, given away, or passed as a `mut`
/// argument or receiver. A closure in it has copies of what it captures, so
/// it changes none.
pub fn changed(body: &Expr) -> Vec<&Place> {
    let mut out = Vec::new();
    let mut todo = vec![body];
    while let Some(e) = todo.pop() {
        match e {
            Expr::Call { args, .. } | Expr::Std { args, .. } | Expr::CallValue { args, .. } => {
                for a in args {
                    if let Arg::Mut(p) = a {
                        out.push(p);
                    }
                }
            }
            Expr::Move(p) => out.push(p),
            Expr::Block { stmts, .. } => {
                for s in stmts {
                    if let Stmt::Assign(p, _) = s {
                        out.push(p);
                    }
                }
            }
            _ => {}
        }
        children(e, &mut todo);
    }
    out
}

/// Whether `stmts` bind a slot, so a block of them opens a scope that may
/// own what its tail reads, or defer a call, which runs after the tail is
/// read and may end that scope's values: either way the block yields its
/// tail owned.
pub fn binds(stmts: &[Stmt]) -> bool {
    stmts
        .iter()
        .any(|s| matches!(s, Stmt::Let(..) | Stmt::Guard { .. } | Stmt::Defer(_)))
}

/// The `Local` or `Const` at the start of the place `e` reads, if `e`
/// yields a value some place still holds: a place read, a field of one, a
/// payload `?` takes out of one or a widening of one, or the tail of a
/// block that binds nothing ([`binds`]).
pub fn read_root(e: &Expr) -> Option<&Expr> {
    read_place(e).map(|(root, _)| root)
}

/// The [`read_root`] of `e` and the fields `e` reads from it, outermost
/// first, as far as the first `?` or widening: what comes after one is no
/// longer named by a [`Place`].
pub fn read_place(e: &Expr) -> Option<(&Expr, Vec<&str>)> {
    let mut fields = Vec::new();
    let mut e = e;
    loop {
        match e {
            Expr::Local(_) | Expr::Const(_) => {
                fields.reverse();
                return Some((e, fields));
            }
            Expr::Block {
                stmts,
                tail: Some(t),
            } if !binds(stmts) => e = t,
            Expr::Try { value, .. } | Expr::Widen { value, .. } => {
                fields.clear();
                e = value;
            }
            Expr::Field { base, name, .. } => {
                fields.push(name.as_str());
                e = base;
            }
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Loc, Overflow};

    fn place(root: Slot) -> Place {
        Place {
            root,
            fields: Vec::new(),
        }
    }

    #[test]
    fn assigned_given_away_and_mut_passed_slots_are_mutated_reads_are_not() {
        let block = |stmts| Expr::Block { stmts, tail: None };
        let inner = block(vec![Stmt::Assign(place(2), Expr::Local(1))]);
        let body = block(vec![
            Stmt::Expr(Expr::If {
                cond: Box::new(Expr::Bool(true)),
                then: Box::new(inner),
                els: None,
            }),
            Stmt::Expr(Expr::Std {
                op: 0,
                args: vec![Arg::Mut(place(3)), Arg::Value(Expr::Local(4))],
                loc: Loc::default(),
                ord: None,
                codec: None,
                stream: None,
                overflow: Overflow::Checked,
                count: None,
            }),
            Stmt::Expr(Expr::Move(place(5))),
        ]);
        assert_eq!(mutated(&body), HashSet::from([2, 3, 5]));
    }

    #[test]
    fn a_place_read_names_its_fields_up_to_the_first_try() {
        let field = |base, name: &str| Expr::Field {
            base: Box::new(base),
            name: name.into(),
            loc: Loc::default(),
        };
        let ab = field(field(Expr::Local(1), "a"), "b");
        assert!(matches!(read_place(&ab), Some((Expr::Local(1), f)) if f == ["a", "b"]));
        let taken = Expr::Try {
            value: Box::new(ab),
            loc: Loc::default(),
        };
        let past = field(taken, "c");
        assert!(matches!(read_place(&past), Some((Expr::Local(1), f)) if f == ["a", "b"]));
        assert!(read_place(&field(Expr::Unit, "a")).is_none());
    }
}
