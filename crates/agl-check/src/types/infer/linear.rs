//! Linearity (spec section 10): E0500, a resource whose type requires
//! finishing still held on a path that leaves its scope normally; E0501, a
//! binding used after it was given away; E0503, a lent resource finished or
//! given away. Every other resource releases itself. Deferred calls run at
//! each normal exit of their block, last first. Runs over each function and
//! closure body once the file is typed, from facts the type pass records.
//! Design notes 025 (part C) and 043.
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
use crate::types::ty::{Def, Mode, Tri, Ty};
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
    /// Calls that make a value of an interface's type from what one cannot
    /// hold: the argument has its report, so its place is not given away
    /// and need not be finished.
    pub(super) refused_makes: HashSet<u32>,
    /// Wildcard patterns with the type they match.
    pub(super) wilds: HashMap<u32, Ty>,
    /// `select`s that are the operand of `?`: their no-arm path leaves.
    pub(super) tried_selects: HashSet<u32>,
    /// Wildcards that are a whole `let _ =` pattern (E0331's).
    pub(super) let_wilds: HashSet<u32>,
    /// Wildcards already reported E0500.
    wild_seen: HashSet<u32>,
    /// Constructor patterns already reported E0500 for taking apart a
    /// `requires` value.
    taken_seen: HashSet<u32>,
    /// Spans of the bindings that have E0161.
    unused: HashSet<Span>,
    /// Spans of the values that have E0330: the temporaries under one
    /// (`make()?` in `make()?.w`) have that report (decision RS-25b).
    unused_values: HashSet<Span>,
    /// Spans of E0330 body tails that a leaving deferred call would drop
    /// once returned: their `return it` fix is for review (decision RS-28).
    dropped_tails: HashSet<Span>,
    /// Calls, `?`s and tuple literals whose value must be finished, with
    /// their type: dropped unbound, each is E0500 (decision RS-25b).
    temps: HashMap<u32, Ty>,
    /// Those already reported, or under an E0330 value.
    temp_seen: HashSet<u32>,
    /// Exit values already reported E0500 for being dropped by a leaving
    /// deferred call (decision RS-26).
    carried_seen: HashSet<u32>,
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
    /// E0400s at a `mut self` call on a resource held in a frozen binding,
    /// by receiver: emitted unless the binding owns it (spec section 10,
    /// rule 8; decision RS-14).
    pub(super) held_mut: HashMap<u32, Diagnostic>,
    /// Receivers of those calls whose root is owned.
    owned_mut: HashSet<u32>,
    /// Receivers of those calls whose root is lent here, with the message
    /// that says why and the fix that owns it, when there is one: a
    /// capture a scoped literal only uses, or a part of a lent value.
    held_why: HashMap<u32, (String, Option<Fix>)>,
    /// Callees (`io.group`, `g.spawn`, …) whose literal argument may use a
    /// surrounding resource, and whether the callee is `spawn`.
    pub(super) scoped_callees: HashMap<u32, bool>,
    /// Those of them whose literal may capture a `Task` too: `Io.within`
    /// and `Io.shielded` (decision TK-27).
    pub(super) task_callees: HashSet<u32>,
    /// The (literal, binding) pairs where a `within` or `shielded` literal
    /// captures a surrounding `Task` and the capture check accepted it. A
    /// task capture it rejected is not a use the literal gives away.
    pub(super) task_caps: HashSet<(u32, usize)>,
    /// The literals written as their argument that use one, likewise.
    pub(super) scoped: HashMap<u32, bool>,
    /// The bindings each scoped literal gives away on some path.
    takes: HashMap<u32, HashSet<usize>>,
    /// Bindings a closure captures with E0421 (or beside a callee that did
    /// not resolve): that is their error, so no E0500 or E0501 as well.
    pub(super) capture_errs: HashSet<usize>,
    /// The field paths each body of a std `update` captures out of a
    /// resource: read where the closure is made (decision UP-5).
    pub(super) captured_paths: HashMap<u32, Vec<u32>>,
    /// The names those paths start at.
    pub(super) captured_names: HashSet<u32>,
    /// The places an update's base names, by root name, each with the value
    /// taken from it (`c` and `c?`). When that value holds a resource the
    /// update has a report, so nothing follows it: the place is neither used
    /// nor given away, nor captured, and need not be finished (decision
    /// RU-3).
    pub(super) bases: HashMap<u32, (u32, u32)>,
}

/// One path's knowledge of one owned binding.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Slot {
    live: bool,
    gone: Option<Span>,
    lost: bool,
    /// Its whole binding was given away (`let q = p`), not this field.
    whole: bool,
    /// The `select` whose cancelled path keeps it held, when an arm that
    /// goes on gives it away (DOC-SPEC 11 select rule 8, decision SEL-7).
    cancel: Option<Span>,
}

impl Slot {
    fn join(&mut self, o: &Slot) {
        self.live |= o.live;
        self.lost |= o.lost;
        self.whole |= o.whole;
        if self.gone.is_none() {
            self.gone = o.gone;
        }
        if self.cancel.is_none() {
            self.cancel = o.cancel;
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

/// How deep a nested record's fields are split; deeper ones are owned whole.
const MAX_NEST: usize = 8;

/// How many slots one binding's nested records are split into at most.
const MAX_SLOTS: usize = 64;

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
    /// The binding it belongs to.
    key: usize,
    name: String,
    span: Span,
    /// Its type, for messages.
    ty: Ty,
    /// It must be finished on every normal exit (E0500): its type holds
    /// one that declares `requires`. Any other resource releases itself,
    /// and a task is its group's.
    must: bool,
    /// Its binding already has E0161, or it is the base of an update that
    /// has a report: no E0500.
    quiet: bool,
    /// The binding it belongs to (its first slot), and that binding's
    /// name: E0500 and E0501 are reported once per binding.
    group: usize,
    whole: String,
    /// When its type declares `requires` and it is held whole, the slots
    /// of its resource fields (`i.w`): outside its own named methods it is
    /// finished by one of them, not field by field, so giving one away
    /// leaves the value held (decisions RS-12, RS-25).
    fields: Vec<usize>,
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
    /// The lent value a pattern part came from (`o` for `Some(c)`).
    of: Option<String>,
    /// The parameter its fix takes with `take` instead, and the edit: its
    /// own, or the one of the lent value a pattern part came from.
    fix: Option<(String, Edit)>,
}

/// One block's bindings (slot indices) and its `defer`red calls, in order.
#[derive(Default)]
struct Scope {
    slots: Vec<usize>,
    defers: Vec<u32>,
}

/// The value an exit carries out while its deferred calls run, when it
/// holds a resource that must be finished.
#[derive(Clone)]
struct Carried {
    /// The value node.
    node: u32,
    /// The groups of the live slots given away into it.
    groups: Vec<usize>,
    /// The span of the E0330 on a body tail carried only as its `return
    /// it` fix would make it: a leaving deferred call marks that fix for
    /// review and reports nothing (decision RS-28).
    unused_tail: Option<Span>,
}

/// A loop being walked: the scope depth of its body and the paths that
/// leave it.
struct Loop {
    /// The loop's node, which a `break` or `continue` names as its target.
    node: u32,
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
    /// The field slots, by binding and field path (`a`, `inner.a`).
    parts: HashMap<(usize, String), usize>,
    /// The slots under each field of a binding that is itself owned by its
    /// fields (`inner` of `self.inner.a`), by binding and field path.
    groups: HashMap<(usize, String), Vec<usize>>,
    /// The bindings owned by their fields.
    split: HashSet<usize>,
    scopes: Vec<Scope>,
    /// The deferred calls running at an exit, innermost last: each is the
    /// scope whose call runs and the scope depth at the exit. The scopes
    /// in between are being left, so a deferred call that itself leaves
    /// runs none of their calls again. A use of a given-away binding while
    /// one runs is reported as the deferred call's.
    exiting: Vec<(usize, usize)>,
    /// The values of the exits whose deferred calls are running: each is
    /// the index into `exiting` of those calls, and what the value carries.
    /// A call there that is left replaces the exit, so its value is dropped
    /// (decisions ST-14, RS-26).
    carrying: Vec<(usize, Option<Carried>)>,
    /// The surrounding bindings this scoped literal's walk owns.
    captured: HashSet<usize>,
    /// In the silent walk that finds what a scoped literal takes: every
    /// capture is owned, and the bindings given away on some path.
    moved: Option<HashSet<usize>>,
    loops: Vec<Loop>,
    /// The function or literal this walk is of.
    func: u32,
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
            .filter(|d| d.code == "name-binding-unused")
            .map(|d| d.span)
            .collect();
        self.lin.unused_values = self
            .out
            .iter()
            .filter(|d| matches!(d.code, "call-value-unused" | "call-return-missing"))
            .map(|d| d.span)
            .collect();
        let ast = self.ast;
        let temps: HashMap<u32, Ty> = self
            .node_tys
            .iter()
            .filter(|(n, _)| {
                matches!(
                    ast.kind(*n),
                    Some(SyntaxKind::CallExpr | SyntaxKind::TryExpr | SyntaxKind::TupleExpr)
                )
            })
            .filter_map(|(n, t)| {
                let t = self.tab.resolve(t);
                ((self.env.holds_required(&t) == Tri::Yes && !self.env.misplaced_required(&t, 0))
                    || self.maybe_holds(&t) == Some(true))
                .then_some((*n, t))
            })
            .collect();
        self.lin.temps = temps;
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
            Flow::new(self, None).function(f);
        }
        let mut held: Vec<(u32, Diagnostic)> =
            std::mem::take(&mut self.lin.held_mut).into_iter().collect();
        held.sort_unstable_by_key(|(r, _)| *r);
        for (r, mut d) in held {
            if self.lin.owned_mut.contains(&r) {
                continue;
            }
            if let Some((message, fix)) = self.lin.held_why.remove(&r) {
                // Says how to change it itself.
                self.copied.remove(&d.span);
                d.message = message;
                d.fixes.extend(fix);
            }
            self.out.push(d);
        }
        // An unused resource binding keeps E0161 alone (FL-6), but its fix
        // to `_` would drop the resource: the writer reviews it.
        for d in self.out.iter_mut() {
            if (d.code == "name-binding-unused" && self.lin.owned.contains(&d.span))
                || (d.code == "call-return-missing" && self.lin.dropped_tails.contains(&d.span))
            {
                for f in &mut d.fixes {
                    f.applicability = Applicability::Review;
                }
            }
        }
    }
}

impl<'r, 'e, 'a> Flow<'r, 'e, 'a> {
    /// A walk that reports, or with `moved` a silent one that collects what
    /// is given away.
    fn new(w: &'r mut Walk<'e, 'a>, moved: Option<HashSet<usize>>) -> Self {
        Flow {
            w,
            slots: Vec::new(),
            by_bind: HashMap::new(),
            parts: HashMap::new(),
            groups: HashMap::new(),
            split: HashSet::new(),
            scopes: Vec::new(),
            exiting: Vec::new(),
            carrying: Vec::new(),
            captured: HashSet::new(),
            report: moved.is_none(),
            moved,
            loops: Vec::new(),
            func: 0,
            reported: HashSet::new(),
            lent: HashMap::new(),
            lent_seen: HashSet::new(),
        }
    }
}

impl Flow<'_, '_, '_> {
    /// The surrounding resources and tasks scoped literal `l` uses (spec
    /// section 10, rule 7): each binding's key, its first use in `l`, and
    /// its type.
    fn captures_of(&self, l: u32) -> Vec<(usize, u32, Ty)> {
        let ast = self.w.ast;
        let within = ast.span(l);
        let mut out: Vec<(usize, u32, Ty)> = Vec::new();
        for ev in ast.tree().preorder_from(l) {
            let WalkEvent::Enter(n) = ev else { continue };
            if ast.kind(n) != Some(SyntaxKind::NameExpr) || self.refused_base(n).is_some() {
                continue;
            }
            let found = if ast.has_keyword(n, Keyword::SelfValue) {
                self.w.lin.place_tys.get(&n).map(|t| (SELF, t.clone()))
            } else {
                self.w.res.captures.get(&n).and_then(|&(id, outer)| {
                    let o = ast.span(outer);
                    // Bound outside `l`: its capturing closure holds `l`.
                    (o.start <= within.start && within.end <= o.end)
                        .then(|| (id, self.w.bindings.get(&id).cloned().unwrap_or(Ty::Unknown)))
                })
            };
            let Some((id, t)) = found else { continue };
            if out.iter().any(|(k, _, _)| *k == id) {
                continue;
            }
            let t = self.w.tab.resolve(&t);
            // A captured `Task` follows rule 7 too (decision BK-47), where
            // the capture check accepted it: a rejected one has its error.
            let task = super::capture::is_task(&t) && self.w.lin.task_caps.contains(&(l, id));
            if task || self.w.holds_or_may(&t, false) {
                out.push((id, n, t));
            }
        }
        out
    }

    /// The surrounding bindings scoped literal `l` gives away on some
    /// path: all it uses for `spawn`, whose task takes them; for the others,
    /// what a silent walk of it, owning every capture, sees given away.
    fn takes(&mut self, l: u32) -> HashSet<usize> {
        if self.w.lin.scoped.get(&l) == Some(&true) {
            return self.captures_of(l).into_iter().map(|(k, _, _)| k).collect();
        }
        if let Some(t) = self.w.lin.takes.get(&l) {
            return t.clone();
        }
        let mut flow = Flow::new(&mut *self.w, Some(HashSet::new()));
        flow.function(l);
        let t = flow.moved.take().unwrap_or_default();
        self.w.lin.takes.insert(l, t.clone());
        t
    }

    /// A scoped literal `l` met where it runs: each surrounding resource it
    /// takes is given away there, and one it only uses is lent for the call
    /// (spec section 10, rule 7). A lent one it takes is E0503.
    fn scoped_literal(&mut self, l: u32, st: &mut State) {
        self.captured_bases(l);
        let caps = self.captures_of(l);
        if caps.is_empty() {
            return;
        }
        let takes = self.takes(l);
        for (id, u, _) in caps {
            let how = if takes.contains(&id) {
                Use::Move
            } else {
                Use::Read
            };
            if how == Use::Move {
                let taken = self.w.facts.lambda_takes.entry(l).or_default();
                if !taken.contains(&id) {
                    taken.push(id);
                }
            }
            if let Some(ids) = self.by_bind.get(&id).cloned() {
                self.touch(&ids, how, u, st);
                if how != Use::Read {
                    mark_whole(&ids, st);
                }
            } else if how == Use::Move && self.lent.contains_key(&id) {
                self.give_lent_at(id, u);
            }
        }
    }

    fn function(&mut self, f: u32) {
        let ast = self.w.ast;
        self.func = f;
        let Some(body) = ast.node_of(f, SyntaxKind::Block) else {
            return;
        };
        let (receiver, valued) = match ast.kind(f) {
            Some(SyntaxKind::FnDecl) => self.w.lin.fns.get(&f).cloned().unwrap_or((None, false)),
            _ => (None, true),
        };
        let mut st: State = Some(Vec::new());
        self.scopes.push(Scope::default());
        // Parameters given with `take`, and `self`'s resource fields in a
        // `take self` method.
        let list = ast
            .node_of(f, SyntaxKind::ParamList)
            .or_else(|| ast.node_of(f, SyntaxKind::LamParamList));
        for p in list.into_iter().flat_map(|l| ast.nodes(l)) {
            if ast.has_keyword(p, Keyword::SelfValue) {
                match &receiver {
                    Some((Mode::Take, t)) => {
                        let name = ast.lower(f).map(|k| ast.text(k)).unwrap_or_default();
                        self.self_fields(p, t, name, &mut st);
                    }
                    Some((_, t)) if self.w.env.holds_linear(t) == Tri::Yes => {
                        let fix = Edit {
                            span: ast.span(p),
                            replace: "take self".to_string(),
                        };
                        self.lent.insert(
                            SELF,
                            Lent {
                                name: "self".to_string(),
                                of: None,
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
        // A scoped literal owns the surrounding resources it takes.
        if self.w.lin.scoped.contains_key(&f) {
            let takes = if self.moved.is_some() {
                None
            } else {
                Some(self.takes(f))
            };
            for (id, u, t) in self.captures_of(f) {
                if takes.as_ref().is_some_and(|k| !k.contains(&id)) {
                    continue;
                }
                let name = if id == SELF {
                    "self".to_string()
                } else {
                    ast.lower(u)
                        .map(|k| ast.text(k).to_string())
                        .unwrap_or_default()
                };
                self.captured.insert(id);
                self.own_value(id, name, ast.span(u), t, &mut st);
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
    ///
    /// A `take self` method of a type that declares `requires`, other than
    /// one it names, holds `self` whole: it must call a named method,
    /// return `self` or give it away (decision RS-12).
    fn self_fields(&mut self, p: u32, t: &Ty, method: &str, st: &mut State) {
        let t = self.w.tab.resolve(t);
        if self.w.env.holds_resource(&t) != Tri::Yes || self.w.env.foreign(&t) {
            return;
        }
        if let Some(names) = self.w.env.requires_names(&t)
            && !names.iter().any(|n| n == method)
        {
            let span = self.w.ast.span(p);
            self.own(SELF, "self".to_string(), span, t, st);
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
        self.own_as(SELF, "self".to_string(), span, t, true, st);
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
        if !stored && !self.w.holds_or_may(&t, true) {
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
        self.own_value(id, name, span, t, st);
    }

    /// [`Self::own`], where a value of a type parameter that may stand
    /// for a resource is owned as one, to finish when its parameter sits
    /// in a type that declares `requires` (decision SL-38b).
    fn own_value(&mut self, key: usize, name: String, span: Span, t: Ty, st: &mut State) {
        let must = self.w.maybe_holds(&t) == Some(true);
        self.own(key, name, span, t, st);
        if must {
            self.w.lin.owned.insert(span);
            for &i in self.by_bind.get(&key).into_iter().flatten() {
                if let Some(o) = self.slots.get_mut(i) {
                    o.must = true;
                }
            }
        }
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
        // A task is lent too: only its owner joins or cancels it (decision
        // RS-19). One that may be a resource is lent as one (SL-38b).
        if !self.w.holds_or_may(&t, true) {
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
        self.lent.insert(
            id,
            Lent {
                name,
                of: None,
                fix,
            },
        );
    }

    /// Records the bindings pattern `p` introduces as lent: the parts of a
    /// lent value (`match m { Some(h) => … }` with `m` lent).
    fn lend_pattern(&mut self, p: u32, from: usize) {
        let ast = self.w.ast;
        let fix = self.lent.get(&from).and_then(|l| l.fix.clone());
        let of = self
            .lent
            .get(&from)
            .map(|l| l.of.clone().unwrap_or_else(|| l.name.clone()));
        let mut work = vec![p];
        while let Some(q) = work.pop() {
            match ast.kind(q) {
                Some(SyntaxKind::BindPat | SyntaxKind::IsPat) => {
                    if let Some(&id) = self.w.res.binds.get(&q)
                        && let Some(tok) = ast.lower(q)
                    {
                        let name = ast.text(tok).to_string();
                        let fix = fix.clone();
                        let of = of.clone();
                        self.lent.insert(id, Lent { name, of, fix });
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
        self.give_lent_at(k, e)
    }

    /// [`Self::give_lent`] for place `e` rooted at lent binding `k`.
    fn give_lent_at(&mut self, k: usize, e: u32) -> bool {
        let Some(t) = self.w.lin.place_tys.get(&e).map(|t| self.w.tab.resolve(t)) else {
            return false;
        };
        if !self.w.holds_or_may(&t, true) {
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
            "resource-loan-consumed",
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
        self.own_as(key, name, span, t, false, st);
    }

    /// [`Self::own`]; `inside` is `self` in a `take self` method, which
    /// finishes its type by finishing each resource field, whether or not
    /// the type declares `requires` (spec section 10).
    fn own_as(
        &mut self,
        key: usize,
        name: String,
        span: Span,
        t: Ty,
        inside: bool,
        st: &mut State,
    ) {
        let quiet = self.w.lin.unused.contains(&span);
        let linear = self.w.env.holds_linear(&t) == Tri::Yes;
        // A value held where it cannot be finished has its own E0422 or
        // E0506 at the type argument, so it is not held to E0500 too.
        let must =
            self.w.env.holds_required(&t) == Tri::Yes && !self.w.env.misplaced_required(&t, 0);
        // A type that declares `requires` is finished whole: finishing its
        // fields one by one is not finishing it.
        let whole_only = !inside && self.w.env.requires_names(&t).is_some();
        let fields: Vec<(String, Ty)> = if linear && !self.w.env.foreign(&t) && !whole_only {
            self.resource_fields(&t)
        } else {
            Vec::new()
        };
        if must {
            self.w.lin.owned.insert(span);
        }
        let mut ids = Vec::new();
        let group = self.slots.len();
        if fields.is_empty() {
            let i = self.slots.len();
            ids.push(i);
            let held = linear && whole_only && !self.w.env.foreign(&t);
            let parts = if held {
                self.resource_fields(&t)
            } else {
                Vec::new()
            };
            self.slots.push(Owned {
                key,
                name: name.clone(),
                span,
                ty: t,
                must,
                quiet,
                group,
                whole: name.clone(),
                fields: Vec::new(),
            });
            self.whole_fields(i, key, None, parts, &mut ids);
        } else {
            self.split.insert(key);
            // Fields still to place, with their path; a nested record owned
            // by its fields is placed field by field, and its path is a
            // group of the slots under it.
            // Each field's path, type, depth, and whether it may have to be
            // finished: a nested record declares no `requires`, so one of
            // its fields that must be finished is its own E0506 (RS-11).
            let mut work: Vec<(String, Ty, usize, bool)> = fields
                .into_iter()
                .rev()
                .map(|(f, ft)| (f, ft, 0, true))
                .collect();
            // The groups whose fields are still being placed: each one's
            // path, its first slot, and the stack's length below its fields.
            // Slots are placed depth first, so a group holds the slots
            // placed from its first until the stack drops back to there.
            let mut open: Vec<(String, usize, usize)> = Vec::new();
            loop {
                while let Some((_, _, below)) = open.last()
                    && work.len() <= *below
                {
                    if let Some((path, first, _)) = open.pop() {
                        self.groups
                            .insert((key, path), (first..self.slots.len()).collect());
                    }
                }
                let Some((path, ft, depth, may_must)) = work.pop() else {
                    break;
                };
                let nested = if depth < MAX_NEST && self.splits_nested(&ft) {
                    self.resource_fields(&ft)
                } else {
                    Vec::new()
                };
                // The slots placed and still to place stay within
                // `MAX_SLOTS`: a wide or self-nesting record is split only
                // that far, and the rest is owned whole.
                let planned = self.slots.len() - group + work.len() + nested.len();
                if !nested.is_empty() && planned <= MAX_SLOTS {
                    open.push((path.clone(), self.slots.len(), work.len()));
                    for (f, t) in nested.into_iter().rev() {
                        work.push((format!("{path}.{f}"), t, depth + 1, false));
                    }
                    continue;
                }
                let i = self.slots.len();
                self.parts.insert((key, path.clone()), i);
                ids.push(i);
                // A type that declares no `requires` has E0506 when a
                // field must be finished: its fields are not reported again.
                let must = must && may_must && self.w.env.holds_required(&ft) == Tri::Yes;
                // A field whose type declares `requires` is held whole.
                let finished_whole =
                    self.w.env.requires_names(&ft).is_some() && !self.w.env.foreign(&ft);
                let parts = if finished_whole {
                    self.resource_fields(&ft)
                } else {
                    Vec::new()
                };
                self.slots.push(Owned {
                    key,
                    name: format!("{name}.{path}"),
                    span,
                    ty: ft,
                    must,
                    quiet,
                    group,
                    whole: name.clone(),
                    fields: Vec::new(),
                });
                self.whole_fields(i, key, Some(&path), parts, &mut ids);
            }
        }
        for &i in &ids {
            self.start(i, st);
        }
        self.by_bind.insert(key, ids);
    }

    /// The fields of record type `t` that hold a resource.
    fn resource_fields(&self, t: &Ty) -> Vec<(String, Ty)> {
        self.w
            .env
            .fields(t)
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, ft)| self.w.env.holds_linear(ft) == Tri::Yes)
            .collect()
    }

    /// Adds a slot for each of `fields`, the resource fields of slot `i`,
    /// a value of binding `key` at field path `path` held whole: they track
    /// a field given away while the value stays held (decision RS-25).
    /// They are never finished themselves.
    fn whole_fields(
        &mut self,
        i: usize,
        key: usize,
        path: Option<&str>,
        fields: Vec<(String, Ty)>,
        ids: &mut Vec<usize>,
    ) {
        let Some(o) = self.slots.get(i) else { return };
        let (base, span, quiet, group, whole) =
            (o.name.clone(), o.span, o.quiet, o.group, o.whole.clone());
        let mut subs = Vec::new();
        for (f, ft) in fields {
            let at = self.slots.len();
            let p = path.map_or_else(|| f.clone(), |p| format!("{p}.{f}"));
            self.parts.insert((key, p), at);
            self.slots.push(Owned {
                key,
                name: format!("{base}.{f}"),
                span,
                ty: ft,
                must: false,
                quiet,
                group,
                whole: whole.clone(),
                fields: Vec::new(),
            });
            subs.push(at);
        }
        ids.extend(&subs);
        if let Some(o) = self.slots.get_mut(i) {
            o.fields = subs;
        }
    }

    /// Whether a field of type `t` is owned by its own fields too: a
    /// package record resource type that declares no `requires`, since one
    /// that does is finished whole by its own method (decision RS-12).
    fn splits_nested(&self, t: &Ty) -> bool {
        matches!(t, Ty::Named(Def::Pkg { .. }, _))
            && !self.w.env.foreign(t)
            && self.w.env.requires_names(t).is_none()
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
            sc.slots.push(i);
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
        // Any other resource releases itself where it is dropped.
        if self.w.env.holds_required(&t) != Tri::Yes || self.w.env.misplaced_required(&t, 0) {
            return;
        }
        self.w.lin.wild_seen.insert(p);
        let message = if self.w.ast.kind(p) == Some(SyntaxKind::RestPat) {
            "this `..` skips a field that holds a resource that must be finished, dropping it unfinished: name the field, then finish it or give it away".to_string()
        } else {
            let tn = self.w.name_of(&t);
            format!(
                "this `_` drops a resource (`{tn}`) that must be finished: bind it, then finish it or give it away"
            )
        };
        self.w
            .error("resource-value-not-finished", self.w.ast.span(p), message);
    }

    /// E0500 when `v`, through parentheses, is a call, a `?` or a tuple
    /// literal whose value must be finished, read where it stands and so
    /// dropped at the end of its statement unbound (spec section 10, rule
    /// 4; decision RS-25b): a read receiver, a read argument or the base
    /// of a field read. A value of a type parameter that may stand for one
    /// to finish counts (SL-38b). Once per value. Beside an E0422 at the
    /// call, it is a second cause (STB-3).
    fn drop_temp(&mut self, v: u32) {
        let ast = self.w.ast;
        let mut v = v;
        while ast.kind(v) == Some(SyntaxKind::ParenExpr) {
            match ast.nodes(v).next() {
                Some(k) => v = k,
                None => return,
            }
        }
        let Some(t) = self.w.lin.temps.get(&v) else {
            return;
        };
        if !self.report || !self.w.lin.temp_seen.insert(v) {
            return;
        }
        let tn = self.w.name_of(t);
        let (what, how) = match t {
            Ty::Named(Def::Prelude("Option" | "Result"), _) | Ty::Tuple(_) => {
                ("holds a value that ", "finish what it holds, ".to_string())
            }
            // A type parameter's value has no method here.
            Ty::Param(_) => ("", String::new()),
            _ => {
                let ms: Vec<String> = (self.w.env.requires_names(t).unwrap_or_default().iter())
                    .map(|m| format!("`{m}`"))
                    .collect();
                ("", format!("finish it with {}, ", ms.join(" or ")))
            }
        };
        self.w.error(
            "resource-value-not-finished",
            ast.span(v),
            format!(
                "this `{tn}` {what}must be finished, and is dropped unfinished at the end of its statement: bind it with `let`, then {how}return it, or pass it on with `take`"
            ),
        );
    }

    /// Marks the temporaries under value `e`, which has E0330, through
    /// field reads, `?` and parentheses: that report is theirs.
    fn quiet_unused(&mut self, e: u32) {
        let ast = self.w.ast;
        let mut v = e;
        loop {
            self.w.lin.temp_seen.insert(v);
            match ast.kind(v) {
                Some(SyntaxKind::FieldExpr | SyntaxKind::TryExpr | SyntaxKind::ParenExpr) => {
                    match ast.nodes(v).next() {
                        Some(k) => v = k,
                        None => return,
                    }
                }
                _ => return,
            }
        }
    }

    /// E0500 at the first constructor pattern in `p`, outermost first,
    /// that takes apart a value whose type declares `requires`, when the
    /// value `v` that `p` matches is owned: outside its own named methods
    /// that does not finish it, and the pattern consumes it, so it is
    /// certain at once (decisions RS-12, RS-25). `p` itself is not judged
    /// when it matches `self` in a named method of its own type. Returns
    /// whether it reported: the arms of one `match` take one value apart,
    /// so the first report is its one.
    fn taken_apart(&mut self, v: u32, p: u32, st: &State) -> bool {
        let ast = self.w.ast;
        if !self.report || !self.owned_value(Some(v)) {
            return false;
        }
        let place = given_place(ast, v);
        let slot = place
            .and_then(|e| self.place(e))
            .and_then(|ids| ids.first().copied());
        // A value already given away is E0501's; one with its own error
        // reports nothing more.
        if let Some(i) = slot {
            let live = st
                .as_ref()
                .and_then(|s| s.get(i))
                .is_some_and(|s| s.live && s.gone.is_none());
            let Some(o) = self.slots.get(i) else {
                return false;
            };
            if !live
                || o.quiet
                || self.reported.contains(&o.group)
                || self.w.lin.capture_errs.contains(&o.key)
            {
                return false;
            }
        }
        let own_self = place.is_some_and(|e| ast.has_keyword(e, Keyword::SelfValue))
            && match self.w.lin.fns.get(&self.func) {
                Some((Some((Mode::Take, t)), _)) => {
                    let method = ast.lower(self.func).map(|k| ast.text(k));
                    self.w
                        .env
                        .requires_names(&self.w.tab.resolve(t))
                        .is_some_and(|ms| method.is_some_and(|m| ms.iter().any(|x| x == m)))
                }
                _ => false,
            };
        let mut work = vec![p];
        let mut hit = None;
        while let Some(q) = work.pop() {
            let judged = q != p || !own_self;
            if judged
                && ast.kind(q) == Some(SyntaxKind::CtorPat)
                && !self.w.lin.taken_seen.contains(&q)
                && ast.node_of(q, SyntaxKind::SubPatList).is_some()
                && let Some((_, c)) = self.w.pattern_ctor(q)
                && let Some(ms) = self.w.env.requires_names(&c.owner)
            {
                hit = Some((q, c.owner, ms));
                break;
            }
            let kids: Vec<u32> = ast
                .nodes(q)
                .filter(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type))
                .collect();
            work.extend(kids.into_iter().rev());
        }
        let Some((q, owner, ms)) = hit else {
            return false;
        };
        self.w.lin.taken_seen.insert(q);
        let tn = self.w.name_of(&owner);
        let ms: Vec<String> = ms.iter().map(|m| format!("`{m}`")).collect();
        let ms = ms.join(" or ");
        let named = place.filter(|_| q == p).and_then(|e| self.place_name(e));
        let message = match named {
            Some(name) => format!(
                "`{name}` (`{tn}`) is a `requires` value, so taking it apart with a pattern does not finish it: finish it whole with {ms}"
            ),
            None => format!(
                "this pattern takes apart a value of type `{tn}`, which declares `requires`, and that does not finish it: finish it whole with {ms}"
            ),
        };
        // The value it matches has this one error.
        if let Some(o) = slot.and_then(|i| self.slots.get(i)) {
            self.reported.insert(o.group);
        }
        self.w
            .error("resource-value-not-finished", ast.span(q), message);
        true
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
        for i in self
            .scopes
            .iter()
            .skip(from)
            .flat_map(|sc| &sc.slots)
            .copied()
        {
            let Some(o) = self.slots.get(i) else { continue };
            if !v.get(i).is_some_and(|s| s.live)
                || !o.must
                || o.quiet
                || self.reported.contains(&o.group)
                || self.w.lin.capture_errs.contains(&o.key)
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
            // One value held whole whose field was given away (RS-25): the
            // first such give-away, and the field. Several held names keep
            // the binding's span and the list message.
            let by_field = match held.as_slice() {
                [_] => o.fields.iter().find_map(|&k| {
                    let at = v.get(k)?.gone?;
                    let f = self.slots.get(k)?.name.strip_prefix(&o.name)?;
                    Some((at, f.trim_start_matches('.').to_string()))
                }),
                _ => None,
            };
            let (message, still) = if let [one] = names.as_slice()
                && let Some((_, f)) = &by_field
            {
                let tn = self.w.name_of(&o.ty);
                let ms: Vec<String> = self
                    .w
                    .env
                    .requires_names(&o.ty)
                    .unwrap_or_default()
                    .iter()
                    .map(|m| format!("`{m}`"))
                    .collect();
                (
                    format!(
                        "{one} (`{tn}`) is a `requires` value, so giving away its field `{f}` does not finish it: finish it whole with {}",
                        ms.join(" or ")
                    ),
                    format!("{one} is still held when this path leaves"),
                )
            } else if let [one] = names.as_slice() {
                let tn = self.w.name_of(&o.ty);
                // A type that lists its finishing methods is told which.
                let how = match self.w.env.requires_names(&o.ty) {
                    // A holder has no method of its own: what it holds is
                    // finished (spec section 10, rule 4).
                    _ if matches!(o.ty, Ty::Named(Def::Prelude("Option" | "Result"), _)) => {
                        "finish what it holds in a `match`, return it, or pass it on with `take`".to_string()
                    }
                    _ if matches!(o.ty, Ty::Tuple(_)) => {
                        "take it apart with `let` and finish each element, return it, or pass it on with `take`".to_string()
                    }
                    // A type parameter's value has no method here (SL-38b).
                    _ if matches!(o.ty, Ty::Param(_)) => {
                        "return it, or pass it on with `take`".to_string()
                    }
                    Some(ms) if !ms.is_empty() => {
                        let ms: Vec<String> = ms.iter().map(|m| format!("`{m}`")).collect();
                        format!(
                            "finish it with {} or `defer` that call, return it, or pass it on with `take`",
                            ms.join(" or ")
                        )
                    }
                    _ => "finish it with a `take self` method or `defer` one, return it, or pass it on with `take`".to_string(),
                };
                (
                    format!(
                        "{one} (`{tn}`) must be finished on every path that leaves normally, and is not: {how}"
                    ),
                    format!("{one} is still held when this path leaves"),
                )
            } else {
                let list = names.join(", ");
                (
                    format!(
                        "{list} must be finished on every path that leaves normally, and are not: finish each, or pass `{}` on with `take`",
                        o.whole
                    ),
                    format!("{list} are still held when this path leaves"),
                )
            };
            let span = by_field.map_or(o.span, |(at, _)| at);
            let mut d = Diagnostic::error("resource-value-not-finished", span, message);
            d.related.push(Related {
                span: at,
                message: still,
            });
            // Held only because a `select` was cancelled (SEL-7).
            let cancelled: Vec<(Span, &String)> = (held.iter().zip(&names))
                .filter_map(|(&i, n)| Some((v.get(i)?.cancel?, n)))
                .collect();
            if let Some(&(sel, _)) = cancelled.first() {
                let list: Vec<&str> = cancelled.iter().map(|(_, n)| n.as_str()).collect();
                let is = if list.len() == 1 { "is" } else { "are" };
                d.related.push(Related {
                    span: sel,
                    message: format!(
                        "if this `select` is cancelled, no arm runs and {} {is} still held",
                        list.join(", ")
                    ),
                });
            }
            self.w.out.push(d);
        }
    }

    /// Runs the deferred calls of scopes `from..` as a path leaves them
    /// normally: innermost scope first, and in each the last `defer` first
    /// (spec section 10, "Defer"). Each is walked as the call it is, with
    /// its arguments read at the exit (decision RS-17).
    ///
    /// A deferred call that itself leaves (`defer f(if c { return 1 } else
    /// { 2 })`) ends its own block: the calls deferred before it there, and
    /// those of the blocks already being left, do not run. The blocks
    /// outside them run theirs, out to where the flow goes (decision
    /// ST-14). That path then goes no further, so the calls after it here
    /// see no state.
    fn run_defers(&mut self, st: &mut State, from: usize) {
        let top = self.scopes.len();
        let calls: Vec<(usize, u32)> = (from..top)
            .rev()
            .filter(|&i| !self.exiting.iter().any(|&(k, t)| k <= i && i < t))
            .filter_map(|i| self.scopes.get(i).map(|sc| (i, sc)))
            .flat_map(|(i, sc)| sc.defers.iter().rev().map(move |&c| (i, c)))
            .collect();
        for (i, c) in calls {
            self.exiting.push((i, top));
            self.expr(c, st, Use::Read);
            self.exiting.pop();
        }
    }

    /// [`Self::run_defers`] for an exit whose value `carried` is, from
    /// [`Self::carries`].
    fn run_defers_carrying(&mut self, st: &mut State, from: usize, carried: Option<Carried>) {
        self.carrying.push((self.exiting.len(), carried));
        self.run_defers(st, from);
        self.carrying.pop();
    }

    /// What exit value `v` carries out, decided from its syntax after it is
    /// walked (decision RS-26): the slots that must be finished that it
    /// names, through tuples, `Some`, `Ok`, `Err` and the value branches of
    /// an `if`, `match` or block, and any call or `?` there whose value
    /// must be finished. `before` is the state and slot count before the
    /// walk: a slot counts when it was live then or was made by the walk
    /// (a `let` in a branch block, an arm's binding), and its binding has
    /// no report. `None` when it carries neither. A body tail with E0330
    /// (on `v` or a parenthesis around it) is read as the `return` its fix
    /// would make it, and marked `unused_tail` (decision RS-28).
    fn carries(&self, v: u32, before: &(State, usize)) -> Option<Carried> {
        let ast = self.w.ast;
        let (st, made) = before;
        let held = st.as_ref()?;
        // The value itself, for the report's span and type.
        let unused = |e: u32| self.w.lin.unused_values.contains(&ast.span(e));
        let mut v = v;
        let mut tail = unused(v).then(|| ast.span(v));
        while matches!(
            ast.kind(v),
            Some(SyntaxKind::ParenExpr | SyntaxKind::ExprStmt)
        ) {
            v = ast.nodes(v).next()?;
            tail = tail.or_else(|| unused(v).then(|| ast.span(v)));
        }
        let mut groups: Vec<usize> = Vec::new();
        let mut found = false;
        let mut work = vec![v];
        while let Some(e) = work.pop() {
            let Some(kind) = ast.kind(e) else { continue };
            // A value with E0330 has that report.
            if e != v && unused(e) {
                continue;
            }
            let kids = || {
                ast.nodes(e)
                    .filter(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type))
            };
            match kind {
                SyntaxKind::ParenExpr | SyntaxKind::TupleExpr | SyntaxKind::ExprStmt => {
                    work.extend(kids());
                }
                SyntaxKind::NameExpr | SyntaxKind::FieldExpr if let Some(ids) = self.place(e) => {
                    for i in ids {
                        let Some(o) = self.slots.get(i) else { continue };
                        if (i >= *made || held.get(i).is_some_and(|s| s.live))
                            && o.must
                            && !o.quiet
                            && !self.reported.contains(&o.group)
                            && !self.w.lin.capture_errs.contains(&o.key)
                        {
                            found = true;
                            if !groups.contains(&o.group) {
                                groups.push(o.group);
                            }
                        }
                    }
                }
                SyntaxKind::CallExpr if self.wraps(e) => {
                    let args = ast.node_of(e, SyntaxKind::ArgList);
                    for a in args.into_iter().flat_map(|l| ast.nodes(l)) {
                        work.extend(
                            ast.nodes(a)
                                .find(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type)),
                        );
                    }
                }
                SyntaxKind::IfExpr => work.extend(kids().skip(1)),
                SyntaxKind::MatchExpr => {
                    for arm in kids().filter(|&a| ast.kind(a) == Some(SyntaxKind::MatchArm)) {
                        work.extend(ast.nodes(arm).nth(1));
                    }
                }
                // `return select { … }?`: the arms' values are the exit's
                // (`check/1618-select-defer-leaves-drops`). Without `?` the
                // cancelled path keeps what an arm gives away, E0500 first.
                SyntaxKind::SelectExpr => {
                    for arm in kids().filter(|&a| {
                        matches!(
                            ast.kind(a),
                            Some(SyntaxKind::SelectArm | SyntaxKind::SelectElse)
                        )
                    }) {
                        work.extend(crate::syntax::arm_parts(&ast, arm).body);
                    }
                }
                SyntaxKind::Block => work.extend(ast.nodes(e).last()),
                SyntaxKind::CallExpr if self.w.lin.temps.contains_key(&e) => {
                    found = true;
                    // The places given into it are carried in its value:
                    // their groups have this report.
                    let args = ast.node_of(e, SyntaxKind::ArgList);
                    for a in args.into_iter().flat_map(|l| ast.nodes(l)) {
                        if self.gives(a, e) {
                            work.extend(
                                ast.nodes(a)
                                    .find(|&k| !ast.kind(k).is_some_and(SyntaxKind::is_type)),
                            );
                        }
                    }
                    let recv = ast
                        .nodes(e)
                        .next()
                        .filter(|&c| ast.kind(c) == Some(SyntaxKind::FieldExpr))
                        .and_then(|c| ast.nodes(c).next());
                    work.extend(recv.filter(|r| self.w.take_receivers.contains(r)));
                }
                SyntaxKind::TryExpr if self.w.lin.temps.contains_key(&e) => {
                    found = true;
                    work.extend(kids());
                }
                _ => {}
            }
        }
        found.then_some(Carried {
            node: v,
            groups,
            unused_tail: tail,
        })
    }

    /// Whether a scope from depth `from` on has deferred calls.
    fn has_defers(&self, from: usize) -> bool {
        self.scopes
            .get(from..)
            .is_some_and(|s| s.iter().any(|s| !s.defers.is_empty()))
    }

    /// Whether `call` is a `Some`, `Ok` or `Err` variant, whose value holds
    /// its argument.
    fn wraps(&self, call: u32) -> bool {
        let ast = self.w.ast;
        ast.nodes(call)
            .next()
            .filter(|&c| ast.kind(c) == Some(SyntaxKind::NameExpr))
            .and_then(|c| ast.tokens(c).next())
            .is_some_and(|t| matches!(ast.text(t), "Some" | "Ok" | "Err"))
    }

    /// E0500 for each value an exit carries whose deferred call a
    /// `return`, `break` or `continue` at `at` leaves: the calls running
    /// for scopes `depth..` (decision RS-26). That exit is replaced, so
    /// its value is dropped. The slots given away into it stay given away;
    /// a later use of one is the same root cause.
    fn replaced(&mut self, depth: usize, at: Span, st: &State) {
        if !self.report || self.exiting.is_empty() || st.is_none() {
            return;
        }
        let dropped: Vec<Carried> = (self.carrying.iter())
            .filter(|(n, _)| self.exiting.get(*n).is_some_and(|&(k, _)| k >= depth))
            .filter_map(|(_, c)| c.clone())
            .collect();
        for c in dropped {
            if let Some(at) = c.unused_tail {
                self.w.lin.dropped_tails.insert(at);
                continue;
            }
            self.reported.extend(c.groups.iter().copied());
            if !self.w.lin.carried_seen.insert(c.node) {
                continue;
            }
            let t = self.w.resolved_ty_of(c.node);
            let (tn, what) = match &t {
                Some(t @ (Ty::Named(Def::Prelude("Option" | "Result"), _) | Ty::Tuple(_))) => {
                    (format!("`{}`", self.w.name_of(t)), "holds a value that ")
                }
                Some(t) => (format!("`{}`", self.w.name_of(t)), ""),
                None => ("value".to_string(), "holds a value that "),
            };
            let mut d = Diagnostic::error(
                "resource-value-not-finished",
                self.w.ast.span(c.node),
                format!(
                    "this {tn} {what}must be finished, and is dropped unfinished when a deferred call leaves in place of the exit that carries it: finish it before the exit, or keep `return`, `break` and `continue` out of the deferred call"
                ),
            );
            d.related.push(Related {
                span: at,
                message: "this leaves the deferred call, so the value is dropped".to_string(),
            });
            self.w.out.push(d);
        }
    }

    /// Slots `ids` (one binding's, or one field's) are used at node `at_node`
    /// as `how`. A use of a given-away binding is E0501 once per binding.
    fn touch(&mut self, ids: &[usize], how: Use, at_node: u32, st: &mut State) {
        let span = self.w.ast.span(at_node);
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
            let name = &self.place_name(at_node).unwrap_or_else(|| self.label(ids));
            // A field of a value held whole was given away (RS-25): the
            // value is used without it.
            let field = ids
                .iter()
                .filter_map(|&j| self.slots.get(j))
                .any(|w| w.fields.contains(&i))
                .then(|| o.name.clone());
            let message = if let Some(f) = &field {
                format!(
                    "`{f}` was given away, so `{name}` can no longer be used whole: a resource or task has one owner"
                )
            } else if !self.exiting.is_empty() {
                format!(
                    "`{name}` was given away before this deferred call runs, when the block exits: a resource or task has one owner"
                )
            } else {
                format!(
                    "`{name}` was given away, so it can no longer be used: a resource or task has one owner"
                )
            };
            let mut d = Diagnostic::error("resource-value-consumed", span, message);
            let name = field.as_ref().unwrap_or(name);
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
            self.note_moved(ids);
        }
    }

    /// The place expression `e` names, written out from its binding
    /// (`self.inner`).
    fn place_name(&self, e: u32) -> Option<String> {
        let (key, names) = self.path_of(e)?;
        let first = self.by_bind.get(&key)?.first()?;
        let mut out = self.slots.get(*first)?.whole.clone();
        for n in names {
            out.push('.');
            out.push_str(&n);
        }
        Some(out)
    }

    /// The name of the place slots `ids` make up: a slot's own, or the
    /// longest field path the slots share (`self.inner`, `t`).
    fn label(&self, ids: &[usize]) -> String {
        let mut names = ids.iter().filter_map(|&i| self.slots.get(i));
        let Some(first) = names.next() else {
            return String::new();
        };
        if self.by_bind.get(&first.key).is_some_and(|all| all == ids) {
            return first.whole.clone();
        }
        let mut common: Vec<&str> = first.name.split('.').collect();
        for o in names {
            let n = common
                .iter()
                .zip(o.name.split('.'))
                .take_while(|(a, b)| *a == b)
                .count();
            common.truncate(n);
        }
        // Every slot's name starts with its binding's, so `common` is never
        // empty.
        common.join(".")
    }

    /// In a silent walk, records that slots `ids` were given away.
    fn note_moved(&mut self, ids: &[usize]) {
        if let Some(m) = &mut self.moved {
            m.extend(ids.iter().filter_map(|&i| self.slots.get(i)).map(|o| o.key));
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
        self.note_moved(ids);
    }

    /// The place of the update's base rooted at name `root`, when the value
    /// taken from it holds a resource: such an update is always reported.
    fn refused_base(&self, root: u32) -> Option<u32> {
        let &(place, value) = self.w.lin.bases.get(&root)?;
        self.w.base_refused(value).then_some(place)
    }

    /// Whether `e` is such a base: its slots need not be finished, and
    /// nothing else follows.
    fn drop_base(&mut self, e: u32) -> bool {
        if self.w.lin.bases.is_empty() {
            return false;
        }
        let Some((root, _)) = path_names(self.w.ast, e) else {
            return false;
        };
        if self.refused_base(root) != Some(e) {
            return false;
        }
        let ids = self.place(e);
        self.quiet_slots(ids);
        true
    }

    /// [`Self::drop_base`] for the bases inside scoped literal `l` that are
    /// rooted at a surrounding binding.
    fn captured_bases(&mut self, l: u32) {
        if self.w.lin.bases.is_empty() {
            return;
        }
        let ast = self.w.ast;
        for ev in ast.tree().preorder_from(l) {
            let WalkEvent::Enter(n) = ev else { continue };
            let Some((root, names)) = self.refused_base(n).and_then(|e| path_names(ast, e)) else {
                continue;
            };
            let key = if ast.has_keyword(root, Keyword::SelfValue) {
                Some(SELF)
            } else {
                self.w.res.captures.get(&root).map(|&(id, _)| id)
            };
            let ids = key.and_then(|k| self.slots_at(k, &names));
            self.quiet_slots(ids);
        }
    }

    fn quiet_slots(&mut self, ids: Option<Vec<usize>>) {
        for i in ids.unwrap_or_default() {
            if let Some(o) = self.slots.get_mut(i) {
                o.quiet = true;
            }
        }
    }

    /// Whether place `r` is rooted at a capture that has E0421.
    fn captured_with_error(&self, r: u32) -> bool {
        let ast = self.w.ast;
        let mut root = r;
        while matches!(
            ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            match ast.nodes(root).next() {
                Some(k) => root = k,
                None => return false,
            }
        }
        self.w
            .res
            .captures
            .get(&root)
            .is_some_and(|(id, _)| self.w.lin.capture_errs.contains(id))
    }

    /// Why the root of receiver `r` of a `mut self` call through `callee`
    /// is lent here, when this walk knows better than "bound with `let`":
    /// a capture this scoped literal only uses, or a part of a lent value
    /// (spec section 10, rule 8; decision RS-14). Neither is fixed by a
    /// `var`, which may not hold a resource.
    fn held_why(&self, r: u32, callee: u32) -> Option<(String, Option<Fix>)> {
        let ast = self.w.ast;
        let mut root = r;
        while matches!(
            ast.kind(root),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            root = ast.nodes(root).next()?;
        }
        if ast.kind(root) != Some(SyntaxKind::NameExpr) {
            return None;
        }
        let member = ast.lower(callee).map(|k| ast.text(k))?;
        let name = ast.text(ast.lower(root)?);
        if self.w.res.captures.contains_key(&root) {
            if !self.w.lin.scoped.contains_key(&self.func) {
                return None;
            }
            return Some((
                format!(
                    "`{name}` cannot be changed by `{member}`, which takes `mut self`: this function literal only uses `{name}`, so it is lent here, and only a binding that owns it can"
                ),
                None,
            ));
        }
        let l = self.lent.get(&self.key(root)?)?;
        let of = l.of.as_ref()?;
        let fix = l.fix.as_ref().map(|(owner, edit)| Fix {
            title: format!("take `{owner}` with `take`"),
            applicability: Applicability::Review,
            edits: vec![edit.clone()],
        });
        let how = match &l.fix {
            Some((owner, _)) => format!("take `{owner}` with `take` to own it"),
            None => format!("only the owner of `{of}` can"),
        };
        Some((
            format!(
                "`{name}` cannot be changed by `{member}`, which takes `mut self`: `{name}` is part of `{of}`, which is lent to this function; {how}"
            ),
            fix,
        ))
    }

    /// Whether place `e` (`c`, `t.a`) is rooted at a binding this walk
    /// owns: a `mut self` call on it changes its one owner's value.
    fn owned_root(&self, e: u32) -> bool {
        let ast = self.w.ast;
        let mut r = e;
        while matches!(
            ast.kind(r),
            Some(SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
        ) {
            match ast.nodes(r).next() {
                Some(k) => r = k,
                None => return false,
            }
        }
        self.key(r).is_some_and(|k| self.by_bind.contains_key(&k))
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
        // A binding of an enclosing function is its own business, unless
        // this scoped literal took it, or an `update` body captures a path
        // of it here.
        if let Some(&(id, _)) = self.w.res.captures.get(&e) {
            let here = self.captured.contains(&id) || self.w.lin.captured_names.contains(&e);
            return here.then_some(id);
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
        let (key, names) = self.path_of(e)?;
        self.slots_at(key, &names)
    }

    /// [`Self::place`] for the field path `names` from binding `key`.
    fn slots_at(&self, key: usize, names: &[String]) -> Option<Vec<usize>> {
        if names.is_empty() {
            return self.by_bind.get(&key).cloned();
        }
        let path = names.join(".");
        match self.parts.get(&(key, path.clone())) {
            // A value held whole with its fields' slots.
            Some(&i) => {
                let mut ids = vec![i];
                ids.extend(self.slots.get(i).into_iter().flat_map(|o| &o.fields));
                Some(ids)
            }
            None => self.groups.get(&(key, path)).cloned(),
        }
    }

    /// The binding a place expression `e` is rooted at, and its field path
    /// from there (`self.inner.a` is `self` and `[inner, a]`), through
    /// parentheses.
    fn path_of(&self, e: u32) -> Option<(usize, Vec<String>)> {
        let (root, names) = path_names(self.w.ast, e)?;
        Some((self.key(root)?, names))
    }

    /// The slots of place `e` when it is owned by its fields: a binding or
    /// a nested record split into slots, whose other fields hold no
    /// resource.
    fn group(&self, e: u32) -> Option<Vec<usize>> {
        let (key, names) = self.path_of(e)?;
        if names.is_empty() {
            return self.split(key).then(|| self.by_bind.get(&key).cloned())?;
        }
        self.groups.get(&(key, names.join("."))).cloned()
    }

    /// The root slots of a field path `e` off an owned binding held whole
    /// (`o.x` with `o: Option<…>`, `t.inner.x` with `t.inner` one slot),
    /// which is not a place of its own. A path through records owned by
    /// their fields that reaches no slot holds no resource.
    fn root_of_path(&self, e: u32) -> Option<Vec<usize>> {
        let (key, names) = self.path_of(e)?;
        if names.is_empty() {
            return None;
        }
        if !self.split(key) {
            return self.by_bind.get(&key).cloned();
        }
        for n in 1..names.len() {
            let path = names.get(..n)?.join(".");
            if let Some(&i) = self.parts.get(&(key, path.clone())) {
                return Some(vec![i]);
            }
            if !self.groups.contains_key(&(key, path)) {
                return None;
            }
        }
        None
    }

    fn block(&mut self, b: u32, st: &mut State, tail: Use) {
        let ast = self.w.ast;
        self.scopes.push(Scope::default());
        let kids: Vec<u32> = ast.nodes(b).collect();
        let last = kids.last().copied();
        let mut carried = None;
        for k in kids {
            let how = if Some(k) == last { tail } else { Use::Read };
            // Only a deferred call that runs can drop the tail's value.
            if how == Use::Read || !self.has_defers(self.scopes.len() - 1) {
                self.stmt(k, st, how);
            } else {
                let before = (st.clone(), self.slots.len());
                self.stmt(k, st, how);
                carried = self.carries(k, &before);
            }
        }
        let span = ast.span(b);
        let depth = self.scopes.len() - 1;
        self.run_defers_carrying(st, depth, carried);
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
                    if let Some(p) = pat {
                        self.taken_apart(v, p, st);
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
            // The call runs at the block's normal exits (`run_defers`).
            Some(SyntaxKind::DeferStmt) => {
                if let (Some(&c), Some(sc)) = (kids.first(), self.scopes.last_mut()) {
                    sc.defers.push(c);
                }
            }
            Some(
                SyntaxKind::WhileStmt
                | SyntaxKind::WhileLetStmt
                | SyntaxKind::ForStmt
                | SyntaxKind::LoopStmt,
            ) => {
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
            if let Some(p) = pat {
                self.taken_apart(v, p, st);
            }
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
            self.scopes.push(Scope::default());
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
        // `for { }` has no condition: only a `break` leaves it normally
        // (spec section 7, "A loop with no condition"). Nor does
        // `while true { }`, its other spelling (decision EL-1).
        if kind == Some(SyntaxKind::LoopStmt)
            || (kind == Some(SyntaxKind::WhileStmt) && self.w.bare_true(s).is_some())
        {
            *st = l.breaks;
            return;
        }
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
            node: s,
            depth: self.scopes.len(),
            breaks: None,
            conts: None,
        });
        self.scopes.push(Scope::default());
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
            node: s,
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
        for p in arms
            .iter()
            .filter(|&&arm| ast.kind(arm) == Some(SyntaxKind::MatchArm))
            .filter_map(|&arm| ast.nodes(arm).next())
        {
            if self.taken_apart(scrut, p, st) {
                break;
            }
        }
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
            self.scopes.push(Scope::default());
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
        let arms = crate::syntax::select_arms(&ast, e);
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
        let mut ends: Vec<State> = Vec::with_capacity(arms.len());
        for (arm, fork) in arms.iter().zip(&forks) {
            let Some(body) = arm.body else { continue };
            let mut b = match fork {
                _ if arm.op.is_none() => all_off.clone(),
                // Its guard was true, so its own expression ran.
                Some(f) => overlay(st, f),
                None => st.clone(),
            };
            self.scopes.push(Scope::default());
            if let Some(p) = arm.pattern {
                self.declare_pattern(p, true, &mut b);
            }
            self.branch(body, &mut b, how);
            let depth = self.scopes.len() - 1;
            self.leave(&b, depth, ast.span(body));
            self.scopes.pop();
            ends.push(b);
        }
        let mut out: State = None;
        if !self.w.lin.tried_selects.contains(&e) {
            // No arm runs: a slot an arm gives away is held on this path
            // because the `select` was cancelled, which E0500 names.
            let mut cancelled = st.clone();
            for (i, s) in cancelled.iter_mut().flatten().enumerate() {
                let given = ends
                    .iter()
                    .flatten()
                    .any(|b| b.get(i).is_some_and(|x| !x.live));
                if s.live && given && s.cancel.is_none() {
                    s.cancel = Some(ast.span(e));
                }
            }
            join(&mut out, &cancelled);
        }
        for b in &ends {
            join(&mut out, b);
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
                        if self.w.lin.known_calls.contains(&call) {
                            self.drop_temp(v);
                        }
                        work.push(Item::Expr(v, Use::Read));
                    }
                }
                Item::Give(v, call) if self.w.lin.refused_makes.contains(&call) => {
                    let ids = self.place(v);
                    self.quiet_slots(ids);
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
        if self.drop_base(e) {
            return;
        }
        let span = ast.span(e);
        if self.w.lin.unused_values.contains(&span) {
            self.quiet_unused(e);
        }
        match kind {
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr if let Some(ids) = self.place(e) => {
                // A use beside a give-away in the same call has its E0410.
                let saved = self.report;
                if self.w.quiet_use(e) {
                    self.report = false;
                }
                self.touch(&ids, how, e, st);
                self.report = saved;
                if how != Use::Read {
                    self.w.facts.moves.insert(e);
                }
                // Given away whole, not finished field by field.
                if how != Use::Read && (kind == SyntaxKind::NameExpr || self.group(e).is_some()) {
                    mark_whole(&ids, st);
                }
            }
            SyntaxKind::NameExpr | SyntaxKind::FieldExpr
                if how == Use::Move && self.give_lent(e) => {}
            SyntaxKind::FieldExpr => {
                // A field of an owned binding given away: the binding's own
                // fate is unknown here. A field that holds no resource is
                // copied out, and the binding stays to be finished.
                let plain =
                    self.w.lin.place_tys.get(&e).is_some_and(|t| {
                        self.w.env.holds_linear(&self.w.tab.resolve(t)) == Tri::No
                    });
                if how != Use::Read
                    && !plain
                    && let Some(ids) = self.root_of_path(e)
                {
                    self.lose(&ids, st);
                    return;
                }
                // A field that is no slot, of a binding owned by its
                // fields, holds no resource: reading it is a use of the
                // binding only once all of it is given away.
                let Some(b) = ast.nodes(e).next() else { return };
                match self.group(b) {
                    Some(ids) => {
                        // Given away whole, not finished field by field.
                        let all_gone = st.as_ref().is_some_and(|v| {
                            ids.iter().all(|&i| v.get(i).is_some_and(|s| s.whole))
                        });
                        if all_gone {
                            self.touch(&ids, Use::Read, b, st);
                        }
                    }
                    None => match self.place(b) {
                        // A plain field of a value held whole reads the value,
                        // not its resource fields, one of which may be gone.
                        Some(ids)
                            if ids.len() > 1
                                && ids
                                    .first()
                                    .and_then(|&i| self.slots.get(i))
                                    .is_some_and(|o| !o.fields.is_empty()) =>
                        {
                            self.touch(ids.get(..1).unwrap_or_default(), Use::Read, b, st);
                        }
                        _ => {
                            self.drop_temp(b);
                            work.push(Item::Expr(b, Use::Read));
                        }
                    },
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
            SyntaxKind::Lambda => {
                if self.w.lin.scoped.contains_key(&e) {
                    self.scoped_literal(e, st);
                } else if let Some(paths) = self.w.lin.captured_paths.get(&e) {
                    for p in paths.clone() {
                        self.expr(p, st, Use::Read);
                    }
                }
            }
            SyntaxKind::IfExpr => self.branch_if(e, st, how),
            SyntaxKind::MatchExpr => self.branch_match(e, st, how),
            SyntaxKind::SelectExpr => self.branch_select(e, st, how),
            SyntaxKind::Block => self.block(e, st, how),
            SyntaxKind::ReturnStmt => {
                let mut carried = None;
                if let Some(v) = ast.nodes(e).next() {
                    // Only a deferred call that runs can drop the value.
                    let before = self.has_defers(0).then(|| (st.clone(), self.slots.len()));
                    self.expr(v, st, Use::Move);
                    carried = before.and_then(|b| self.carries(v, &b));
                }
                self.replaced(0, span, st);
                self.run_defers_carrying(st, 0, carried);
                self.leave(st, 0, span);
                *st = None;
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                // The loop it acts on: the innermost, or the one it names.
                let target = ast.parsed.loops.target(e).map(|t| t.node);
                let Some(at) = self
                    .loops
                    .iter()
                    .rposition(|l| target.is_none_or(|t| l.node == t))
                else {
                    *st = None;
                    return;
                };
                let depth = self.loops.get(at).map_or(0, |l| l.depth);
                self.replaced(depth, span, st);
                self.run_defers(st, depth);
                self.leave(st, depth, span);
                if let Some(l) = self.loops.get_mut(at) {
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
    /// constructor's argument. So does an update's base, whose places that
    /// hold a resource are dropped instead ([`Self::drop_base`]).
    fn gives(&self, a: u32, call: u32) -> bool {
        let ast = self.w.ast;
        ast.has_keyword(a, Keyword::Take)
            || ast.kind(a) == Some(SyntaxKind::ArgRest)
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
        if self.report && self.w.lin.held_mut.contains_key(&r) {
            // A capture with E0421 has that one error.
            if self.owned_root(r) || self.captured_with_error(r) {
                self.w.lin.owned_mut.insert(r);
            } else if let Some(why) = self.held_why(r, callee) {
                self.w.lin.held_why.insert(r, why);
            }
        }
        if let Some(ids) = self.place(r) {
            if self.w.lin.known_receivers.contains(&r) {
                self.touch(&ids, Use::Read, r, st);
            } else {
                // A method whose receiver mode is unknown (a std type's).
                self.touch(&ids, Use::Read, r, st);
                self.lose(&ids, st);
            }
        } else if self.w.take_receivers.contains(&r)
            && let Some(ids) = self.root_of_path(r)
        {
            self.lose(&ids, st);
        } else {
            // A temporary a `take self` method is given is finished or
            // given away by it.
            if self.w.lin.known_receivers.contains(&r) && !self.w.take_receivers.contains(&r) {
                self.drop_temp(r);
            }
            work.push(Item::Expr(r, Use::Read));
        }
    }
}

/// The name a place expression `e` is rooted at, and its field path from
/// there, through parentheses. `None` when `e` is no place.
pub(super) fn path_names(ast: Ast<'_>, e: u32) -> Option<(u32, Vec<String>)> {
    let mut names = Vec::new();
    let mut e = e;
    loop {
        match ast.kind(e)? {
            SyntaxKind::ParenExpr => e = ast.nodes(e).next()?,
            SyntaxKind::FieldExpr => {
                names.push(ast.text(ast.lower(e)?).to_string());
                e = ast.nodes(e).next()?;
            }
            SyntaxKind::NameExpr => break,
            _ => return None,
        }
    }
    names.reverse();
    Some((e, names))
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

#[cfg(test)]
mod tests {
    use crate::{PackageSource, check_package};
    use agl_syntax::diag::Applicability;

    /// The codes `src` reports, in order.
    fn codes(src: &str) -> Vec<&'static str> {
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        report
            .files
            .iter()
            .flat_map(|f| &f.diagnostics)
            .map(|d| d.code)
            .collect()
    }

    /// A body tail with E0330 is not an exit's value: a leaving deferred
    /// call drops nothing it carries (decision RS-26), so it has no E0500.
    /// Its `return it` fix would make it one, so that fix is for review
    /// (decision RS-28, `check/1615-return-it-defer-leaves`).
    #[test]
    fn unused_tail_is_not_carried() {
        let src = "module app\n\n\
            resource type Sink requires finish = { name: String }\n\n\
            fn Sink.finish(take self) -> Int { 1 }\n\n\
            fn pass(n: Int) -> Int { n }\n\n\
            fn tailed(n: Int; leave: Bool) -> Option<Sink> {\n  \
            defer pass(if leave { return None } else { n })\n  \
            Some(Sink(\"t\"))\n}\n";
        let got = codes(src);
        assert!(got.contains(&"call-return-missing"), "{got:?}");
        assert!(!got.contains(&"resource-value-not-finished"), "{got:?}");
        let report = check_package(PackageSource {
            manifest: b"[package]\nname = \"app\"\n".to_vec(),
            files: vec![("src/main.agl".to_string(), src.as_bytes().to_vec())],
        });
        let fixes: Vec<Applicability> = (report.files.iter())
            .flat_map(|f| &f.diagnostics)
            .filter(|d| d.code == "call-return-missing")
            .flat_map(|d| d.fixes.iter().map(|f| f.applicability))
            .collect();
        assert_eq!(fixes, [Applicability::Review]);
    }
}
