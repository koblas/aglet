//! The ownership facts the emitter reads before it emits a body (design
//! 714; DOC-SPEC 10 rules 1 to 3, DOC-SPEC 15 lowering row Counts): which
//! slots a body can change, so a `for` over one that cannot takes no
//! traversal count, and where a `let` slot is used for the last time, so
//! its value is moved or released there rather than at its scope's end
//! (BK-18). Walks with an explicit stack, as every consumer of the IR does.

use agl_ir::{Arg, Expr, Lambda, Pat, Slot, Stmt, TypeId, TypeInfo, ValTy};
use std::collections::{HashMap, HashSet};

/// The last uses of the slots a body binds with a plain `let`.
#[derive(Debug, Default)]
pub(crate) struct LastUses {
    /// `Expr::Local` reads that are their slot's last use and its only
    /// use in their statement, outside any loop or lambda of it: in an
    /// owning position the value moves and the slot is zeroed.
    pub(crate) moves: HashSet<*const Expr>,
    /// For a statement, the slots no path reads after it: released and
    /// zeroed once it ends.
    pub(crate) after: HashMap<*const Stmt, Vec<Slot>>,
}

/// The last uses of every slot `body` binds with `let x = …`, a slot no
/// `defer` reads that [`slot_releases`] lets go at its last use. A
/// slot is dead after the last statement of its block that mentions it,
/// unless the block's tail does. Lambda bodies are separate functions; a
/// closure mentions the slots it captures. Each block's statements are
/// walked once, for all its `let` slots together.
pub(crate) fn last_uses(
    body: &Expr,
    lambdas: &[Lambda],
    slot_tys: &[ValTy],
    types: &[TypeInfo],
) -> LastUses {
    let mut out = LastUses::default();
    let mut deferred = HashSet::new();
    let mut blocks = Vec::new();
    let mut todo = vec![body];
    while let Some(e) = todo.pop() {
        if let Expr::Block { stmts, tail } = e {
            blocks.push((stmts, tail));
            for s in stmts {
                if let Stmt::Defer(d) = s {
                    deferred.extend(slots_in(d, lambdas));
                }
            }
        }
        children(e, &mut todo);
    }
    let mut w = Walker {
        lambdas,
        want: HashSet::new(),
        todo: Vec::new(),
        xs: Vec::new(),
    };
    for (stmts, tail) in blocks {
        let lets: Vec<(usize, Slot)> = stmts
            .iter()
            .enumerate()
            .filter_map(|(i, st)| match st {
                Stmt::Let(Pat::Bind(s), init)
                    if !deferred.contains(s)
                        && slot_tys
                            .get(*s as usize)
                            .is_some_and(|t| slot_releases(init, t, slot_tys, lambdas, types)) =>
                {
                    Some((i, *s))
                }
                _ => None,
            })
            .collect();
        let Some(&(first, _)) = lets.first() else {
            continue;
        };
        w.want = lets.iter().map(|(_, s)| *s).collect();
        let in_tail = tail.as_deref().map(|t| w.walk(Node::E(t)));
        // Each slot's last mentioning statement, and how it mentions it;
        // the last statement that may capture any slot.
        let mut last: HashMap<Slot, (usize, Uses)> = HashMap::new();
        let mut any_at = None;
        for (j, st) in stmts.iter().enumerate().skip(first + 1) {
            let m = w.walk(Node::S(st));
            if m.any {
                any_at = Some(j);
            }
            for (s, u) in m.by {
                last.insert(s, (j, u));
            }
        }
        for (i, s) in lets {
            if in_tail
                .as_ref()
                .is_some_and(|m| m.any || m.by.contains_key(&s))
            {
                continue;
            }
            let mut at = (i, Uses::default());
            if let Some((j, u)) = last.get(&s).filter(|(j, _)| *j > i) {
                at = (*j, *u);
            }
            if let Some(j) = any_at.filter(|j| *j > i && *j >= at.0) {
                at = (j, Uses::default());
            } else if let Uses {
                count: 1,
                local: Some(p),
            } = at.1
            {
                out.moves.insert(p);
            }
            if let Some(st) = stmts.get(at.0) {
                out.after.entry(st as *const Stmt).or_default().push(s);
            }
        }
    }
    out
}

/// Whether a value of type `ty` may be released at its last use rather
/// than at its scope's end (BK-18). Rule 1 of DOC-SPEC 10 keeps a handle
/// (`Sender`, `Receiver`, `Locked`) to its scope's end (IMP-20), so this
/// is false for a handle and for every type that holds one: through type
/// arguments and, for a record or enum, its declared fields in `types`.
/// The check must see the slot types emission settles, not a type
/// parameter or a type left for emission to fill in, which count as
/// value types. `Io` is a capability, not a value. A function value's
/// type does not show its captures: [`slot_releases`] decides a slot.
pub(crate) fn releases_at_last_use(ty: &ValTy, types: &[TypeInfo]) -> bool {
    !any_part(ty, types, is_handle)
}

/// Whether `t` is a handle, a capability or a task: what stays to its
/// scope's end.
fn is_handle(t: &ValTy) -> bool {
    matches!(
        t,
        ValTy::Io
            | ValTy::Test
            | ValTy::Group
            | ValTy::Task(_)
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn
    )
}

/// Whether slot `s` of type `ty`, bound by `let s = init`, may be
/// released at its last use (design 711). A function value or a `Seq`
/// may hold a handle its type does not show: a closure literal goes at
/// its last use when nothing it captures stays; one from a call, a
/// parameter or a field stays always.
fn slot_releases(
    init: &Expr,
    ty: &ValTy,
    slot_tys: &[ValTy],
    lambdas: &[Lambda],
    types: &[TypeInfo],
) -> bool {
    let stays = |t: &ValTy| any_part(t, types, |t| is_handle(t) || may_capture(t));
    match (ty, init) {
        (ValTy::Fn(..), Expr::Closure(id)) => lambdas.get(*id as usize).is_some_and(|l| {
            l.captures
                .iter()
                .map(|(o, _)| o)
                .chain(&l.takes)
                .all(|s| slot_tys.get(*s as usize).is_some_and(|t| !stays(t)))
        }),
        _ => !stays(ty),
    }
}

/// Whether `t` is a value that may capture: a function or a `Seq`.
fn may_capture(t: &ValTy) -> bool {
    matches!(t, ValTy::Fn(..) | ValTy::Seq(_))
}

/// Whether `ty` or a type in it, through type arguments, parameter and
/// result types and declared fields, is one `hit` picks.
fn any_part(ty: &ValTy, types: &[TypeInfo], hit: impl Fn(&ValTy) -> bool) -> bool {
    let mut todo = vec![ty];
    let mut seen: HashSet<TypeId> = HashSet::new();
    while let Some(t) = todo.pop() {
        if hit(t) {
            return true;
        }
        match t {
            ValTy::Unit
            | ValTy::Never
            | ValTy::Bool
            | ValTy::Int(_)
            | ValTy::Instant
            | ValTy::Duration
            | ValTy::Seeded
            | ValTy::Float(_)
            | ValTy::Str
            | ValTy::Bytes
            | ValTy::Param(_)
            | ValTy::Other(_) => {}
            ValTy::Tuple(ts) | ValTy::Union(ts) => todo.extend(ts),
            ValTy::Named { ty, args } => {
                todo.extend(args);
                if seen.insert(*ty)
                    && let Some(info) = types.get(*ty as usize)
                {
                    todo.extend(info.field_tys.iter().flatten());
                }
            }
            ValTy::List(t) | ValTy::Set(t) | ValTy::TreeSet(t) | ValTy::Seq(t) => todo.push(t),
            ValTy::Map(k, v) | ValTy::TreeMap(k, v) => {
                todo.push(k);
                todo.push(v);
            }
            ValTy::Fn(ps, r) => {
                todo.extend(ps.iter().map(|(_, p)| p));
                todo.push(r);
            }
            // What a handle or a task holds is its own.
            ValTy::Io
            | ValTy::Test
            | ValTy::Group
            | ValTy::Task(_)
            | ValTy::Sender(_)
            | ValTy::Receiver(_)
            | ValTy::Locked(_)
            | ValTy::Reader
            | ValTy::Writer
            | ValTy::Memory
            | ValTy::Listener
            | ValTy::Conn => {}
        }
    }
    false
}

/// How a statement or expression mentions one slot.
#[derive(Clone, Copy, Debug, Default)]
struct Uses {
    /// Every mention: a read, a `mut` argument, an assignment, a capture.
    count: usize,
    /// The read, when one is a plain `Expr::Local` outside a loop.
    local: Option<*const Expr>,
}

/// How a statement or expression mentions the slots a [`Walker`] wants.
#[derive(Debug, Default)]
struct Mentions {
    by: HashMap<Slot, Uses>,
    /// A closure of a lambda not in the program, which may capture any.
    any: bool,
}

/// The slots `e` mentions in any way.
fn slots_in(e: &Expr, lambdas: &[Lambda]) -> HashSet<Slot> {
    let mut out = crate::own::mutated(e);
    let mut todo = vec![e];
    while let Some(e) = todo.pop() {
        match e {
            Expr::Local(s) => {
                out.insert(*s);
            }
            Expr::Closure(id) => {
                if let Some(l) = lambdas.get(*id as usize) {
                    out.extend(l.captures.iter().map(|(o, _)| *o));
                    out.extend(l.takes.iter().copied());
                }
            }
            _ => {}
        }
        children(e, &mut todo);
    }
    out
}

enum Node<'a> {
    E(&'a Expr),
    S(&'a Stmt),
}

/// Finds the mentions of the slots in `want`, reusing its stacks.
struct Walker<'a, 'l> {
    lambdas: &'l [Lambda],
    want: HashSet<Slot>,
    /// Nodes to visit, each flagged when a loop may run it more than once.
    todo: Vec<(Node<'a>, bool)>,
    xs: Vec<&'a Expr>,
}

impl<'a> Walker<'a, '_> {
    /// The mentions of the wanted slots under `root`.
    fn walk(&mut self, root: Node<'a>) -> Mentions {
        let mut m = Mentions::default();
        let mut todo = std::mem::take(&mut self.todo);
        let mut xs = std::mem::take(&mut self.xs);
        todo.clear();
        todo.push((root, false));
        self.visit(&mut todo, &mut xs, &mut m);
        self.todo = todo;
        self.xs = xs;
        m
    }

    fn mention(&self, m: &mut Mentions, s: Slot, local: Option<*const Expr>) {
        if self.want.contains(&s) {
            let u = m.by.entry(s).or_default();
            u.count += 1;
            u.local = local;
        }
    }

    fn visit(&self, todo: &mut Vec<(Node<'a>, bool)>, xs: &mut Vec<&'a Expr>, m: &mut Mentions) {
        while let Some((n, looped)) = todo.pop() {
            let e = match n {
                Node::S(st) => {
                    match st {
                        Stmt::Assign(p, x) => {
                            self.mention(m, p.root, None);
                            todo.push((Node::E(x), looped));
                        }
                        Stmt::While { cond, body } => {
                            todo.push((Node::E(cond), true));
                            todo.push((Node::E(body), true));
                        }
                        Stmt::WhileSome { value, body, .. } => {
                            todo.push((Node::E(value), true));
                            todo.push((Node::E(body), true));
                        }
                        Stmt::ForEach { items, body, .. } => {
                            todo.push((Node::E(items), looped));
                            todo.push((Node::E(body), true));
                        }
                        Stmt::ForRange {
                            low, high, body, ..
                        } => {
                            todo.push((Node::E(low), looped));
                            todo.push((Node::E(high), looped));
                            todo.push((Node::E(body), true));
                        }
                        _ => {
                            xs.clear();
                            stmt_children(st, xs);
                            todo.extend(xs.drain(..).map(|x| (Node::E(x), looped)));
                        }
                    }
                    continue;
                }
                Node::E(e) => e,
            };
            match e {
                Expr::Local(x) => {
                    self.mention(m, *x, (!looped).then_some(e as *const Expr));
                }
                Expr::Move(p) => self.mention(m, p.root, None),
                Expr::Call { args, .. } | Expr::Std { args, .. } | Expr::CallValue { args, .. } => {
                    for a in args {
                        if let Arg::Mut(p) = a {
                            self.mention(m, p.root, None);
                        }
                    }
                }
                Expr::Closure(id) => match self.lambdas.get(*id as usize) {
                    Some(l) => {
                        for o in l.captures.iter().map(|(o, _)| o).chain(&l.takes) {
                            self.mention(m, *o, None);
                        }
                    }
                    // An unknown lambda may capture anything: never a last use.
                    None => m.any = true,
                },
                _ => {}
            }
            if let Expr::Block { stmts, tail } = e {
                todo.extend(stmts.iter().map(|st| (Node::S(st), looped)));
                if let Some(t) = tail {
                    todo.push((Node::E(t), looped));
                }
                continue;
            }
            xs.clear();
            children(e, xs);
            todo.extend(xs.drain(..).map(|x| (Node::E(x), looped)));
        }
    }
}

/// Pushes the expressions directly inside `e`, those of its statements
/// included, onto `out`.
pub(crate) fn children<'a>(e: &'a Expr, out: &mut Vec<&'a Expr>) {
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
fn stmt_children<'a>(s: &'a Stmt, out: &mut Vec<&'a Expr>) {
    match s {
        Stmt::Let(_, e) | Stmt::Assign(_, e) | Stmt::Defer(e) | Stmt::Expr(e) => out.push(e),
        Stmt::While { cond, body } => {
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

/// The slots `body` can change: assigned, or passed as a `mut` argument
/// or receiver. A slot not among them keeps its value for the whole frame.
pub(crate) fn mutated(body: &Expr) -> HashSet<Slot> {
    let mut out = HashSet::new();
    let mut todo = vec![body];
    while let Some(e) = todo.pop() {
        match e {
            Expr::Call { args, .. } | Expr::Std { args, .. } | Expr::CallValue { args, .. } => {
                for a in args {
                    if let Arg::Mut(p) = a {
                        out.insert(p.root);
                    }
                }
            }
            Expr::Move(p) => {
                out.insert(p.root);
            }
            Expr::Block { stmts, .. } => {
                for s in stmts {
                    if let Stmt::Assign(p, _) = s {
                        out.insert(p.root);
                    }
                }
            }
            _ => {}
        }
        children(e, &mut todo);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_ir::{Mode, Place};

    fn block(stmts: Vec<Stmt>) -> Expr {
        Expr::Block { stmts, tail: None }
    }

    #[test]
    fn assigned_and_mut_passed_slots_are_mutated_reads_are_not() {
        let inner = block(vec![Stmt::Assign(
            Place {
                root: 2,
                fields: Vec::new(),
            },
            Expr::Local(1),
        )]);
        let body = block(vec![
            Stmt::Expr(Expr::If {
                cond: Box::new(Expr::Bool(true)),
                then: Box::new(inner),
                els: None,
            }),
            Stmt::Expr(Expr::Std {
                op: 0,
                args: vec![
                    Arg::Mut(Place {
                        root: 3,
                        fields: Vec::new(),
                    }),
                    Arg::Value(Expr::Local(4)),
                ],
                loc: agl_ir::Loc::default(),
                ord: None,
                codec: None,
                stream: None,
                overflow: agl_ir::Overflow::Checked,
                count: None,
            }),
        ]);
        let m = mutated(&body);
        assert_eq!(m, HashSet::from([2, 3]));
    }

    fn after_of(l: &LastUses, s: &Stmt) -> Vec<Slot> {
        l.after
            .get(&(s as *const Stmt))
            .cloned()
            .unwrap_or_default()
    }

    /// [`last_uses`] with every slot a `String`.
    fn last(body: &Expr, lambdas: &[Lambda]) -> LastUses {
        last_uses(body, lambdas, &vec![ValTy::Str; 10], &[])
    }

    #[test]
    fn only_a_type_lowering_knows_is_released_at_its_last_use() {
        let int = ValTy::Int(agl_ir::IntTy::Int32);
        let list = ValTy::List(Box::new(ValTy::Str));
        let map = ValTy::Map(Box::new(int.clone()), Box::new(list.clone()));
        let f = ValTy::Fn(vec![(Mode::Read, list.clone())], Box::new(ValTy::Bytes));
        let record = |fields: Vec<ValTy>| agl_ir::TypeInfo {
            name: "R".into(),
            shape: agl_ir::Shape::Record(vec!["x".into(); fields.len()]),
            field_tys: vec![fields],
        };
        // Type 0 holds a `Sender` in a field; type 1 only a list.
        let sender = ValTy::Sender(Box::new(int.clone()));
        let types = [
            record(vec![int.clone(), sender.clone()]),
            record(vec![list.clone()]),
        ];
        let named = |ty| ValTy::Named { ty, args: vec![] };
        let trees = |of: &ValTy| {
            let of = || Box::new(of.clone());
            [ValTy::TreeSet(of()), ValTy::TreeMap(of(), of())]
        };
        for t in &trees(&list) {
            assert!(releases_at_last_use(t, &types), "{t:?}");
        }
        for t in &trees(&sender) {
            assert!(!releases_at_last_use(t, &types), "{t:?}");
        }
        for t in [
            &int,
            &list,
            &map,
            &ValTy::Tuple(vec![map.clone(), int.clone()]),
            &ValTy::Param(0),
            &named(1),
            &f,
            &ValTy::Tuple(vec![map.clone(), f.clone()]),
        ] {
            assert!(releases_at_last_use(t, &types), "{t:?}");
        }
        // A handle and what holds one stay.
        let holds = ValTy::List(Box::new(ValTy::Tuple(vec![int.clone(), sender.clone()])));
        for t in [
            &ValTy::Io,
            &sender,
            &ValTy::Receiver(Box::new(int.clone())),
            &ValTy::Locked(Box::new(list.clone())),
            &holds,
            &ValTy::Fn(vec![], Box::new(sender.clone())),
            &named(0),
            &ValTy::Union(vec![named(1), named(0)]),
        ] {
            assert!(!releases_at_last_use(t, &types), "{t:?}");
        }
        // let a = 0; let b = a; (): `a` is of a type that stays to its end.
        let body = block(vec![
            Stmt::Let(Pat::Bind(0), Expr::Unit),
            Stmt::Let(Pat::Bind(1), Expr::Local(0)),
            Stmt::Expr(Expr::Unit),
        ]);
        let l = last_uses(&body, &[], &[holds, ValTy::Str], &types);
        assert!(l.moves.is_empty());
        assert!(l.after.values().all(|v| v == &[1]));
    }

    #[test]
    fn each_slot_dies_after_its_own_last_statement() {
        // let a = 0; let b = 0; let c = a; let d = (b, b); ()
        let body = block(vec![
            Stmt::Let(Pat::Bind(1), Expr::Unit),
            Stmt::Let(Pat::Bind(2), Expr::Unit),
            Stmt::Let(Pat::Bind(3), Expr::Local(1)),
            Stmt::Let(
                Pat::Bind(4),
                Expr::Tuple(vec![Expr::Local(2), Expr::Local(2)]),
            ),
            Stmt::Expr(Expr::Unit),
        ]);
        let l = last(&body, &[]);
        let Expr::Block { stmts, .. } = &body else {
            unreachable!()
        };
        assert_eq!(after_of(&l, &stmts[2]), vec![1, 3]);
        assert_eq!(after_of(&l, &stmts[3]), vec![2, 4]);
        assert_eq!(l.moves.len(), 1);
    }

    #[test]
    fn a_single_read_in_the_last_statement_moves_and_releases_after_it() {
        // let a = 0; let b = a; ()
        let body = block(vec![
            Stmt::Let(Pat::Bind(1), Expr::Unit),
            Stmt::Let(Pat::Bind(2), Expr::Local(1)),
            Stmt::Expr(Expr::Unit),
        ]);
        let l = last(&body, &[]);
        let Expr::Block { stmts, .. } = &body else {
            unreachable!()
        };
        let read = match &stmts[1] {
            Stmt::Let(_, e) => e as *const Expr,
            _ => unreachable!(),
        };
        assert!(l.moves.contains(&read));
        // `b` is never read: dead after its own `let`, as `a` is.
        assert_eq!(after_of(&l, &stmts[1]), vec![1, 2]);
        assert_eq!(after_of(&l, &stmts[2]), Vec::<Slot>::new());
    }

    #[test]
    fn a_read_in_a_loop_or_twice_releases_after_the_statement_without_a_move() {
        // let a = 0; for i in 0..<1 { let b = a }; let c = (a, a)
        let looped = Stmt::ForRange {
            pat: Pat::Bind(9),
            low: Expr::Unit,
            high: Expr::Unit,
            inclusive: false,
            body: block(vec![Stmt::Let(Pat::Bind(2), Expr::Local(1))]),
        };
        let body = block(vec![Stmt::Let(Pat::Bind(1), Expr::Unit), looped]);
        let l = last(&body, &[]);
        assert!(l.moves.is_empty());
        let Expr::Block { stmts, .. } = &body else {
            unreachable!()
        };
        assert_eq!(after_of(&l, &stmts[1]), vec![1]);

        let twice = block(vec![
            Stmt::Let(Pat::Bind(1), Expr::Unit),
            Stmt::Let(
                Pat::Bind(2),
                Expr::Tuple(vec![Expr::Local(1), Expr::Local(1)]),
            ),
        ]);
        assert!(last(&twice, &[]).moves.is_empty());
    }

    #[test]
    fn a_slot_the_tail_or_a_defer_reads_lives_to_its_scope_end() {
        let tail = Expr::Block {
            stmts: vec![Stmt::Let(Pat::Bind(1), Expr::Unit)],
            tail: Some(Box::new(Expr::Local(1))),
        };
        let l = last(&tail, &[]);
        assert!(l.after.is_empty() && l.moves.is_empty());

        let deferred = block(vec![
            Stmt::Let(Pat::Bind(1), Expr::Unit),
            Stmt::Defer(Expr::Local(1)),
            Stmt::Let(Pat::Bind(2), Expr::Local(1)),
        ]);
        let l = last(&deferred, &[]);
        assert!(l.moves.is_empty());
        assert!(l.after.values().all(|v| !v.contains(&1)));
    }

    #[test]
    fn a_capture_or_a_mut_argument_is_a_use_that_never_moves() {
        let lam = Lambda {
            loc: agl_ir::Loc::default(),
            params: Vec::new(),
            captures: vec![(1, 0)],
            takes: Vec::new(),
            slots: 1,
            body: Expr::Unit,
        };
        // let a = 0; let b = a; let f = fn() { a }
        let body = block(vec![
            Stmt::Let(Pat::Bind(1), Expr::Unit),
            Stmt::Let(Pat::Bind(2), Expr::Local(1)),
            Stmt::Let(Pat::Bind(3), Expr::Closure(0)),
        ]);
        let l = last(&body, std::slice::from_ref(&lam));
        assert!(l.moves.is_empty());
        let Expr::Block { stmts, .. } = &body else {
            unreachable!()
        };
        assert_eq!(after_of(&l, &stmts[2]), vec![1, 3]);
    }

    #[test]
    fn a_function_value_stays_unless_a_literal_captures_no_handle() {
        let int = ValTy::Int(agl_ir::IntTy::Int32);
        let f = ValTy::Fn(vec![(Mode::Read, int.clone())], Box::new(ValTy::Bool));
        let lam = |captures: Vec<(Slot, Slot)>| Lambda {
            loc: agl_ir::Loc::default(),
            params: Vec::new(),
            captures,
            takes: Vec::new(),
            slots: 1,
            body: Expr::Unit,
        };
        // Slot 0 a `Sender`, 1 a string, 2 a function value.
        let slots = [ValTy::Sender(Box::new(int.clone())), ValTy::Str, f.clone()];
        let lams = [lam(vec![(0, 0)]), lam(vec![(1, 0)]), lam(vec![(2, 0)])];
        let goes = |init: &Expr, ty: &ValTy| slot_releases(init, ty, &slots, &lams, &[]);
        assert!(!goes(&Expr::Closure(0), &f), "captures a `Sender`");
        assert!(goes(&Expr::Closure(1), &f), "captures a string only");
        assert!(!goes(&Expr::Closure(2), &f), "captures a function value");
        assert!(!goes(&Expr::Local(2), &f), "a copy of a function value");
        assert!(
            !goes(&Expr::Unit, &ValTy::Seq(Box::new(int.clone()))),
            "a `Seq` from a call"
        );
        assert!(
            !goes(&Expr::Unit, &ValTy::Tuple(vec![int.clone(), f.clone()])),
            "a function value inside"
        );
        assert!(goes(&Expr::Unit, &ValTy::List(Box::new(int))));
    }
}
