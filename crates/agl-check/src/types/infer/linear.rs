//! Linearity (spec section 10): E0500, a resource still held on a path
//! that leaves its scope, and E0501, a binding used after it was given
//! away. Runs over each function and closure body once the file is typed,
//! from facts the type pass records. Design note 025, part C.
//!
//! Each owned binding has a state per path: whether it may still be held
//! (*live*), whether it may have been given away (*gone*, with where), and
//! whether a callee whose modes are unknown received it (*lost*: nothing
//! more is said about it). States join where paths meet. Control flow does
//! not depend on the state, so a loop body walked once shows every take
//! that can reach its next iteration: it is walked once to find them, and
//! once more from the state they give, reporting (decision FL-12).
//!
//! Expressions are walked with an explicit stack; only the constructs that
//! open a block (`if`, `match`, a block, a loop, a guard) recurse, and the
//! parser bounds their nesting (E0059), so the walk never gives up.

use super::Walk;
use crate::syntax::Ast;
use crate::types::ty::{Mode, Tri, Ty};
use agl_syntax::diag::{Applicability, Edit, Fix, Related};
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// What the type pass records for the linearity pass.
#[derive(Default)]
pub(super) struct Facts {
    /// Each function: its receiver, and whether its result is not `()`.
    pub(super) fns: HashMap<u32, (Option<(Mode, Ty)>, bool)>,
    /// Receiver expressions of method calls whose signature is known.
    pub(super) known_receivers: HashSet<u32>,
    /// `CallExpr`s whose callee is known.
    pub(super) known_calls: HashSet<u32>,
    /// `CallExpr`s whose result is `Never`.
    pub(super) never_calls: HashSet<u32>,
    /// Callee nodes that are constructors: their arguments are stored.
    pub(super) ctor_callees: HashSet<u32>,
    /// Wildcard patterns with the type they match.
    pub(super) wilds: HashMap<u32, Ty>,
    /// `select`s that are the operand of `?`: their no-arm path leaves.
    pub(super) tried_selects: HashSet<u32>,
    /// Wildcards that are a whole `let _ =` pattern (E0331's).
    pub(super) let_wilds: HashSet<u32>,
    /// Wildcards already reported E0500.
    wild_seen: HashSet<u32>,
    /// Spans of the bindings that have E0161.
    unused: HashSet<Span>,
    /// Spans of the owned bindings that must be finished.
    owned: HashSet<Span>,
    /// The type of each name and field expression (for E0503).
    pub(super) place_tys: HashMap<u32, Ty>,
    /// `CallExpr`s with E0410: their give-aways are not reported again.
    pub(super) overlaps: HashSet<u32>,
    /// Places given away inside another argument of a call with E0410
    /// (design 029): that give-away is not reported again, though the
    /// rest of the nested call's are.
    pub(super) overlap_gives: HashSet<u32>,
    /// Positions beside a change an E0410 reports, by root (design 030):
    /// no E0501 at a use of that root there.
    pub(super) overlap_quiet: super::capture::QuietSpans,
}

/// One path's knowledge of one owned binding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Slot {
    live: bool,
    gone: Option<Span>,
    lost: bool,
    /// Its whole binding was given away (`let q = p`), not this field.
    whole: bool,
}

impl Slot {
    fn join(&mut self, o: &Slot) {
        self.live |= o.live;
        self.lost |= o.lost;
        self.whole |= o.whole;
        if self.gone.is_none() {
            self.gone = o.gone;
        }
    }
}

/// What one path did to the slots, from `pre` to `on`: the slots it
/// changed, or `None` when the path does not go on.
type Fork = Option<Vec<(usize, Slot)>>;

fn fork(pre: &State, on: &State) -> Fork {
    let o = on.as_ref()?;
    let changed = match pre {
        Some(p) if p.len() == o.len() => p
            .iter()
            .zip(o)
            .enumerate()
            .filter(|(_, (p, o))| p != o)
            .map(|(i, (_, o))| (i, *o))
            .collect(),
        _ => Vec::new(),
    };
    Some(changed)
}

/// `base` with one path's changes made definite: a `select` arm whose
/// guard was true ran its own channel expression.
fn overlay(base: &State, f: &Fork) -> State {
    let changed = f.as_ref()?;
    let mut out = base.clone();
    if let Some(v) = out.as_mut() {
        for &(i, slot) in changed {
            if let Some(s) = v.get_mut(i) {
                *s = slot;
            }
        }
    }
    out
}

/// Slots `ids` were given away as their whole binding.
fn mark_whole(ids: &[usize], st: &mut State) {
    if let Some(v) = st {
        for &i in ids {
            if let Some(s) = v.get_mut(i) {
                s.whole = true;
            }
        }
    }
}

/// The binding key of `self`.
const SELF: usize = usize::MAX;

/// The last character of `s`: a block's closing brace.
fn close_brace(s: Span) -> Span {
    let end = s.end as usize;
    Span::new(end.saturating_sub(1), end)
}

/// The slots of one path; `None` when no path reaches here.
type State = Option<Vec<Slot>>;

fn join(a: &mut State, b: &State) {
    match (a.as_mut(), b) {
        (_, None) => {}
        (None, Some(_)) => *a = b.clone(),
        (Some(x), Some(y)) => {
            for (s, o) in x.iter_mut().zip(y) {
                s.join(o);
            }
        }
    }
}

/// An owned binding: a `let` or pattern binding, or a `take` parameter,
/// whose type holds a resource or a task; or a resource field of `self`
/// in a `take self` method.
struct Owned {
    name: String,
    span: Span,
    /// Its type, for messages.
    ty: Ty,
    /// It must be finished (E0500); a task need not be.
    linear: bool,
    /// Its binding already has E0161: no E0500.
    quiet: bool,
    /// The binding it belongs to (its first slot), and that binding's
    /// name: E0500 and E0501 are reported once per binding.
    group: usize,
    whole: String,
}

/// How a value is used where it appears.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Read or lent.
    Read,
    /// Given away: taken, returned, bound or stored.
    Move,
    /// Given away when owned, but lent parts when lent: a scrutinee, or a
    /// value whose storage is E0422's (a `var`, a list element).
    Unpack,
}

/// A lent binding whose type holds a resource: a parameter without
/// `take`, a read or `mut` `self`, or a part a pattern binds of one.
struct Lent {
    name: String,
    /// The parameter its fix takes with `take` instead, and the edit: its
    /// own, or the one of the lent value a pattern part came from.
    fix: Option<(String, Edit)>,
}

/// A loop being walked: the scope depth of its body and the paths that
/// leave it.
struct Loop {
    depth: usize,
    breaks: State,
    conts: State,
}

enum Item {
    Expr(u32, Use),
    Arg(u32, u32),
    /// A place a call gives away, after all its arguments are read.
    Give(u32, u32),
    Done(u32),
    Abandon,
}

struct Flow<'r, 'e, 'a> {
    w: &'r mut Walk<'e, 'a>,
    slots: Vec<Owned>,
    /// Each owned binding's slots: one for the whole value, or one per
    /// resource field of a record (`t.a`, `t.b`). `self` is [`SELF`].
    by_bind: HashMap<usize, Vec<usize>>,
    /// The field slots, by binding and field name.
    parts: HashMap<(usize, String), usize>,
    /// The bindings owned by their fields.
    split: HashSet<usize>,
    scopes: Vec<Vec<usize>>,
    loops: Vec<Loop>,
    report: bool,
    reported: HashSet<usize>,
    lent: HashMap<usize, Lent>,
    /// Lent bindings already reported E0503.
    lent_seen: HashSet<usize>,
}

impl Walk<'_, '_> {
    /// E0500 and E0501 over every function and closure of the file.
    pub(super) fn linearity(&mut self) {
        self.lin.unused = self
            .out
            .iter()
            .filter(|d| d.code == "E0161")
            .map(|d| d.span)
            .collect();
        let mut bodies: Vec<u32> = Vec::new();
        for ev in self.ast.tree().preorder() {
            if let WalkEvent::Enter(n) = ev
                && matches!(
                    self.ast.kind(n),
                    Some(SyntaxKind::FnDecl | SyntaxKind::Lambda)
                )
            {
                bodies.push(n);
            }
        }
        for f in bodies {
            let mut flow = Flow {
                w: self,
                slots: Vec::new(),
                by_bind: HashMap::new(),
                parts: HashMap::new(),
                split: HashSet::new(),
                scopes: Vec::new(),
                loops: Vec::new(),
                report: true,
                reported: HashSet::new(),
                lent: HashMap::new(),
                lent_seen: HashSet::new(),
            };
            flow.function(f);
        }
        // An unused resource binding keeps E0161 alone (FL-6), but its fix
        // to `_` would drop the resource: the writer reviews it.
        for d in self.out.iter_mut() {
            if d.code == "E0161" && self.lin.owned.contains(&d.span) {
                for f in &mut d.fixes {
                    f.applicability = Applicability::Review;
                }
            }
        }
    }
}

impl Flow<'_, '_, '_> {
    fn function(&mut self, f: u32) {
        let ast = self.w.ast;
        let Some(body) = ast.node_of(f, SyntaxKind::Block) else {
            return;
        };
        let (receiver, valued) = match ast.kind(f) {
            Some(SyntaxKind::FnDecl) => self.w.lin.fns.get(&f).cloned().unwrap_or((None, false)),
            _ => (None, true),
        };
        let mut st: State = Some(Vec::new());
        self.scopes.push(Vec::new());
        // Parameters given with `take`, and `self`'s resource fields in a
        // `take self` method.
        let list = ast
            .node_of(f, SyntaxKind::ParamList)
            .or_else(|| ast.node_of(f, SyntaxKind::LamParamList));
        for p in list.into_iter().flat_map(|l| ast.nodes(l)) {
            if ast.has_keyword(p, Keyword::SelfValue) {
                match &receiver {
                    Some((Mode::Take, t)) => self.self_fields(p, t, &mut st),
                    Some((_, t)) if self.w.env.holds_linear(t) == Tri::Yes => {
                        let fix = Edit {
                            span: ast.span(p),
                            replace: "take self".to_string(),
                        };
                        self.lent.insert(
                            SELF,
                            Lent {
                                name: "self".to_string(),
                                fix: Some(("self".to_string(), fix)),
                            },
                        );
                    }
                    _ => {}
                }
                continue;
            }
            // A parameter that leaves out an expected `take` is the
            // lambda's E0200, so it is owned here as if written.
            if ast.has_keyword(p, Keyword::Take) || self.w.mode_misses.get(&p) == Some(&Mode::Take)
            {
                self.declare(p, &mut st);
            } else {
                self.lend_param(p);
            }
        }
        self.block(body, &mut st, if valued { Use::Move } else { Use::Read });
        let end = ast.span(body);
        self.leave(&st, 0, close_brace(end));
        self.scopes.pop();
    }

    /// Owns `self` (type `t`) in a `take self` method: a record by its
    /// resource fields, which finishing finishes `self` (spec section 10);
    /// a sum as a whole, finished by matching it. A foreign resource's own
    /// method finishes it.
    fn self_fields(&mut self, p: u32, t: &Ty, st: &mut State) {
        let t = self.w.tab.resolve(t);
        if self.w.env.holds_resource(&t) != Tri::Yes || self.w.env.foreign(&t) {
            return;
        }
        // A record with no resource field is finished on entry: there is
        // nothing of it to finish.
        if self.w.env.fields(&t).is_some_and(|fs| {
            fs.iter()
                .all(|(_, ft)| self.w.env.holds_linear(ft) != Tri::Yes)
        }) {
            return;
        }
        let span = self.w.ast.span(p);
        self.own(SELF, "self".to_string(), span, t, st);
    }

    /// Owns binding node `b` (a `BindPat`, `IsPat`, `Param` or `LamParam`)
    /// when its type holds a resource or a task.
    fn declare(&mut self, b: u32, st: &mut State) {
        let Some(&id) = self.w.res.binds.get(&b) else {
            return;
        };
        if let Some(ids) = self.by_bind.get(&id).cloned() {
            for i in ids {
                self.start(i, st);
            }
            return;
        }
        let t = self
            .w
            .bindings
            .get(&id)
            .map(|t| self.w.tab.resolve(t))
            .unwrap_or(Ty::Unknown);
        let stored = super::capture::stores_resource(self.w.env, &t, 0);
        if !stored && self.w.env.holds_resource(&t) != Tri::Yes {
            return;
        }
        let (name, span) = match self.w.ast.lower(b) {
            Some(tok) => (self.w.ast.text(tok).to_string(), self.w.ast.token_span(tok)),
            None => (String::new(), self.w.ast.span(b)),
        };
        // A type that gives a resource as a type argument is E0422's: not
        // tracked again, but an E0161 fix to `_` would still drop it.
        if stored {
            self.w.lin.owned.insert(span);
            return;
        }
        self.own(id, name, span, t, st);
    }

    /// Records parameter `p`, given without `take`, as lent when its type
    /// holds a resource. A declared one's fix takes it with `take`.
    fn lend_param(&mut self, p: u32) {
        let ast = self.w.ast;
        let Some(&id) = self.w.res.binds.get(&p) else {
            return;
        };
        let t = self
            .w
            .bindings
            .get(&id)
            .map(|t| self.w.tab.resolve(t))
            .unwrap_or(Ty::Unknown);
        if self.w.env.holds_linear(&t) != Tri::Yes {
            return;
        }
        let Some(tok) = ast.lower(p) else { return };
        let name = ast.text(tok).to_string();
        // `h: Handle` takes `take` before its type; `h: mut Handle` has it
        // in place of `mut`. A closure's parameter has no fix.
        let fix = if ast.kind(p) == Some(SyntaxKind::Param) {
            match ast
                .tokens(p)
                .find(|&k| ast.text(k) == "mut")
                .map(|k| ast.token_span(k))
            {
                Some(m) => Some(Edit {
                    span: m,
                    replace: "take".to_string(),
                }),
                None => ast
                    .nodes(p)
                    .find(|&k| ast.kind(k).is_some_and(SyntaxKind::is_type))
                    .map(|ty| {
                        let at = ast.span(ty);
                        Edit {
                            span: Span {
                                start: at.start,
                                end: at.start,
                            },
                            replace: "take ".to_string(),
                        }
                    }),
            }
        } else {
            None
        };
        let fix = fix.map(|f| (name.clone(), f));
        self.lent.insert(id, Lent { name, fix });
    }

    /// Records the bindings pattern `p` introduces as lent: the parts of a
    /// lent value (`match m { Some(h) => … }` with `m` lent).
    fn lend_pattern(&mut self, p: u32, from: usize) {
        let ast = self.w.ast;
        let fix = self.lent.get(&from).and_then(|l| l.fix.clone());
        let mut work = vec![p];
        while let Some(q) = work.pop() {
            match ast.kind(q) {
                Some(SyntaxKind::BindPat | SyntaxKind::IsPat) => {
                    if let Some(&id) = self.w.res.binds.get(&q)
                        && let Some(tok) = ast.lower(q)
                    {
                        let name = ast.text(tok).to_string();
                        let fix = fix.clone();
                        self.lent.insert(id, Lent { name, fix });
                    }
                }
                Some(k) if k.is_type() => {}
                _ => work.extend(ast.nodes(q)),
            }
        }
    }

    /// The lent binding a place expression `e` is rooted at (`h`, `h.a`,
    /// `self.file`).
    fn lent_root(&self, e: u32) -> Option<usize> {
        let ast = self.w.ast;
        let mut r = e;
        while matches!(
            ast.kind(r),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            r = ast.nodes(r).next()?;
        }
        let k = self.key(r)?;
        self.lent.contains_key(&k).then_some(k)
    }

    /// E0503 when place `e`, rooted at a lent binding, holds a resource
    /// and is given away: a lent resource may be used but not finished or
    /// given away. Once per binding; the binding stays lent. Whether `e`
    /// was such a place.
    fn give_lent(&mut self, e: u32) -> bool {
        let Some(k) = self.lent_root(e) else {
            return false;
        };
        let Some(t) = self.w.lin.place_tys.get(&e).map(|t| self.w.tab.resolve(t)) else {
            return false;
        };
        if self.w.env.holds_linear(&t) != Tri::Yes {
            return false;
        }
        if !self.report || !self.lent_seen.insert(k) {
            return true;
        }
        let Some(l) = self.lent.get(&k) else {
            return true;
        };
        let ast = self.w.ast;
        let tn = self.w.name_of(&t);
        let what = if ast.kind(e) == Some(SyntaxKind::FieldExpr) {
            // The field path, written out from its root.
            let mut names = Vec::new();
            let mut r = e;
            while ast.kind(r) == Some(SyntaxKind::FieldExpr) {
                names.extend(ast.lower(r).map(|t| ast.text(t)));
                match ast.nodes(r).next() {
                    Some(k) => r = k,
                    None => break,
                }
            }
            names.push(&l.name);
            names.reverse();
            format!(
                "`{}` (`{tn}`) is reached through `{}`, which is lent",
                names.join("."),
                l.name
            )
        } else {
            format!("`{}` (`{tn}`) is lent", l.name)
        };
        let how = match &l.fix {
            Some((owner, _)) => format!("take `{owner}` with `take` to own it"),
            None => "the caller still owns it and finishes it".to_string(),
        };
        let mut d = Diagnostic::error(
            "E0503",
            ast.span(e),
            format!(
                "{what} to this function, so it may be used but not finished or given away: {how}"
            ),
        );
        if let Some((owner, fix)) = &l.fix {
            d.fixes.push(Fix {
                title: format!("take `{owner}` with `take`"),
                applicability: Applicability::Review,
                edits: vec![fix.clone()],
            });
        }
        self.w.out.push(d);
        true
    }

    /// New slots for binding `key` of type `t`, held from here: one per
    /// resource field of a record, else one for the whole value.
    fn own(&mut self, key: usize, name: String, span: Span, t: Ty, st: &mut State) {
        let quiet = self.w.lin.unused.contains(&span);
        let linear = self.w.env.holds_linear(&t) == Tri::Yes;
        let fields: Vec<(String, Ty)> = if linear && !self.w.env.foreign(&t) {
            self.w
                .env
                .fields(&t)
                .unwrap_or_default()
                .into_iter()
                .filter(|(_, ft)| self.w.env.holds_linear(ft) == Tri::Yes)
                .collect()
        } else {
            Vec::new()
        };
        if linear {
            self.w.lin.owned.insert(span);
        }
        let mut ids = Vec::new();
        let group = self.slots.len();
        if fields.is_empty() {
            ids.push(self.slots.len());
            self.slots.push(Owned {
                name: name.clone(),
                span,
                ty: t,
                linear,
                quiet,
                group,
                whole: name,
            });
        } else {
            self.split.insert(key);
            for (f, ft) in fields {
                let i = self.slots.len();
                self.parts.insert((key, f.clone()), i);
                ids.push(i);
                self.slots.push(Owned {
                    name: format!("{name}.{f}"),
                    span,
                    ty: ft,
                    linear: true,
                    quiet,
                    group,
                    whole: name.clone(),
                });
            }
        }
        for &i in &ids {
            self.start(i, st);
        }
        self.by_bind.insert(key, ids);
    }

    /// Slot `i` is held from here, in the innermost scope.
    fn start(&mut self, i: usize, st: &mut State) {
        if let Some(v) = st {
            if v.len() < self.slots.len() {
                v.resize(self.slots.len(), Slot::default());
            }
            if let Some(s) = v.get_mut(i) {
                *s = Slot {
                    live: true,
                    ..Slot::default()
                };
            }
        }
        if let Some(sc) = self.scopes.last_mut() {
            sc.push(i);
        }
    }

    /// Owns every binding pattern `p` introduces when the value it
    /// matches is owned (`owned`): a pattern over a lent value binds lent
    /// parts. A `_` there that matches a resource drops it unfinished:
    /// E0500, except a whole `let _ = r` (E0331's).
    fn declare_pattern(&mut self, p: u32, owned: bool, st: &mut State) {
        if !owned {
            return;
        }
        let ast = self.w.ast;
        let mut work = vec![p];
        while let Some(q) = work.pop() {
            match ast.kind(q) {
                Some(SyntaxKind::BindPat | SyntaxKind::IsPat) => self.declare(q, st),
                Some(SyntaxKind::WildcardPat | SyntaxKind::RestPat) => self.dropped(q),
                Some(k) if k.is_type() => {}
                _ => work.extend(ast.nodes(q)),
            }
        }
    }

    fn dropped(&mut self, p: u32) {
        if !self.report || self.w.lin.let_wilds.contains(&p) || self.w.lin.wild_seen.contains(&p) {
            return;
        }
        let Some(t) = self.w.lin.wilds.get(&p).map(|t| self.w.tab.resolve(t)) else {
            return;
        };
        if self.w.env.holds_linear(&t) != Tri::Yes {
            return;
        }
        self.w.lin.wild_seen.insert(p);
        let message = if self.w.ast.kind(p) == Some(SyntaxKind::RestPat) {
            "this `..` skips a field that holds a resource, dropping it without finishing it: name the field, then finish it with a `take self` method or give it away".to_string()
        } else {
            let tn = self.w.name_of(&t);
            format!(
                "this `_` drops a resource (`{tn}`) without finishing it: bind it, then finish it with a `take self` method or give it away"
            )
        };
        self.w.error("E0500", self.w.ast.span(p), message);
    }

    /// Whether value `v` is owned here: an owned binding or field of
    /// `self`, or a new value (a call, a constructor). A lent parameter, a
    /// lent `self`, a field of either, or a captured binding is not.
    fn owned_value(&self, v: Option<u32>) -> bool {
        let ast = self.w.ast;
        let Some(v) = v else { return true };
        // An `if`, `match` or block value is owned when every value it can
        // take is.
        let mut work = vec![v];
        while let Some(mut v) = work.pop() {
            while matches!(
                ast.kind(v),
                Some(SyntaxKind::ParenExpr | SyntaxKind::TryExpr | SyntaxKind::ExprStmt)
            ) {
                match ast.nodes(v).next() {
                    Some(k) => v = k,
                    None => break,
                }
            }
            match ast.kind(v) {
                Some(SyntaxKind::NameExpr)
                    if ast.has_keyword(v, Keyword::SelfValue)
                        || self.w.res.locals.contains_key(&v) =>
                {
                    if self.place(v).is_none() {
                        return false;
                    }
                }
                Some(SyntaxKind::FieldExpr) if self.place(v).is_none() => {
                    if self.root_of_path(v).is_none() {
                        return false;
                    }
                }
                Some(SyntaxKind::Block) => work.extend(ast.nodes(v).last()),
                Some(SyntaxKind::IfExpr) => work.extend(ast.nodes(v).skip(1)),
                Some(SyntaxKind::MatchExpr) => {
                    work.extend(ast.nodes(v).skip(1).filter_map(|arm| ast.nodes(arm).nth(1)));
                }
                _ => {}
            }
        }
        true
    }

    /// E0500 for each slot of scopes `from..` still held as a path leaves
    /// them at `at`.
    fn leave(&mut self, st: &State, from: usize, at: Span) {
        let Some(v) = st else { return };
        if !self.report {
            return;
        }
        // The held slots, by binding, in declaration order.
        let mut groups: Vec<(usize, Vec<usize>)> = Vec::new();
        for i in self.scopes.iter().skip(from).flatten().copied() {
            let Some(o) = self.slots.get(i) else { continue };
            if !v.get(i).is_some_and(|s| s.live)
                || !o.linear
                || o.quiet
                || self.reported.contains(&o.group)
            {
                continue;
            }
            match groups.iter_mut().find(|(g, _)| *g == o.group) {
                Some((_, xs)) => xs.push(i),
                None => groups.push((o.group, vec![i])),
            }
        }
        for (g, held) in groups {
            self.reported.insert(g);
            let names: Vec<String> = held
                .iter()
                .filter_map(|&i| self.slots.get(i))
                .map(|o| format!("`{}`", o.name))
                .collect();
            let Some(o) = held.first().and_then(|&i| self.slots.get(i)) else {
                continue;
            };
            let (message, still) = if let [one] = names.as_slice() {
                let tn = self.w.name_of(&o.ty);
                (
                    format!(
                        "{one} holds a resource (`{tn}`) that is not finished, returned or given away on every path: finish it with a `take self` method, or pass it on with `take`"
                    ),
                    format!("{one} is still held when this path leaves"),
                )
            } else {
                let list = names.join(", ");
                (
                    format!(
                        "{list} hold resources that are not finished, returned or given away on every path: finish each with a `take self` method, or pass `{}` on with `take`",
                        o.whole
                    ),
                    format!("{list} are still held when this path leaves"),
                )
            };
            let mut d = Diagnostic::error("E0500", o.span, message);
            d.related.push(Related {
                span: at,
                message: still,
            });
            self.w.out.push(d);
        }
    }

    /// Slots `ids` (one binding's, or one field's) are used at `span` as
    /// `how`. A use of a given-away binding is E0501 once per binding.
    fn touch(&mut self, ids: &[usize], how: Use, span: Span, st: &mut State) {
        let Some(v) = st else { return };
        let gone = ids
            .iter()
            .find_map(|&i| v.get(i).and_then(|s| s.gone).map(|at| (i, at)));
        if let Some((i, at)) = gone
            && self.report
            && let Some(o) = self.slots.get(i)
            && !self.reported.contains(&o.group)
        {
            self.reported.insert(o.group);
            let name = if ids.len() > 1 { &o.whole } else { &o.name };
            let mut d = Diagnostic::error(
                "E0501",
                span,
                format!(
                    "`{name}` was given away, so it can no longer be used: a resource or task has one owner"
                ),
            );
            let message = if at == span {
                format!("`{name}` is given away here, on an earlier pass of the loop")
            } else {
                format!("`{name}` is given away here")
            };
            d.related.push(Related { span: at, message });
            self.w.out.push(d);
        }
        if how != Use::Read {
            for &i in ids {
                if let Some(s) = v.get_mut(i) {
                    s.live = false;
                    s.gone = Some(span);
                    s.whole = false;
                }
            }
        }
    }

    /// Slots `ids` go to a callee whose modes are unknown.
    fn lose(&mut self, ids: &[usize], st: &mut State) {
        let Some(v) = st else { return };
        for &i in ids {
            if let Some(s) = v.get_mut(i) {
                s.live = false;
                s.lost = true;
            }
        }
    }

    /// The binding key a name `e` stands for: a local of this function,
    /// or `self`.
    fn key(&self, e: u32) -> Option<usize> {
        let ast = self.w.ast;
        if ast.kind(e) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        if ast.has_keyword(e, Keyword::SelfValue) {
            return Some(SELF);
        }
        // A binding of an enclosing function is its own business.
        if self.w.res.captures.contains_key(&e) {
            return None;
        }
        self.w.res.locals.get(&e).copied()
    }

    /// Whether binding `key` is owned by its fields.
    fn split(&self, key: usize) -> bool {
        self.split.contains(&key)
    }

    /// The owned slots place `e` names: a binding (all its slots) or a
    /// resource field of one (`t.a`, `self.file`). `None` when it names
    /// none.
    fn place(&self, e: u32) -> Option<Vec<usize>> {
        let ast = self.w.ast;
        let mut e = e;
        while ast.kind(e) == Some(SyntaxKind::ParenExpr) {
            e = ast.nodes(e).next()?;
        }
        match ast.kind(e)? {
            SyntaxKind::NameExpr => self.by_bind.get(&self.key(e)?).cloned(),
            SyntaxKind::FieldExpr => {
                let key = self.key(ast.nodes(e).next()?)?;
                let name = ast.text(ast.lower(e)?).to_string();
                Some(vec![*self.parts.get(&(key, name))?])
            }
            _ => None,
        }
    }

    /// The root slots of a field path `e` off an owned binding held whole
    /// (`o.x` with `o: Option<…>`), which is not a place of its own. A path
    /// off a binding owned by its fields that is no slot holds no resource.
    fn root_of_path(&self, e: u32) -> Option<Vec<usize>> {
        let ast = self.w.ast;
        let mut e = e;
        while matches!(
            ast.kind(e),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            e = ast.nodes(e).next()?;
            if let Some(k) = self.key(e)
                && self.split(k)
            {
                return None;
            }
            if let Some(p) = self.place(e) {
                return Some(p);
            }
        }
        None
    }

    fn block(&mut self, b: u32, st: &mut State, tail: Use) {
        let ast = self.w.ast;
        self.scopes.push(Vec::new());
        let kids: Vec<u32> = ast.nodes(b).collect();
        let last = kids.last().copied();
        for k in kids {
            let how = if Some(k) == last { tail } else { Use::Read };
            self.stmt(k, st, how);
        }
        let span = ast.span(b);
        let depth = self.scopes.len() - 1;
        self.leave(st, depth, close_brace(span));
        self.scopes.pop();
    }

    fn stmt(&mut self, s: u32, st: &mut State, tail: Use) {
        let ast = self.w.ast;
        let kids: Vec<u32> = ast.nodes(s).collect();
        match ast.kind(s) {
            Some(SyntaxKind::LetStmt) => {
                let pat = kids.first().copied();
                // A single name binds the whole value: it is given away. A
                // destructuring pattern binds its parts, and `let _ = v` is
                // E0331's.
                let whole = pat.is_some_and(|p| ast.kind(p) == Some(SyntaxKind::BindPat));
                if let Some(&v) = kids.last()
                    && Some(v) != pat
                    && !ast.kind(v).is_some_and(SyntaxKind::is_type)
                {
                    if !whole
                        && let Some(k) = self.lent_root(v)
                        && let Some(p) = pat
                    {
                        self.lend_pattern(p, k);
                    }
                    self.expr(v, st, if whole { Use::Move } else { Use::Unpack });
                }
                let value = kids
                    .last()
                    .copied()
                    .filter(|&v| Some(v) != pat && !ast.kind(v).is_some_and(SyntaxKind::is_type));
                let owned = self.owned_value(value);
                if let Some(p) = pat {
                    self.declare_pattern(p, owned, st);
                }
            }
            // A `var` holding a resource is E0422, and binding it with
            // `let` leaves its fate to judge: it is a binding like a `let`
            // one (FL-6). An assignment to a `var` is E0422's; a store into
            // a field gives the value away.
            Some(SyntaxKind::VarStmt) => {
                let value = kids.last().copied();
                if let Some(v) = value {
                    self.expr(v, st, Use::Move);
                }
                if self.owned_value(value) {
                    self.declare(s, st);
                }
            }
            Some(SyntaxKind::AssignStmt) => {
                let field = kids
                    .first()
                    .is_some_and(|&t| ast.kind(t) == Some(SyntaxKind::FieldExpr));
                if let Some(&v) = kids.last() {
                    self.expr(v, st, if field { Use::Move } else { Use::Unpack });
                }
            }
            Some(SyntaxKind::ExprStmt) => {
                for k in kids {
                    self.expr(k, st, tail);
                }
            }
            Some(SyntaxKind::GuardStmt) => self.guard(&kids, st),
            Some(SyntaxKind::WhileStmt | SyntaxKind::WhileLetStmt | SyntaxKind::ForStmt) => {
                self.looped(s, &kids, st);
            }
            _ => self.expr(s, st, tail),
        }
    }

    /// `guard let p = e else { … }`: the `else` block leaves; `p` is held
    /// after it.
    fn guard(&mut self, kids: &[u32], st: &mut State) {
        let ast = self.w.ast;
        let pat = kids.first().copied();
        let value = kids.get(1).copied();
        if let Some(v) = value {
            self.expr(v, st, Use::Unpack);
        }
        let owned = self.owned_value(value);
        if let Some(k) = value.and_then(|v| self.lent_root(v))
            && let Some(p) = pat
        {
            self.lend_pattern(p, k);
        }
        if let Some(b) = kids
            .iter()
            .rev()
            .find(|&&k| ast.kind(k) == Some(SyntaxKind::Block))
        {
            // The `else` block owns the error it names (`else e`), or
            // drops it (`else _`).
            let mut other = st.clone();
            self.scopes.push(Vec::new());
            if let Some(e) = kids
                .iter()
                .find(|&&k| ast.kind(k) == Some(SyntaxKind::GuardElse))
            {
                self.declare_pattern(*e, owned, &mut other);
            }
            self.block(*b, &mut other, Use::Read);
            let depth = self.scopes.len() - 1;
            self.leave(&other, depth, close_brace(ast.span(*b)));
            self.scopes.pop();
        }
        if let Some(p) = pat {
            self.declare_pattern(p, owned, st);
        }
    }

    /// A `while`, `while let` or `for` loop.
    fn looped(&mut self, s: u32, kids: &[u32], st: &mut State) {
        let ast = self.w.ast;
        let kind = ast.kind(s);
        let Some(&body) = kids
            .iter()
            .rev()
            .find(|&&k| ast.kind(k) == Some(SyntaxKind::Block))
        else {
            return;
        };
        // A `for` evaluates its sequence once, before the loop.
        if kind == Some(SyntaxKind::ForStmt)
            && let Some(&e) = kids.get(1)
        {
            self.expr(e, st, Use::Read);
        }
        let entry = st.clone();
        let start = if self.report {
            let saved = std::mem::replace(&mut self.report, false);
            let mut once = entry.clone();
            let (end, l) = self.iteration(s, kids, body, &mut once);
            self.report = saved;
            let mut start = entry.clone();
            join(&mut start, &end);
            join(&mut start, &l.conts);
            start
        } else {
            entry
        };
        let mut cur = start.clone();
        let (end, l) = self.iteration(s, kids, body, &mut cur);
        let mut out = start;
        join(&mut out, &end);
        join(&mut out, &l.conts);
        join(&mut out, &l.breaks);
        *st = out;
    }

    /// One pass over a loop's head and body from `st`: the state at the
    /// body's end, and the loop's `break` and `continue` paths.
    fn iteration(&mut self, s: u32, kids: &[u32], body: u32, st: &mut State) -> (State, Loop) {
        let ast = self.w.ast;
        self.loops.push(Loop {
            depth: self.scopes.len(),
            breaks: None,
            conts: None,
        });
        self.scopes.push(Vec::new());
        match ast.kind(s) {
            Some(SyntaxKind::WhileStmt) => {
                if let Some(&c) = kids.first() {
                    self.expr(c, st, Use::Read);
                }
            }
            Some(SyntaxKind::WhileLetStmt) => {
                if let Some(&v) = kids.get(1) {
                    self.expr(v, st, Use::Unpack);
                }
                if let Some(&p) = kids.first() {
                    let owned = self.owned_value(kids.get(1).copied());
                    if let Some(k) = kids.get(1).and_then(|&v| self.lent_root(v)) {
                        self.lend_pattern(p, k);
                    }
                    self.declare_pattern(p, owned, st);
                }
            }
            // A `for` binds a collection's elements, which hold no
            // resource (spec section 10, rule 5).
            _ => {}
        }
        self.block(body, st, Use::Read);
        let span = ast.span(body);
        let depth = self.scopes.len() - 1;
        self.leave(st, depth, close_brace(span));
        self.scopes.pop();
        let l = self.loops.pop().unwrap_or(Loop {
            depth: 0,
            breaks: None,
            conts: None,
        });
        (st.clone(), l)
    }

    /// An `if`, walking an `else if` chain as a loop: it nests with no
    /// block between its links.
    fn branch_if(&mut self, e: u32, st: &mut State, how: Use) {
        let ast = self.w.ast;
        let mut out: State = None;
        let mut path = st.clone();
        let mut cur = e;
        loop {
            let kids: Vec<u32> = ast.nodes(cur).collect();
            let Some(&cond) = kids.first() else {
                join(&mut out, &path);
                break;
            };
            self.expr(cond, &mut path, Use::Read);
            if let Some(&then) = kids.get(1) {
                let mut b = path.clone();
                self.branch(then, &mut b, how);
                join(&mut out, &b);
            }
            match kids.get(2) {
                None => {
                    join(&mut out, &path);
                    break;
                }
                Some(&k) if ast.kind(k) == Some(SyntaxKind::IfExpr) => cur = k,
                Some(&k) => {
                    let mut b = path.clone();
                    self.branch(k, &mut b, how);
                    join(&mut out, &b);
                    break;
                }
            }
        }
        *st = out;
    }

    /// A branch body: a block or an expression.
    fn branch(&mut self, b: u32, st: &mut State, how: Use) {
        match self.w.ast.kind(b) {
            Some(SyntaxKind::Block) => self.block(b, st, how),
            _ => self.expr(b, st, how),
        }
    }

    fn branch_match(&mut self, e: u32, st: &mut State, how: Use) {
        let ast = self.w.ast;
        let kids: Vec<u32> = ast.nodes(e).collect();
        let Some((&scrut, arms)) = kids.split_first() else {
            return;
        };
        // The arms own what they bind, when the value is owned.
        let owned = self.owned_value(Some(scrut));
        let lent = self.lent_root(scrut);
        self.expr(scrut, st, Use::Unpack);
        let mut out: State = None;
        let mut any = false;
        for &arm in arms {
            if ast.kind(arm) != Some(SyntaxKind::MatchArm) {
                continue;
            }
            any = true;
            let parts: Vec<u32> = ast.nodes(arm).collect();
            let mut b = st.clone();
            self.scopes.push(Vec::new());
            // An arm is a pattern and a body: there is no guard form.
            if let Some(&p) = parts.first() {
                if let Some(k) = lent {
                    self.lend_pattern(p, k);
                }
                self.declare_pattern(p, owned, &mut b);
            }
            if let Some(&body) = parts.get(1) {
                self.branch(body, &mut b, how);
            }
            let depth = self.scopes.len() - 1;
            self.leave(&b, depth, ast.span(arm));
            self.scopes.pop();
            join(&mut out, &b);
        }
        if any {
            *st = out;
        }
    }

    /// A `select` (DOC-SPEC 11 rules 3, 4 and 7, design 042). On entry the
    /// guards run, and each arm's channel expression only when its guard is
    /// true; then exactly one body runs, or none (`Err(Cancelled)`). That
    /// last path is joined in unless `?` takes it away (SEL-7). `else` runs
    /// only when every guard is false, from the state before any channel
    /// expression.
    fn branch_select(&mut self, e: u32, st: &mut State, how: Use) {
        let ast = self.w.ast;
        let arms: Vec<super::select::ArmParts> = ast
            .nodes(e)
            .filter(|&a| {
                matches!(
                    ast.kind(a),
                    Some(SyntaxKind::SelectArm | SyntaxKind::SelectElse)
                )
            })
            .map(|a| super::select::arm_parts(&ast, a))
            .collect();
        if arms.is_empty() {
            return;
        }
        for g in arms.iter().filter_map(|a| a.guard) {
            self.expr(g, st, Use::Read);
        }
        // `else` runs only when every guard is false: no channel
        // expression has run.
        let all_off = st.clone();
        // What each guarded arm's own channel expression did, for its body.
        let mut forks: Vec<Option<Fork>> = Vec::with_capacity(arms.len());
        for arm in &arms {
            let Some(op) = arm.op else {
                forks.push(None);
                continue;
            };
            if arm.guard.is_some() {
                let mut on = st.clone();
                self.expr(op, &mut on, Use::Read);
                let fork = fork(st, &on);
                join(st, &on);
                forks.push(Some(fork));
            } else {
                self.expr(op, st, Use::Read);
                forks.push(None);
            }
        }
        let mut out: State = None;
        if !self.w.lin.tried_selects.contains(&e) {
            join(&mut out, st);
        }
        for (arm, fork) in arms.iter().zip(&forks) {
            let Some(body) = arm.body else { continue };
            let mut b = match fork {
                _ if arm.op.is_none() => all_off.clone(),
                // Its guard was true, so its own expression ran.
                Some(f) => overlay(st, f),
                None => st.clone(),
            };
            self.scopes.push(Vec::new());
            if let Some(p) = arm.pattern {
                self.declare_pattern(p, true, &mut b);
            }
            self.branch(body, &mut b, how);
            let depth = self.scopes.len() - 1;
            self.leave(&b, depth, ast.span(body));
            self.scopes.pop();
            join(&mut out, &b);
        }
        *st = out;
    }

    /// Walks expression `e` used as `how`.
    fn expr(&mut self, e: u32, st: &mut State, how: Use) {
        let ast = self.w.ast;
        let mut work = vec![Item::Expr(e, how)];
        while let Some(item) = work.pop() {
            match item {
                Item::Abandon => *st = None,
                Item::Done(call) => {
                    if self.w.lin.never_calls.contains(&call) {
                        *st = None;
                    }
                }
                Item::Arg(a, call) => {
                    let Some(v) = ast
                        .nodes(a)
                        .find(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type))
                    else {
                        continue;
                    };
                    if self.gives(a, call) {
                        // A place is given away by its `Give`, queued by
                        // `call`; any other value here.
                        if given_place(ast, v).is_none() {
                            work.push(Item::Expr(v, Use::Move));
                        }
                    } else if !self.w.lin.known_calls.contains(&call)
                        && let Some(ids) = self.place(v)
                    {
                        self.lose(&ids, st);
                    } else {
                        work.push(Item::Expr(v, Use::Read));
                    }
                }
                Item::Give(v, call) => {
                    // A call with E0410 has its report.
                    let saved = self.report;
                    if self.w.lin.overlaps.contains(&call) || self.w.lin.overlap_gives.contains(&v)
                    {
                        self.report = false;
                    }
                    self.expr_item(v, Use::Move, st, &mut work);
                    self.report = saved;
                }
                Item::Expr(e, how) => self.expr_item(e, how, st, &mut work),
            }
        }
    }

    fn expr_item(&mut self, e: u32, how: Use, st: &mut State, work: &mut Vec<Item>) {
        let ast = self.w.ast;
        let Some(kind) = ast.kind(e) else { return };
        if st.is_none() {
            return;
        }
        let span = ast.span(e);
        match kind {
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr if let Some(ids) = self.place(e) => {
                // A use beside a give-away in the same call has its E0410.
                let saved = self.report;
                if self.w.quiet_use(e) {
                    self.report = false;
                }
                self.touch(&ids, how, span, st);
                self.report = saved;
                if how != Use::Read && kind == SyntaxKind::NameExpr {
                    mark_whole(&ids, st);
                }
            }
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr
                if how == Use::Move && self.give_lent(e) => {}
            SyntaxKind::FieldExpr => {
                // A field of an owned binding read or given away: the
                // binding's own fate is unknown here.
                if how != Use::Read
                    && let Some(ids) = self.root_of_path(e)
                {
                    self.lose(&ids, st);
                    return;
                }
                // A field that is no slot, of a binding owned by its
                // fields, holds no resource: reading it is a use of the
                // binding only once all of it is given away.
                let Some(b) = ast.nodes(e).next() else { return };
                match self.key(b).filter(|&k| self.split(k)) {
                    Some(k) => {
                        let ids = self.by_bind.get(&k).cloned().unwrap_or_default();
                        // Given away whole, not finished field by field.
                        let all_gone = st.as_ref().is_some_and(|v| {
                            ids.iter().all(|&i| v.get(i).is_some_and(|s| s.whole))
                        });
                        if all_gone {
                            self.touch(&ids, Use::Read, ast.span(b), st);
                        }
                    }
                    None => work.push(Item::Expr(b, Use::Read)),
                }
            }
            SyntaxKind::ParenExpr | SyntaxKind::TryExpr => {
                if let Some(k) = ast.nodes(e).next() {
                    work.push(Item::Expr(k, how));
                }
            }
            SyntaxKind::TupleExpr | SyntaxKind::ListExpr => {
                // A list element holding a resource is E0422's.
                let how = if kind == SyntaxKind::ListExpr {
                    Use::Unpack
                } else {
                    Use::Move
                };
                for k in ast.nodes(e).collect::<Vec<_>>().into_iter().rev() {
                    work.push(Item::Expr(k, how));
                }
            }
            SyntaxKind::TodoExpr => *st = None,
            SyntaxKind::Lambda => {}
            SyntaxKind::IfExpr => self.branch_if(e, st, how),
            SyntaxKind::MatchExpr => self.branch_match(e, st, how),
            SyntaxKind::SelectExpr => self.branch_select(e, st, how),
            SyntaxKind::Block => self.block(e, st, how),
            SyntaxKind::ReturnStmt => {
                if let Some(v) = ast.nodes(e).next() {
                    self.expr(v, st, Use::Move);
                }
                self.leave(st, 0, span);
                *st = None;
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                let Some(depth) = self.loops.last().map(|l| l.depth) else {
                    *st = None;
                    return;
                };
                self.leave(st, depth, span);
                if let Some(l) = self.loops.last_mut() {
                    let into = if kind == SyntaxKind::BreakStmt {
                        &mut l.breaks
                    } else {
                        &mut l.conts
                    };
                    join(into, st);
                }
                *st = None;
            }
            SyntaxKind::AssertStmt => {
                // `assert false` traps, which abandons (rule 4, FL-2).
                if ast.nodes(e).next().is_some_and(|c| {
                    ast.kind(c) == Some(SyntaxKind::Literal)
                        && ast.tokens(c).next().is_some_and(|t| ast.text(t) == "false")
                }) {
                    work.push(Item::Abandon);
                }
                for k in ast.nodes(e).collect::<Vec<_>>().into_iter().rev() {
                    work.push(Item::Expr(k, Use::Read));
                }
            }
            SyntaxKind::CallExpr => self.call(e, st, work),
            k if k.is_type() => {}
            _ => {
                for k in ast.nodes(e).collect::<Vec<_>>().into_iter().rev() {
                    if !ast.kind(k).is_some_and(SyntaxKind::is_type) {
                        work.push(Item::Expr(k, Use::Read));
                    }
                }
            }
        }
    }

    /// Whether argument `a` of `call` gives its value away: `take`, or a
    /// constructor's argument.
    fn gives(&self, a: u32, call: u32) -> bool {
        let ast = self.w.ast;
        ast.has_keyword(a, Keyword::Take)
            || ast
                .nodes(call)
                .next()
                .is_some_and(|c| self.w.lin.ctor_callees.contains(&c))
    }

    /// A call: its receiver or callee, then its arguments left to right.
    ///
    /// The places it gives away (`take` arguments, a constructor's
    /// arguments, a `take self` receiver) are given away after every
    /// argument is read, receiver first: `f(take h, h.size())` reads first,
    /// and `h.swap_into(h)` has its E0410.
    fn call(&mut self, call: u32, st: &mut State, work: &mut Vec<Item>) {
        let ast = self.w.ast;
        work.push(Item::Done(call));
        let args: Vec<u32> = ast
            .node_of(call, SyntaxKind::ArgList)
            .map(|l| ast.nodes(l).collect())
            .unwrap_or_default();
        for &a in args.iter().rev() {
            if self.gives(a, call)
                && let Some(v) = ast
                    .nodes(a)
                    .find(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type))
                && let Some(p) = given_place(ast, v)
            {
                work.push(Item::Give(p, call));
            }
        }
        let callee = ast.nodes(call).next();
        let recv = callee
            .filter(|&c| ast.kind(c) == Some(SyntaxKind::FieldExpr))
            .and_then(|c| ast.nodes(c).next());
        let given = recv
            .filter(|r| self.w.take_receivers.contains(r))
            .and_then(|r| {
                given_place(ast, r)
                    .filter(|&p| self.place(p).is_some() || self.lent_root(p).is_some())
            });
        if let Some(p) = given {
            work.push(Item::Give(p, call));
        }
        for &a in args.iter().rev() {
            work.push(Item::Arg(a, call));
        }
        let Some(callee) = callee else {
            return;
        };
        let Some(r) = recv else {
            work.push(Item::Expr(callee, Use::Read));
            return;
        };
        if given.is_some() {
            // Given away by its queued `Give`.
            return;
        }
        let span = ast.span(r);
        if let Some(ids) = self.place(r) {
            if self.w.lin.known_receivers.contains(&r) {
                self.touch(&ids, Use::Read, span, st);
            } else {
                // A method whose receiver mode is unknown (a std type's).
                self.touch(&ids, Use::Read, span, st);
                self.lose(&ids, st);
            }
        } else if self.w.take_receivers.contains(&r)
            && let Some(ids) = self.root_of_path(r)
        {
            self.lose(&ids, st);
        } else {
            work.push(Item::Expr(r, Use::Read));
        }
    }
}

/// The place a given-away value `v` names, through parentheses: a name or
/// a field path. Anything else is walked as a value.
fn given_place(ast: Ast<'_>, v: u32) -> Option<u32> {
    let mut v = v;
    while ast.kind(v) == Some(SyntaxKind::ParenExpr) {
        v = ast.nodes(v).next()?;
    }
    matches!(
        ast.kind(v),
        Some(SyntaxKind::NameExpr | SyntaxKind::FieldExpr)
    )
    .then_some(v)
}
