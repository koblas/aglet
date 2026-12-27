//! `name-change-unused` (spec section 7, "A change that nothing reads"): a
//! change to a `var` from which no path reaches a read of that variable. A
//! local has no aliases (INV-5), so one body decides it (INV-4). Runs over
//! each body once the file is typed. Design note 1017.
//!
//! [`Facts`] is one pass over the file: the changes, what each operand
//! does, and what never ends normally. [`Flow`] then walks each body that
//! changes a `var` of its own backward, from its exits to its start, and
//! holds which variables a path from here still reads.
//!
//! That state is a stack of layers. A layer holds the reads its own code
//! added and links to the layers its paths go on to: the code after an
//! `if`, a loop's next pass, the code after a loop. A jump drops the links
//! and sets its own, so it costs nothing that is live after it, and a layer
//! joins the one below when its code is done.
//!
//! A variable only goes from unread to read, so one silent pass over a
//! loop's body finds the state of its next pass, and a second one reports.
//! A body inside another is walked silently once for each loop around it:
//! the walk takes the body's size times the loop depth.
//!
//! Expressions are walked with an explicit stack; only the constructs that
//! open a block recurse, and the parser bounds their nesting (E0059).

use super::Walk;
use super::capture::{root_node, second_class};
use super::linear::path_names;
use crate::syntax::{Ast, is_short_circuit, select_arms};
use crate::types::ty::{Tri, Ty, has_unknown};
use agl_syntax::diag::{Related, Severity};
use agl_syntax::{Diagnostic, Keyword, Span, SyntaxKind, WalkEvent};
use std::collections::{HashMap, HashSet};

/// The variables an expression changes.
#[derive(Clone, Copy, Default, PartialEq)]
enum Vars {
    #[default]
    None,
    /// The one with this binding id.
    One(usize),
    /// More than one, or a place that is no known local.
    Many,
}

impl Vars {
    fn and(self, o: Vars) -> Vars {
        match (self, o) {
            (Vars::None, x) | (x, Vars::None) => x,
            (Vars::One(a), Vars::One(b)) if a == b => self,
            _ => Vars::Many,
        }
    }
}

/// What evaluating a node does, its children included.
#[derive(Clone, Copy, Default)]
struct Does {
    /// It has a `?`, a jump, or a call that is not known to be pure.
    acts: bool,
    asserts: bool,
    calls: bool,
    /// It has a name that did not resolve, which may be a misspelt read.
    vague: bool,
    /// It has a plain literal that names a local, which lacks its `f`.
    plain: bool,
    vars: Vars,
}

impl Does {
    fn and(&mut self, o: Does) {
        self.acts |= o.acts;
        self.asserts |= o.asserts;
        self.calls |= o.calls;
        self.vague |= o.vague;
        self.plain |= o.plain;
        self.vars = self.vars.and(o.vars);
    }

    fn nothing(self) -> bool {
        !(self.acts || self.asserts || self.calls || self.vague || self.plain)
            && self.vars == Vars::None
    }
}

/// A change to one `var`: an assignment, or a pure call that changes it
/// and nothing else, and whose result is `()` or dropped.
struct Change {
    var: usize,
    /// Reported when nothing reads the variable after it.
    judged: bool,
    /// Its operands do nothing else, so their use of the variable is not a
    /// read of it (`n = n + 1`).
    quiet: bool,
}

/// What one pass over the file finds.
#[derive(Default)]
struct Facts {
    /// By `AssignStmt` or `CallExpr`.
    changes: HashMap<u32, Change>,
    /// The places those change: naming one there is no read.
    places: HashSet<u32>,
    /// Nodes whose evaluation never ends normally. A loop is never one: the
    /// code after it counts as reachable.
    stops: HashSet<u32>,
    /// Values of a `let _ =` that does nothing: it reads nothing.
    inert: HashSet<u32>,
    /// Closures and deferred calls with a name that did not resolve.
    vague: HashSet<u32>,
    /// The locals each closure captures.
    captures: HashMap<u32, Vec<usize>>,
    /// The bodies to judge (`FnDecl`, `Lambda`, …), in source order.
    bodies: Vec<u32>,
    /// The `VarStmt` of each `var`, with the body it is declared in.
    vars: HashMap<usize, (u32, u32)>,
    /// The starts of the names that did not resolve.
    unresolved: HashSet<u32>,
    /// The starts of the errors already reported, sorted.
    errors: Vec<u32>,
    /// Names taken as not there: they read nothing.
    gone: HashSet<u32>,
}

/// The state of one stretch of code: what a path from here reads.
#[derive(Default)]
struct Layer {
    own: HashSet<usize>,
    /// Lower layers whose code a path goes on to.
    links: Vec<usize>,
    /// Every deferred call registered at this index or after runs on some
    /// path from here; `None` when none does.
    defers: Option<usize>,
    /// A path from here has a name that did not resolve: it may read
    /// anything.
    all: bool,
}

/// A loop being walked.
struct Loop {
    node: u32,
    /// The layer of the code after it, where a `break` goes.
    after: usize,
    /// The layer of its next pass, where a `continue` goes.
    head: usize,
    /// How many deferred calls were registered outside it.
    height: usize,
}

enum Item {
    Expr(u32),
    /// An operand that may not run, and that never ends normally.
    Maybe(u32),
    /// The operands of the innermost quiet change are done.
    Unmute,
}

struct Flow<'f, 'a> {
    ast: Ast<'a>,
    f: &'f Facts,
    never_calls: &'f HashSet<u32>,
    tried_selects: &'f HashSet<u32>,
    locals: &'f HashMap<u32, usize>,
    shadowed: &'f HashSet<u32>,
    binds: &'f HashMap<u32, usize>,
    plain_names: &'f HashMap<u32, Vec<(usize, Option<u32>)>>,
    /// The code being walked.
    top: Layer,
    /// The layers that wait for it: links are indices here.
    below: Vec<Layer>,
    loops: Vec<Loop>,
    /// The deferred calls registered before this point, in order: each with
    /// the locals it names.
    defers: Vec<(u32, Vec<usize>)>,
    /// By local, the indices in `defers` that name it.
    deferred: HashMap<usize, Vec<usize>>,
    /// The variables of the quiet changes whose operands are being walked.
    muted: Vec<usize>,
    report: bool,
    unread: Vec<u32>,
}

impl Walk<'_, '_> {
    /// `name-change-unused` over every body of the file.
    pub(super) fn unread_changes(&mut self) {
        let facts = self.change_facts(HashSet::new());
        let unread = self.unread(&facts);
        self.report_unread(&facts, unread);
    }

    /// The variables with a change that nothing would read if the names
    /// `gone` were not there.
    pub(super) fn unread_without(&self, gone: HashSet<u32>) -> HashSet<usize> {
        let facts = self.change_facts(gone);
        (self.unread(&facts).iter())
            .filter_map(|n| Some(facts.changes.get(n)?.var))
            .collect()
    }

    /// The changes that nothing reads.
    fn unread(&self, facts: &Facts) -> Vec<u32> {
        let mut judged: HashSet<u32> = HashSet::new();
        for c in facts.changes.values().filter(|c| c.judged) {
            judged.extend(facts.vars.get(&c.var).map(|(_, body)| *body));
        }
        let mut unread: Vec<u32> = Vec::new();
        for &b in facts.bodies.iter().filter(|b| judged.contains(b)) {
            let mut flow = Flow {
                ast: self.ast,
                f: facts,
                never_calls: &self.lin.never_calls,
                tried_selects: &self.lin.tried_selects,
                locals: &self.res.locals,
                shadowed: &self.res.shadowed,
                binds: &self.res.binds,
                plain_names: &self.res.plain_names,
                top: Layer::default(),
                below: Vec::new(),
                loops: Vec::new(),
                defers: Vec::new(),
                deferred: HashMap::new(),
                muted: Vec::new(),
                report: true,
                unread: Vec::new(),
            };
            match self.ast.node_of(b, SyntaxKind::Block) {
                Some(block) => flow.block(block),
                None => flow.expr(b),
            }
            unread.append(&mut flow.unread);
        }
        unread
    }

    /// One report for each variable of `unread`, at its first change.
    fn report_unread(&mut self, facts: &Facts, mut unread: Vec<u32>) {
        let ast = self.ast;
        unread.sort_by_key(|&n| ast.span(n).start);
        let mut order: Vec<usize> = Vec::new();
        let mut by_var: HashMap<usize, Vec<u32>> = HashMap::new();
        for n in unread {
            let Some(c) = facts.changes.get(&n) else {
                continue;
            };
            let at = by_var.entry(c.var).or_default();
            if at.is_empty() {
                order.push(c.var);
            }
            at.push(n);
        }
        let mut why = self.kept_values(facts, &by_var);
        for v in order {
            let Some((&first, later)) = by_var.get(&v).and_then(|ns| ns.split_first()) else {
                continue;
            };
            let Some(&(stmt, _)) = facts.vars.get(&v) else {
                continue;
            };
            let name = ast.lower(stmt).map(|t| ast.text(t)).unwrap_or_default();
            let message = match copied_from(ast, stmt) {
                Some(from) => format!(
                    "`{name}` is a copy of `{from}`, and nothing reads `{name}` after this change: `{from}` is not changed"
                ),
                None => format!("nothing reads `{name}` after this change"),
            };
            let mut d = Diagnostic::error("name-change-unused", ast.span(first), message);
            if let Some((span, closure)) = why.remove(&v) {
                let message = if closure {
                    format!("this closure holds its own copy of `{name}`")
                } else {
                    format!("the loop walks the value `{name}` had when it began")
                };
                d.related.push(Related { span, message });
            }
            for &n in later {
                d.related.push(Related {
                    span: ast.span(n),
                    message: format!("nothing reads `{name}` after this change either"),
                });
            }
            self.out.push(d);
        }
    }

    /// For each variable of `unread`, what kept an earlier value of it when
    /// its first change was made: a loop around the change that walks it, or
    /// else the last closure before the change that captures it. With
    /// whether it is a closure.
    fn kept_values(
        &self,
        facts: &Facts,
        unread: &HashMap<usize, Vec<u32>>,
    ) -> HashMap<usize, (Span, bool)> {
        let ast = self.ast;
        let mut out: HashMap<usize, (Span, bool)> = HashMap::new();
        if unread.is_empty() {
            return out;
        }
        for ev in ast.tree().preorder() {
            let WalkEvent::Enter(n) = ev else { continue };
            let first = |v: &usize| {
                let c = unread.get(v)?.first()?;
                Some(ast.span(*c))
            };
            match ast.kind(n) {
                Some(SyntaxKind::ForStmt) => {
                    let kids: Vec<u32> = ast.nodes(n).collect();
                    // A range's two bounds are values of their own.
                    let [_, seq, _] = kids.as_slice() else {
                        continue;
                    };
                    let root = walked_root(ast, *seq);
                    if let Some(v) = self.res.locals.get(&root)
                        && let Some(at) = first(v)
                        && ast.span(n).start <= at.start
                        && at.end <= ast.span(n).end
                    {
                        out.insert(*v, (ast.span(root), false));
                    }
                }
                Some(SyntaxKind::Lambda) => {
                    for v in facts.captures.get(&n).into_iter().flatten() {
                        if let Some(at) = first(v)
                            && ast.span(n).end <= at.start
                            && out.get(v).is_none_or(|(_, closure)| *closure)
                        {
                            out.insert(*v, (ast.span(n), true));
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Finds the file's changes, and what its expressions do, without the
    /// names `gone`.
    fn change_facts(&self, gone: HashSet<u32>) -> Facts {
        let ast = self.ast;
        let mut f = Facts {
            gone,
            ..Facts::default()
        };
        for d in self.out.iter() {
            if d.code == "name-value-unknown" {
                f.unresolved.insert(d.span.start);
            }
            // A change already reported as unread is still a change.
            if d.severity == Severity::Error
                && !agl_syntax::codes::is_format(d.code)
                && d.code != "name-change-unused"
            {
                f.errors.push(d.span.start);
            }
        }
        f.errors.sort_unstable();
        let plain = self.res.plain_names.values().flatten();
        let plain = plain.filter_map(|&(id, lambda)| Some((id, lambda?)));
        let named = (self.res.captures.iter())
            .filter(|(n, _)| !f.gone.contains(n))
            .map(|(_, &c)| c);
        for (id, lambda) in named.chain(plain) {
            f.captures.entry(lambda).or_default().push(id);
        }
        for ids in f.captures.values_mut() {
            ids.sort_unstable();
            ids.dedup();
        }
        let mut does: Vec<Does> = vec![Does::default()];
        let mut inside: Vec<u32> = Vec::new();
        let mut benches = 0usize;
        // The calls whose result a `let _ =` drops, with that statement.
        let mut dropped: HashMap<u32, u32> = HashMap::new();
        for ev in ast.tree().preorder() {
            match ev {
                WalkEvent::Token(_) => {}
                WalkEvent::Enter(n) => {
                    does.push(Does::default());
                    match ast.kind(n) {
                        Some(SyntaxKind::BenchDecl) => benches += 1,
                        Some(k) if is_body(k) => {
                            inside.push(n);
                            if benches == 0 {
                                f.bodies.push(n);
                            }
                        }
                        Some(SyntaxKind::VarStmt) => {
                            if let (Some(&id), Some(&b)) = (self.res.binds.get(&n), inside.last())
                                && benches == 0
                            {
                                f.vars.insert(id, (n, b));
                            }
                        }
                        Some(SyntaxKind::LetStmt) => {
                            if let Some(v) = discarded(ast, n) {
                                dropped.insert(bare(ast, v), n);
                            }
                        }
                        _ => {}
                    }
                }
                WalkEvent::Leave(n) => {
                    let mut d = does.pop().unwrap_or_default();
                    if self.stops(&f, n) {
                        f.stops.insert(n);
                    }
                    match ast.kind(n) {
                        Some(SyntaxKind::BenchDecl) => benches = benches.saturating_sub(1),
                        Some(SyntaxKind::Lambda) => {
                            if d.vague {
                                f.vague.insert(n);
                            }
                            // Making a closure runs none of its body. One
                            // that may trap is still made for it.
                            d.acts = false;
                            d.vars = Vars::None;
                        }
                        Some(SyntaxKind::DeferStmt) if d.vague => {
                            f.vague.insert(n);
                        }
                        Some(
                            SyntaxKind::TryExpr
                            | SyntaxKind::ReturnStmt
                            | SyntaxKind::BreakStmt
                            | SyntaxKind::ContinueStmt,
                        ) => d.acts = true,
                        Some(SyntaxKind::AssertStmt) => d.asserts = true,
                        Some(SyntaxKind::ErrorExpr) => d.vague = true,
                        Some(SyntaxKind::StringLit) => {
                            d.plain |= self.res.plain_names.contains_key(&n);
                        }
                        Some(SyntaxKind::NameExpr) => {
                            d.vague = self.res.shadowed.contains(&n)
                                || f.unresolved.contains(&ast.span(n).start);
                        }
                        Some(SyntaxKind::LetStmt) => {
                            if discarded(ast, n).is_some() && d.nothing() {
                                f.inert.insert(n);
                            }
                        }
                        Some(SyntaxKind::AssignStmt) => {
                            if let Some(place) = ast.nodes(n).next() {
                                self.change(&mut f, n, n, &[place], d, inside.last());
                                d.vars = d.vars.and(self.root_var(place));
                            }
                        }
                        Some(SyntaxKind::CallExpr) => {
                            let places = self.changed_places(n);
                            let pure = self.pure_call(n);
                            if pure
                                && !places.is_empty()
                                && (dropped.contains_key(&n) || self.type_at(n) == Some(Ty::Unit))
                            {
                                let stmt = dropped.get(&n).copied().unwrap_or(n);
                                self.change(&mut f, n, stmt, &places, d, inside.last());
                            }
                            for p in places {
                                d.vars = d.vars.and(self.root_var(p));
                            }
                            d.calls = true;
                            d.acts |= !pure;
                        }
                        _ => {}
                    }
                    if ast.kind(n).is_some_and(is_body) {
                        inside.pop();
                    }
                    if let Some(up) = does.last_mut() {
                        up.and(d);
                    }
                }
            }
        }
        f
    }

    /// Records the change that `n` makes to `places`, when they are all of
    /// one `var` of the body `n` is in, and neither it nor `stmt`, the
    /// statement that drops its result, has an error. `d` is what its
    /// operands do.
    fn change(
        &self,
        f: &mut Facts,
        n: u32,
        stmt: u32,
        places: &[u32],
        d: Does,
        body: Option<&u32>,
    ) {
        let root = |v: Vars, p: &u32| v.and(self.root_var(*p));
        let Vars::One(var) = places.iter().fold(Vars::None, root) else {
            return;
        };
        if f.vars.get(&var).is_none_or(|(_, b)| Some(b) != body) {
            return;
        }
        let span = self.ast.span(stmt);
        let at = f.errors.partition_point(|&e| e < span.start);
        if f.errors.get(at).is_some_and(|&e| e < span.end) {
            return;
        }
        let made = !self.ast.nodes(n).any(|k| f.stops.contains(&k));
        let data = |p: &u32| {
            let t = self.lin.place_tys.get(&bare(self.ast, *p));
            t.is_some_and(|t| self.env.is_data(&self.tab.settle(t)) == Tri::Yes)
        };
        f.changes.insert(
            n,
            Change {
                var,
                judged: made && places.iter().all(data),
                quiet: made
                    && !d.acts
                    && !d.asserts
                    && (d.vars == Vars::None || d.vars == Vars::One(var)),
            },
        );
        f.places.extend(places);
    }

    /// The local a place starts from.
    fn root_var(&self, place: u32) -> Vars {
        match self.res.locals.get(&root_node(self.ast, place)) {
            Some(&id) => Vars::One(id),
            None => Vars::Many,
        }
    }

    /// The places call `n` changes: a `mut self` receiver and each `mut`
    /// argument.
    pub(super) fn changed_places(&self, n: u32) -> Vec<u32> {
        let ast = self.ast;
        let recv = (ast.nodes(n).next())
            .and_then(|c| ast.nodes(c).next())
            .filter(|r| self.mut_receivers.contains(r));
        let args = (ast.node_of(n, SyntaxKind::ArgList).into_iter())
            .flat_map(|l| ast.nodes(l))
            .filter(|&a| ast.has_keyword(a, Keyword::Mut))
            .filter_map(|a| ast.nodes(a).next());
        recv.into_iter().chain(args).collect()
    }

    /// Whether the callee of call `n` is known and pure (spec section 8):
    /// nothing it is given is a capability, a task or a resource. A value
    /// of an unknown type may be one.
    pub(super) fn pure_call(&self, n: u32) -> bool {
        let ast = self.ast;
        if !self.lin.known_calls.contains(&n) {
            return false;
        }
        let plain = |t: Option<Ty>| {
            t.is_some_and(|t| {
                !has_unknown(&t, 0) && !second_class(&t) && self.impure_name(&t).is_none()
            })
        };
        let recv = (ast.nodes(n).next())
            .filter(|&c| ast.kind(c) == Some(SyntaxKind::FieldExpr))
            .and_then(|c| ast.nodes(c).next())
            .filter(|r| self.lin.known_receivers.contains(r));
        recv.is_none_or(|r| plain(self.type_at(r)))
            && (ast.node_of(n, SyntaxKind::ArgList).into_iter())
                .flat_map(|l| ast.nodes(l))
                .filter_map(|a| ast.nodes(a).find(|&k| !is_type(ast, k)))
                .all(|v| plain(self.type_at(v)))
    }

    /// The settled type of expression `n`.
    pub(super) fn type_at(&self, n: u32) -> Option<Ty> {
        let (_, t) = self.node_tys.get(*self.node_ty_at.get(&n)?)?;
        Some(self.tab.settle(t))
    }

    /// Whether evaluating `n` never ends normally, from what is known of its
    /// children.
    fn stops(&self, f: &Facts, n: u32) -> bool {
        let ast = self.ast;
        let stops = |k: Option<u32>| k.is_some_and(|k| f.stops.contains(&k));
        match ast.kind(n) {
            None | Some(SyntaxKind::Lambda | SyntaxKind::DeferStmt | SyntaxKind::LoopStmt) => false,
            Some(k) if k.is_type() => false,
            Some(
                SyntaxKind::ReturnStmt
                | SyntaxKind::BreakStmt
                | SyntaxKind::ContinueStmt
                | SyntaxKind::TodoExpr,
            ) => true,
            Some(SyntaxKind::AssertStmt) => {
                assert_false(ast, n) || ast.nodes(n).any(|k| f.stops.contains(&k))
            }
            Some(SyntaxKind::CallExpr) if self.lin.never_calls.contains(&n) => true,
            Some(SyntaxKind::BinExpr) if is_short_circuit(&ast, n) => stops(ast.nodes(n).next()),
            Some(SyntaxKind::WhileStmt) => stops(ast.nodes(n).next()),
            Some(SyntaxKind::WhileLetStmt | SyntaxKind::GuardStmt) => stops(ast.nodes(n).nth(1)),
            Some(SyntaxKind::ForStmt) => sequence(ast, n).into_iter().any(|k| stops(Some(k))),
            Some(SyntaxKind::IfExpr) => {
                let mut kids = ast.nodes(n);
                let (cond, then, other) = (kids.next(), kids.next(), kids.next());
                stops(cond) || (stops(then) && stops(other))
            }
            Some(SyntaxKind::MatchExpr) => {
                let mut kids = ast.nodes(n);
                let first = kids.next();
                let arms: Vec<u32> = kids.collect();
                stops(first) || (!arms.is_empty() && arms.iter().all(|&a| stops(Some(a))))
            }
            Some(SyntaxKind::SelectExpr) => {
                let arms = select_arms(&ast, n);
                arms.iter()
                    .any(|a| stops(a.guard) || (a.guard.is_none() && stops(a.op)))
                    || (self.lin.tried_selects.contains(&n)
                        && !arms.is_empty()
                        && arms.iter().all(|a| stops(a.body)))
            }
            _ => ast.nodes(n).any(|k| f.stops.contains(&k)),
        }
    }
}

impl Flow<'_, '_> {
    /// The index the layer being walked has once another opens.
    fn at(&self) -> usize {
        self.below.len()
    }

    /// Opens a layer whose code goes on to layer `to`.
    fn open(&mut self, to: usize) {
        self.below.push(std::mem::take(&mut self.top));
        self.go(to);
    }

    /// The code being walked goes on to layer `to`, and nowhere else.
    fn go(&mut self, to: usize) {
        let (defers, all) = self
            .below
            .get(to)
            .map_or((None, true), |l| (l.defers, l.all));
        self.top = Layer {
            own: HashSet::new(),
            links: vec![to],
            defers,
            all,
        };
    }

    /// Nothing runs after this point.
    fn end(&mut self) {
        self.top = Layer::default();
    }

    /// Closes the layer being walked, and goes back to the one below.
    fn close(&mut self) -> Layer {
        std::mem::replace(&mut self.top, self.below.pop().unwrap_or_default())
    }

    /// The code being walked may go on as `l` does too.
    fn also(&mut self, mut l: Layer) {
        let at = self.at();
        let top = &mut self.top;
        if l.own.len() > top.own.len() {
            std::mem::swap(&mut l.own, &mut top.own);
        }
        top.own.extend(l.own);
        for k in l.links {
            if k < at && !top.links.contains(&k) {
                top.links.push(k);
            }
        }
        top.defers = earlier(top.defers, l.defers);
        top.all |= l.all;
    }

    /// The code being walked goes on as `l` does: to what came after it
    /// only where `l` links to it.
    fn become_of(&mut self, l: Layer) {
        if !l.links.contains(&self.at()) {
            self.end();
        }
        self.also(l);
    }

    /// Whether some path from here reads `v`.
    fn read_later(&self, v: usize) -> bool {
        let top = &self.top;
        // The last deferred call that names `v` runs on every path that an
        // earlier one does.
        let deferred = (self.deferred.get(&v).and_then(|at| at.last()))
            .is_some_and(|&i| top.defers.is_some_and(|from| from <= i));
        if top.all || deferred || top.own.contains(&v) {
            return true;
        }
        let mut seen = vec![false; self.below.len()];
        let mut work = top.links.clone();
        while let Some(k) = work.pop() {
            let Some(done) = seen.get_mut(k) else {
                continue;
            };
            if std::mem::replace(done, true) {
                continue;
            }
            let Some(l) = self.below.get(k) else {
                continue;
            };
            if l.own.contains(&v) {
                return true;
            }
            work.extend(&l.links);
        }
        false
    }

    fn read(&mut self, v: usize) {
        if self.f.vars.contains_key(&v) && !self.muted.contains(&v) {
            self.top.own.insert(v);
        }
    }

    /// Queues the children of `n` that run, the last on top.
    fn children(&self, n: u32, work: &mut Vec<Item>) {
        self.sequence(self.ast.nodes(n), work);
    }

    fn sequence(&self, kids: impl IntoIterator<Item = u32>, work: &mut Vec<Item>) {
        for k in kids {
            if is_type(self.ast, k) {
                continue;
            }
            work.push(Item::Expr(k));
            // Nothing after it runs.
            if self.f.stops.contains(&k) {
                break;
            }
        }
    }

    /// Queues `k`, which may not run.
    fn maybe(&self, k: u32, work: &mut Vec<Item>) {
        work.push(if self.f.stops.contains(&k) {
            Item::Maybe(k)
        } else {
            Item::Expr(k)
        });
    }

    /// Walks an expression or a statement, from its end to its start.
    fn expr(&mut self, e: u32) {
        let mut work = vec![Item::Expr(e)];
        while let Some(item) = work.pop() {
            match item {
                Item::Unmute => {
                    self.muted.pop();
                }
                Item::Maybe(e) => {
                    let after = self.at();
                    self.open(after);
                    self.expr(e);
                    let l = self.close();
                    self.also(l);
                }
                Item::Expr(e) => self.node(e, &mut work),
            }
        }
    }

    fn node(&mut self, e: u32, work: &mut Vec<Item>) {
        let ast = self.ast;
        let Some(kind) = ast.kind(e) else { return };
        if self.f.places.contains(&e) || self.f.gone.contains(&e) {
            return;
        }
        if let Some(c) = self.f.changes.get(&e) {
            if self.report && c.judged && !self.read_later(c.var) {
                self.unread.push(e);
            }
            if c.quiet {
                self.muted.push(c.var);
                work.push(Item::Unmute);
            }
            self.children(e, work);
            return;
        }
        match kind {
            SyntaxKind::NameExpr => {
                if let Some(&v) = self.locals.get(&e) {
                    self.read(v);
                }
                if self.shadowed.contains(&e) || self.f.unresolved.contains(&ast.span(e).start) {
                    self.top.all = true;
                }
            }
            SyntaxKind::StringLit => {
                // A plain literal that lacks its `f`: what it was to read.
                for &(v, _) in self.plain_names.get(&e).into_iter().flatten() {
                    self.read(v);
                }
                self.children(e, work);
            }
            SyntaxKind::ErrorExpr => {
                self.top.all = true;
                self.children(e, work);
            }
            SyntaxKind::Lambda => {
                for &v in self.f.captures.get(&e).into_iter().flatten() {
                    self.read(v);
                }
                if self.f.vague.contains(&e) {
                    self.top.all = true;
                }
            }
            SyntaxKind::Block => self.block(e),
            SyntaxKind::IfExpr => self.branch_if(e),
            SyntaxKind::MatchExpr => {
                self.branch_match(e);
                work.extend(ast.nodes(e).next().map(Item::Expr));
            }
            SyntaxKind::SelectExpr => self.branch_select(e, work),
            SyntaxKind::GuardStmt => {
                if let Some(other) = ast.node_of(e, SyntaxKind::Block) {
                    let after = self.at();
                    self.open(after);
                    self.block(other);
                    let l = self.close();
                    self.also(l);
                }
                work.extend(ast.nodes(e).nth(1).map(Item::Expr));
            }
            SyntaxKind::ForStmt
            | SyntaxKind::LoopStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt => {
                self.looped(e);
                if kind == SyntaxKind::ForStmt {
                    // Evaluated once, before the loop.
                    self.sequence(sequence(ast, e), work);
                }
            }
            SyntaxKind::VarStmt => {
                // A loop's next pass has a new variable.
                if let Some(v) = self.binds.get(&e) {
                    self.top.own.remove(v);
                }
                self.children(e, work);
            }
            SyntaxKind::LetStmt => {
                if !self.f.inert.contains(&e) {
                    self.children(e, work);
                }
            }
            SyntaxKind::ReturnStmt => {
                self.end();
                self.top.defers = Some(0);
                self.children(e, work);
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                let target = ast.parsed.loops.target(e).map(|t| t.node);
                let to = (self.loops.iter().rev())
                    .find(|l| target.is_none_or(|t| l.node == t))
                    .map(|l| {
                        let to = if kind == SyntaxKind::BreakStmt {
                            l.after
                        } else {
                            l.head
                        };
                        (to, l.height)
                    });
                // One that leaves no loop has its error.
                match to {
                    Some((to, height)) => {
                        self.go(to);
                        self.top.defers = earlier(self.top.defers, Some(height));
                    }
                    None => self.top.all = true,
                }
            }
            SyntaxKind::TodoExpr => self.end(),
            SyntaxKind::AssertStmt => {
                if assert_false(ast, e) {
                    self.end();
                }
                self.children(e, work);
            }
            SyntaxKind::CallExpr => {
                if self.never_calls.contains(&e) {
                    self.end();
                }
                self.children(e, work);
            }
            SyntaxKind::BinExpr if is_short_circuit(&ast, e) => {
                let mut kids = ast.nodes(e);
                work.extend(kids.next().map(Item::Expr));
                if let Some(right) = kids.next() {
                    self.maybe(right, work);
                }
            }
            _ => self.children(e, work),
        }
    }

    /// A block: its deferred calls run at its end, last first, and each is
    /// registered where it is written.
    fn block(&mut self, b: u32) {
        let mut stmts: Vec<u32> = Vec::new();
        for s in self.ast.nodes(b) {
            stmts.push(s);
            // Nothing after it runs.
            if self.f.stops.contains(&s) {
                break;
            }
        }
        let height = self.defers.len();
        for &s in &stmts {
            if self.ast.kind(s) == Some(SyntaxKind::DeferStmt) {
                self.register(s);
            }
        }
        if self.defers.len() > height && !self.f.stops.contains(&b) {
            self.top.defers = earlier(self.top.defers, Some(height));
        }
        for &s in stmts.iter().rev() {
            if self.ast.kind(s) == Some(SyntaxKind::DeferStmt) {
                self.reach_defer();
            } else {
                self.expr(s);
            }
        }
    }

    fn register(&mut self, s: u32) {
        let mut names: Vec<usize> = Vec::new();
        for ev in self.ast.tree().preorder_from(s) {
            let WalkEvent::Enter(n) = ev else { continue };
            if self.f.gone.contains(&n) {
                continue;
            }
            let plain = self.plain_names.get(&n).into_iter().flatten();
            for v in self.locals.get(&n).into_iter().chain(plain.map(|(v, _)| v)) {
                if self.f.vars.contains_key(v) && !names.contains(v) {
                    names.push(*v);
                }
            }
        }
        for &v in &names {
            self.deferred.entry(v).or_default().push(self.defers.len());
        }
        self.defers.push((s, names));
    }

    /// Reaches the last registered deferred call where it is written: what
    /// it reads when it runs is read later than all that comes before.
    fn reach_defer(&mut self) {
        let Some((s, names)) = self.defers.pop() else {
            return;
        };
        for v in &names {
            if let Some(at) = self.deferred.get_mut(v) {
                at.pop();
            }
        }
        let at = self.defers.len();
        if self.top.defers.is_some_and(|from| from <= at) {
            for v in names {
                self.read(v);
            }
            if self.f.vague.contains(&s) {
                self.top.all = true;
            }
        }
    }

    /// An `if`, walking an `else if` chain as a loop: it nests with no
    /// block between its links.
    fn branch_if(&mut self, e: u32) {
        let ast = self.ast;
        let after = self.at();
        let mut links: Vec<(u32, Option<u32>)> = Vec::new();
        let mut other = Some(e);
        while let Some(k) = other
            && ast.kind(k) == Some(SyntaxKind::IfExpr)
        {
            let mut kids = ast.nodes(k);
            let Some(cond) = kids.next() else {
                other = None;
                break;
            };
            links.push((cond, kids.next()));
            other = kids.next();
        }
        // What the links after the one being walked go on to.
        self.open(after);
        if let Some(k) = other {
            self.expr(k);
        }
        for (cond, then) in links.into_iter().rev() {
            if let Some(then) = then {
                self.open(after);
                self.expr(then);
                let l = self.close();
                self.also(l);
            }
            self.expr(cond);
        }
        let l = self.close();
        self.become_of(l);
    }

    /// The arms of a `match`; its value is the caller's to walk.
    fn branch_match(&mut self, e: u32) {
        let ast = self.ast;
        let bodies = ast
            .nodes(e)
            .filter(|&a| ast.kind(a) == Some(SyntaxKind::MatchArm))
            .filter_map(|a| ast.nodes(a).nth(1));
        self.arms(bodies.collect(), false);
    }

    /// Exactly one of `bodies` runs, or none when `skip`.
    fn arms(&mut self, bodies: Vec<u32>, skip: bool) {
        let after = self.at();
        if bodies.is_empty() {
            return;
        }
        self.open(after);
        if !skip {
            self.end();
        }
        for b in bodies {
            self.open(after);
            self.expr(b);
            let l = self.close();
            self.also(l);
        }
        let l = self.close();
        self.become_of(l);
    }

    /// A `select` (spec section 11 rules 3, 4 and 7): the guards run, and
    /// each arm's channel expression when its guard is true; then one body
    /// runs, or none when it is cancelled, which a `?` on it leaves by.
    fn branch_select(&mut self, e: u32, work: &mut Vec<Item>) {
        let ast = self.ast;
        let arms = select_arms(&ast, e);
        let bodies = arms.iter().filter_map(|a| a.body).collect();
        self.arms(bodies, !self.tried_selects.contains(&e));
        work.extend(arms.iter().filter_map(|a| a.guard).map(Item::Expr));
        for a in &arms {
            match (a.op, a.guard) {
                (Some(op), Some(_)) => self.maybe(op, work),
                (Some(op), None) => work.push(Item::Expr(op)),
                (None, _) => {}
            }
        }
    }

    /// A loop, without the sequence a `for` walks. The code after it counts
    /// as reachable from it, whatever its form.
    fn looped(&mut self, s: u32) {
        let ast = self.ast;
        let kids: Vec<u32> = ast.nodes(s).collect();
        let Some(&body) = kids
            .iter()
            .rev()
            .find(|&&k| ast.kind(k) == Some(SyntaxKind::Block))
        else {
            return;
        };
        let test = match ast.kind(s) {
            Some(SyntaxKind::WhileStmt) => kids.first().copied(),
            Some(SyntaxKind::WhileLetStmt) => kids.get(1).copied(),
            _ => None,
        };
        let after = self.at();
        self.open(after);
        let head = self.at();
        // Every read of one pass reaches the next pass's start, so one
        // silent pass finds all that the next pass reads.
        let report = std::mem::replace(&mut self.report, false);
        let pass = self.pass(s, body, after, head);
        self.also(pass);
        if let Some(t) = test {
            self.expr(t);
        }
        self.report = report;
        if report {
            let pass = self.pass(s, body, after, head);
            if let Some(t) = test {
                self.open(after);
                self.also(pass);
                self.expr(t);
                self.close();
            }
        }
        let l = self.close();
        self.become_of(l);
    }

    /// One pass over a loop's body, which goes on to layer `head`.
    fn pass(&mut self, s: u32, body: u32, after: usize, head: usize) -> Layer {
        self.loops.push(Loop {
            node: s,
            after,
            head,
            height: self.defers.len(),
        });
        self.open(head);
        self.block(body);
        self.loops.pop();
        self.close()
    }
}

/// The first of two indices from which deferred calls run.
fn earlier(a: Option<usize>, b: Option<usize>) -> Option<usize> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

fn is_body(k: SyntaxKind) -> bool {
    matches!(
        k,
        SyntaxKind::FnDecl
            | SyntaxKind::Lambda
            | SyntaxKind::LawDecl
            | SyntaxKind::Clause
            | SyntaxKind::ConstDecl
    )
}

pub(super) fn is_type(ast: Ast<'_>, n: u32) -> bool {
    ast.kind(n).is_some_and(SyntaxKind::is_type)
}

/// Expression `n`, out of its parentheses.
pub(super) fn bare(ast: Ast<'_>, mut n: u32) -> u32 {
    while ast.kind(n) == Some(SyntaxKind::ParenExpr)
        && let Some(k) = ast.nodes(n).next()
    {
        n = k;
    }
    n
}

fn assert_false(ast: Ast<'_>, n: u32) -> bool {
    ast.nodes(n).next().is_some_and(|c| {
        ast.kind(c) == Some(SyntaxKind::Literal) && ast.has_keyword(c, Keyword::False)
    })
}

/// What a `for` walks: one expression, or a range's two bounds.
fn sequence(ast: Ast<'_>, s: u32) -> Vec<u32> {
    let mut kids: Vec<u32> = ast.nodes(s).skip(1).collect();
    kids.retain(|&k| Some(k) != ast.node_of(s, SyntaxKind::Block));
    kids
}

/// The value of `let _ = v`.
pub(super) fn discarded(ast: Ast<'_>, n: u32) -> Option<u32> {
    let mut kids = ast.nodes(n);
    let pattern = kids.next()?;
    if ast.kind(pattern) != Some(SyntaxKind::WildcardPat) {
        return None;
    }
    kids.last().filter(|&v| !is_type(ast, v))
}

/// The name a `for`'s sequence starts from: `ys` in `ys` and `ys.seq()`.
fn walked_root(ast: Ast<'_>, seq: u32) -> u32 {
    let mut e = seq;
    while matches!(
        ast.kind(e),
        Some(SyntaxKind::CallExpr | SyntaxKind::FieldExpr | SyntaxKind::ParenExpr)
    ) {
        match ast.nodes(e).next() {
            Some(k) => e = k,
            None => break,
        }
    }
    e
}

/// The place `var` statement `stmt` copies, as it is written: a name or a
/// field path.
fn copied_from(ast: Ast<'_>, stmt: u32) -> Option<String> {
    let v = ast.nodes(stmt).last().filter(|&v| !is_type(ast, v))?;
    let (root, fields) = path_names(ast, v)?;
    let name = if ast.has_keyword(root, Keyword::SelfValue) {
        "self"
    } else {
        ast.text(ast.lower(root)?)
    };
    Some(
        std::iter::once(name.to_string())
            .chain(fields)
            .collect::<Vec<_>>()
            .join("."),
    )
}
