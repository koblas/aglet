//! `task-locked-value-stale` and `task-locked-read-split` (spec section 11,
//! "Shared state"): two openings of one shared `Locked` cell in one body,
//! where the second rests on what the first saw. Design note 1089 holds the
//! terms used here: opening, cell, look, seen local, part.
//!
//! Each function body and each function literal is judged alone, in one pass
//! over its source order. The pass keeps, for each local, the parts of the
//! looks it was made from. Whatever is not known to be a mistake is left
//! alone.

use super::Walk;
use super::linear::path_names;
use super::place::{Place, Root, meet};
use super::unread::{bare, discarded, is_type};
use crate::std_lib::CALLER;
use crate::syntax::Ast;
use crate::types::ty::{Def, Ty};
use agl_syntax::diag::{Related, Severity};
use agl_syntax::{Diagnostic, Span, SyntaxKind};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::Bound;
use std::rc::Rc;

/// The most fields kept of one part's path: a longer one stays at the field
/// it reached.
const MOST_FIELDS: usize = 16;

/// The most names followed from a cell to the name it was first given.
const MOST_ALIASES: usize = 16;

/// A field path, outermost field first.
type Path<'a> = Vec<&'a str>;

/// Where a part comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// The look with this index.
    Look(usize),
    /// The parameter of the literal that is walked.
    Param,
}

/// A part of a cell's value: the field at `path`, or all of it when empty.
#[derive(Clone, PartialEq, Eq)]
struct Part<'a> {
    from: Origin,
    path: Path<'a>,
}

/// What a value was made from, as an index into [`Sources`]. `None` when no
/// part is in it.
type Made = Option<usize>;

enum Source<'a> {
    Part(Part<'a>),
    /// Two others together.
    Both(usize, usize),
    /// What a call that can wait was given.
    Waited(usize),
}

/// What the values of one body were made from. A value made from two others
/// points at theirs, so noting it costs the same however many looks are
/// behind it.
#[derive(Default)]
struct Sources<'a> {
    /// Each with whether a part of the parameter is in it.
    all: Vec<(Source<'a>, bool)>,
}

impl<'a> Sources<'a> {
    fn add(&mut self, source: Source<'a>) -> usize {
        let param = match &source {
            Source::Part(p) => p.from == Origin::Param,
            Source::Both(a, b) => self.has_param(Some(*a)) || self.has_param(Some(*b)),
            Source::Waited(of) => self.has_param(Some(*of)),
        };
        self.all.push((source, param));
        self.all.len() - 1
    }

    /// What a value made from both is made from: `a` when they are the same.
    fn both(&mut self, a: Made, b: Made) -> Made {
        let (Some(x), Some(y)) = (a, b) else {
            return a.or(b);
        };
        let same = x == y || self.part(x).is_some_and(|p| self.part(y) == Some(p));
        Some(if same {
            x
        } else {
            self.add(Source::Both(x, y))
        })
    }

    /// The one part that `made` is, when it is one.
    fn part(&self, made: usize) -> Option<&Part<'a>> {
        match self.all.get(made)? {
            (Source::Part(p), _) => Some(p),
            _ => None,
        }
    }

    /// Whether a part of the parameter is in `made`.
    fn has_param(&self, made: Made) -> bool {
        (made.and_then(|m| self.all.get(m))).is_some_and(|&(_, param)| param)
    }

    /// Each part in `made`. Those that went through a call that can wait are
    /// left out unless `waited`.
    fn parts(&self, made: impl IntoIterator<Item = Made>, waited: bool) -> Vec<&Part<'a>> {
        let mut parts = Vec::new();
        let mut work: Vec<usize> = made.into_iter().flatten().collect();
        if work.is_empty() {
            return parts;
        }
        let mut seen = vec![false; self.all.len()];
        while let Some(m) = work.pop() {
            if seen.get_mut(m).is_none_or(|s| std::mem::replace(s, true)) {
                continue;
            }
            match self.all.get(m) {
                Some((Source::Part(p), _)) => parts.push(p),
                Some((Source::Both(a, b), _)) => work.extend([*a, *b]),
                Some((Source::Waited(of), _)) if waited => work.push(*of),
                _ => {}
            }
        }
        parts
    }
}

/// What an expression was made from, while it is walked.
#[derive(Clone, Copy, Default)]
struct Value {
    made: Made,
    /// The expression that is its one part, not only made from it.
    whole: Option<u32>,
}

/// What a local was made from.
#[derive(Clone, Copy)]
struct Seen {
    made: usize,
    /// The local is its one part, so a field of it is a field of that part.
    exact: bool,
}

/// What a walked literal given to `with` does.
struct Literal<'a> {
    /// The paths of its parameter that it changes: none for a look.
    changes: BTreeSet<Path<'a>>,
    /// What the values it puts in place of old ones, none of them made from
    /// the parameter, were made from.
    overwrites: Made,
    /// The paths of its parameter in the values it returns.
    looked: BTreeSet<Path<'a>>,
    /// It returns one value, which is a part of its parameter.
    exact: bool,
    /// It returns a value, and only ones made from its parameter.
    answers: bool,
    /// When it looks at its parameter again before it changes it: what the
    /// condition that does so was made from.
    again: Made,
}

/// A literal while it is walked.
struct Open {
    param: usize,
    /// The expressions whose values it returns, not walked yet.
    tails: HashSet<u32>,
    overwrites: Made,
    /// Each value it returns, and whether that value is its one part.
    returned: Vec<(Made, bool)>,
    /// What each condition and scrutinee was made from, with what the
    /// literals in it name.
    tests: HashMap<u32, Made>,
    /// The locals made from the parameter.
    derived: HashSet<usize>,
}

/// The changing `with`s on one cell that no wait follows, each by its start
/// and its call.
struct Changed<'a> {
    /// The count of waits before them.
    waits: usize,
    last: (u32, u32),
    /// The last one that changes each path.
    paths: BTreeMap<Path<'a>, (u32, u32)>,
}

impl<'a> Changed<'a> {
    /// The last call that changed something of the part at `path`.
    fn at(&self, path: &[&'a str]) -> Option<u32> {
        if path.is_empty() {
            return Some(self.last.1);
        }
        let around = (0..=path.len()).filter_map(|n| self.paths.get(path.get(..n)?));
        let after = (Bound::Excluded(path), Bound::Unbounded);
        let inside = (self.paths.range::<[&'a str], _>(after))
            .take_while(|(p, _)| p.starts_with(path))
            .map(|(_, call)| call);
        around.chain(inside).max().map(|&(_, call)| call)
    }
}

/// For each cell and part of it, the count of looks before the last `with`
/// that changed the part and decided again: a later change rests on that
/// `with`, not on those looks.
type Decided<'a> = HashMap<(usize, Path<'a>), usize>;

fn add_decided<'a>(to: &mut Decided<'a>, more: Decided<'a>) {
    if to.is_empty() {
        *to = more;
        return;
    }
    for (part, looks) in more {
        let at = to.entry(part).or_default();
        *at = looks.max(*at);
    }
}

/// A stretch of source that a `with` or a `read` may sit in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Extent {
    Block,
    /// A branch, a match arm or a loop's body.
    Arm,
    /// A loop with its header, or a deferred call: what is before it is not
    /// what runs right before what is in it.
    Apart,
}

/// An open [`Extent`].
struct Region<'a> {
    extent: Extent,
    /// The looks that decided that this place is reached.
    why: Made,
    changed: HashMap<usize, Changed<'a>>,
    decided: Decided<'a>,
    /// Where the log of assignments was when it was opened.
    log: usize,
}

/// A statement or expression with branches, once its condition is walked.
struct Fork<'a> {
    node: u32,
    value: Value,
    /// Its scrutinee is a look's `Result`: it tests for `Cancelled`.
    straight: bool,
    /// A branch of it has a jump out of it or a call that never returns.
    exits: bool,
    /// What decided the exits of its `else if`s.
    chained: Made,
    /// The branches that run to their end.
    falls: usize,
    /// The locals assigned in those, each with how many of them assign it
    /// and what it was made from at their ends.
    ends: BTreeMap<usize, (usize, Option<Seen>)>,
    /// What each of those decided again.
    decided: Decided<'a>,
}

#[derive(Clone, Copy)]
enum Step {
    Node(u32),
    /// A value of its own starts.
    Fresh,
    /// The value of a `let` or `var` ended.
    Bound(u32),
    /// The value of an assignment ended.
    Assigned(u32),
    /// The value a `return` or the end of a literal gives ended.
    Returned(u32),
    /// The last argument of an `insert` or a `replace` call ended.
    Put(u32),
    /// The condition or scrutinee (the second node) of a fork ended.
    Tested(u32, Option<u32>),
    /// A pattern takes the scrutinee's value.
    Matched(u32),
    Open(Extent),
    /// The innermost region, whose code is this node, ended.
    Close(u32),
    /// All branches of the innermost fork ended.
    Joined,
    Called(u32),
    /// A call that can wait ended, and its value.
    Waited,
}

/// The locals that hold a cell that no other task is known to have: one made
/// in the body, one that a call gave, or a value with such a cell in it.
#[derive(Default)]
struct Private {
    /// Each with the outermost body that runs in its task.
    locals: HashMap<usize, u32>,
    /// Each body read so far, with its outermost one.
    bodies: HashMap<u32, u32>,
}

/// The walk of one body.
struct Flow<'w, 'e, 'a> {
    w: &'w Walk<'e, 'a>,
    ast: Ast<'a>,
    /// The `FnDecl` or `Lambda`.
    body: u32,
    private: &'w Private,
    /// Each place the body changes.
    changed: HashSet<Place<'a>>,
    /// The literals it gives to `with`.
    given: HashSet<u32>,
    literals: HashMap<u32, Rc<Literal<'a>>>,
    cells: HashMap<Place<'a>, usize>,
    /// Each look: its cell and its call.
    looks: Vec<(usize, u32)>,
    sources: Sources<'a>,
    seen: HashMap<usize, Seen>,
    /// Each assignment that changed what a local was made from, with what
    /// that was before.
    log: Vec<(usize, Option<Seen>)>,
    values: Vec<Value>,
    regions: Vec<Region<'a>>,
    forks: Vec<Fork<'a>>,
    steps: Vec<Step>,
    /// The literal that is walked, if one is.
    open: Option<Open>,
    /// The calls so far that can wait.
    waits: usize,
    /// Each stale `with`, with the first look it rests on.
    stale: Vec<(u32, u32)>,
    /// The looks that those rest on.
    rested: HashSet<u32>,
    /// Each split `read`, with the `with` before it.
    split: Vec<(u32, u32)>,
}

impl<'a> Walk<'_, 'a> {
    /// Reports each stale change and each split read of the file.
    pub(super) fn stale_looks(&mut self) {
        let mut bodies: BTreeMap<u32, usize> = BTreeMap::new();
        for (&callee, fact) in &self.facts.std {
            if fact.owner == "Locked"
                && fact.method
                && let Some(b) = self.body_of(callee)
            {
                *bodies.entry(b).or_default() += 1;
            }
        }
        bodies.retain(|_, openings| *openings > 1);
        if bodies.is_empty() {
            return;
        }
        let mut errors: Vec<u32> = (self.out.iter())
            .filter(|d| d.severity == Severity::Error && !agl_syntax::codes::is_format(d.code))
            .map(|d| d.span.start)
            .collect();
        errors.sort_unstable();
        let mut found = Vec::new();
        let mut private = Private::default();
        for b in bodies.into_keys() {
            let span = self.ast.span(b);
            let at = errors.partition_point(|&e| e < span.start);
            if errors.get(at).is_none_or(|&e| e >= span.end) {
                self.note_private(b, &mut private);
                Flow::new(self, b, &private).judge(&mut found);
            }
        }
        self.out.append(&mut found);
    }

    /// The function or function literal that node `n` is directly in.
    fn body_of(&self, n: u32) -> Option<u32> {
        let mut at = n;
        loop {
            at = self.origins().parent(at)?;
            match self.ast.kind(at)? {
                SyntaxKind::FnDecl | SyntaxKind::Lambda => return Some(at),
                SyntaxKind::Clause
                | SyntaxKind::LawDecl
                | SyntaxKind::ConstDecl
                | SyntaxKind::BenchDecl => return None,
                _ => {}
            }
        }
    }

    /// The body around literal `body`, when the literal is written as the
    /// argument of a method that runs it in the calling task.
    fn runs_in(&self, body: u32) -> Option<u32> {
        let ast = self.ast;
        if ast.kind(body)? != SyntaxKind::Lambda {
            return None;
        }
        let origins = self.origins();
        let mut call = origins.parent(body)?;
        while matches!(
            ast.kind(call)?,
            SyntaxKind::ParenExpr | SyntaxKind::Arg | SyntaxKind::ArgList
        ) {
            call = origins.parent(call)?;
        }
        let (_, owner, name) = self.std_receiver(call)?;
        (owner == CALLER && matches!(name, "isolate" | "within" | "shielded"))
            .then(|| self.body_of(body))
            .flatten()
    }

    /// Notes the private locals of `body`, and of the bodies around it that
    /// run in its task.
    fn note_private(&self, body: u32, private: &mut Private) {
        let ast = self.ast;
        let mut chain = vec![body];
        let mut outermost = body;
        while let Some(up) = self.runs_in(outermost) {
            chain.push(up);
            outermost = up;
        }
        for b in chain.into_iter().rev() {
            if private.bodies.insert(b, outermost).is_some() {
                continue;
            }
            let mut lets: Vec<u32> = (outside_literals(ast, b).into_iter())
                .filter(|&n| matches!(ast.kind(n), Some(SyntaxKind::LetStmt | SyntaxKind::VarStmt)))
                .collect();
            // A value names only what is bound before it.
            lets.sort_by_key(|&n| ast.span(n).start);
            for stmt in lets {
                let Some(value) = value_of(ast, stmt) else {
                    continue;
                };
                let hides = outside_literals(ast, value).into_iter().any(|n| {
                    ast.kind(n) == Some(SyntaxKind::CallExpr) && !constructs(ast, n)
                        || (self
                            .res
                            .locals
                            .get(&n)
                            .and_then(|id| private.locals.get(id)))
                            == Some(&outermost)
                });
                if hides {
                    let names = self.names_bound(bound_at(ast, stmt));
                    (private.locals).extend(names.into_iter().map(|id| (id, outermost)));
                }
            }
        }
    }

    /// The locals that pattern or `var` statement `p` binds.
    fn names_bound(&self, p: u32) -> Vec<usize> {
        let mut names = Vec::new();
        let mut work = vec![p];
        while let Some(n) = work.pop() {
            names.extend(self.res.binds.get(&n));
            if self.ast.kind(n) != Some(SyntaxKind::VarStmt) {
                work.extend(self.ast.nodes(n));
            }
        }
        names
    }

    /// The parameter and the paths of it that literal `l` changes. `None`
    /// when its parameter has no name.
    fn literal_changes(&self, l: u32) -> Option<(usize, Vec<(u32, Path<'a>)>)> {
        let ast = self.ast;
        let list = ast.node_of(l, SyntaxKind::LamParamList)?;
        let param = *self.res.binds.get(&ast.nodes(list).next()?)?;
        let mut changes = Vec::new();
        let mut work = vec![l];
        while let Some(n) = work.pop() {
            for at in self.written(n) {
                if let Some(p) = self.place_from(at)
                    && p.root == Root::Local(param)
                {
                    changes.push((n, p.fields));
                }
            }
            work.extend(ast.nodes(n));
        }
        Some((param, changes))
    }

    /// The places that node `n` itself changes.
    fn written(&self, n: u32) -> Vec<u32> {
        match self.ast.kind(n) {
            Some(SyntaxKind::AssignStmt) => self.ast.nodes(n).take(1).collect(),
            Some(SyntaxKind::CallExpr) => self.changed_places(n),
            _ => Vec::new(),
        }
    }

    /// The place `e` starts at, up to the first step that is no field.
    fn place_from(&self, e: u32) -> Option<Place<'a>> {
        let ast = self.ast;
        let (mut at, mut top) = (e, e);
        while ast.kind(at)? != SyntaxKind::NameExpr {
            let step = ast.kind(at)? == SyntaxKind::ParenExpr
                || ast.kind(at)? == SyntaxKind::FieldExpr && ast.lower(at).is_some();
            at = ast.nodes(at).next()?;
            if !step {
                top = at;
            }
        }
        self.place(top)
    }

    /// The value of the `let` that binds local `id` to a bare name.
    fn let_value(&self, id: usize) -> Option<u32> {
        let origins = self.origins();
        let binder = origins.binder(id)?;
        let stmt = origins.parent(binder)?;
        let plain = self.ast.kind(binder) == Some(SyntaxKind::BindPat)
            && self.ast.kind(stmt) == Some(SyntaxKind::LetStmt);
        value_of(self.ast, stmt).filter(|_| plain)
    }

    /// The literal that `with` call `call` is given, directly or through a
    /// `let`.
    fn given_literal(&self, call: u32) -> Option<u32> {
        let ast = self.ast;
        let list = ast.node_of(call, SyntaxKind::ArgList)?;
        let arg = ast.nodes(list).last()?;
        let mut f = bare(ast, ast.nodes(arg).last()?);
        if let Some(&id) = self.res.locals.get(&f) {
            f = bare(ast, self.let_value(id)?);
        }
        (ast.kind(f) == Some(SyntaxKind::Lambda)).then_some(f)
    }

    /// Whether call `n` can wait for another task (TK-3): it is given
    /// authority, and is no opening, log line or look at the clock.
    fn can_wait(&self, n: u32) -> bool {
        let quick = (self.std_receiver(n)).is_some_and(|(_, owner, name)| {
            matches!(owner, "Locked" | "Log") || (owner, name) == ("Clock", "now")
        });
        !quick && !self.pure_call(n)
    }
}

/// The value of a `let`, a `var` or an assignment.
fn value_of(ast: Ast<'_>, stmt: u32) -> Option<u32> {
    let kids = usize::from(ast.kind(stmt) != Some(SyntaxKind::VarStmt));
    ast.nodes(stmt)
        .skip(kids)
        .last()
        .filter(|&v| !is_type(ast, v))
}

/// What a `let` or `var` statement binds its value to: a pattern, or itself.
fn bound_at(ast: Ast<'_>, stmt: u32) -> u32 {
    match ast.kind(stmt) {
        Some(SyntaxKind::VarStmt) => stmt,
        _ => ast.nodes(stmt).next().unwrap_or(stmt),
    }
}

/// Whether call `n` is of a constructor.
fn constructs(ast: Ast<'_>, n: u32) -> bool {
    let callee = ast.nodes(n).next();
    callee.is_some_and(|c| ast.upper(c).is_some() && ast.lower(c).is_none())
}

fn is_loop(ast: Ast<'_>, n: u32) -> bool {
    matches!(
        ast.kind(n),
        Some(
            SyntaxKind::ForStmt
                | SyntaxKind::LoopStmt
                | SyntaxKind::WhileStmt
                | SyntaxKind::WhileLetStmt
        )
    )
}

/// Node `n` and the nodes under it, but for those in a literal under it.
fn outside_literals(ast: Ast<'_>, n: u32) -> Vec<u32> {
    let mut all = vec![n];
    let mut at = 0;
    while let Some(&k) = all.get(at) {
        if k == n || ast.kind(k) != Some(SyntaxKind::Lambda) {
            all.extend(ast.nodes(k));
        }
        at += 1;
    }
    all
}

/// The branches of fork `n`, and whether one of them always runs.
fn branches(ast: Ast<'_>, n: u32) -> (Vec<u32>, bool) {
    let kids: Vec<u32> = ast.nodes(n).skip(1).collect();
    match ast.kind(n) {
        Some(SyntaxKind::IfExpr) => {
            let both = kids.len() > 1;
            (kids, both)
        }
        Some(SyntaxKind::MatchExpr) => (kids, true),
        _ => (
            ast.node_of(n, SyntaxKind::Block).into_iter().collect(),
            false,
        ),
    }
}

impl<'w, 'e, 'a> Flow<'w, 'e, 'a> {
    /// `private` has the locals of `body`.
    fn new(w: &'w Walk<'e, 'a>, body: u32, private: &'w Private) -> Self {
        let mut flow = Flow {
            w,
            ast: w.ast,
            body,
            private,
            changed: HashSet::new(),
            given: HashSet::new(),
            literals: HashMap::new(),
            cells: HashMap::new(),
            looks: Vec::new(),
            sources: Sources::default(),
            seen: HashMap::new(),
            log: Vec::new(),
            values: vec![Value::default()],
            regions: Vec::new(),
            forks: Vec::new(),
            steps: Vec::new(),
            open: None,
            waits: 0,
            stale: Vec::new(),
            rested: HashSet::new(),
            split: Vec::new(),
        };
        for n in outside_literals(w.ast, body) {
            for at in w.written(n) {
                flow.changed.extend(w.place_from(at));
            }
            if matches!(w.std_receiver(n), Some((_, "Locked", "with"))) {
                flow.given.extend(w.given_literal(n));
            }
        }
        flow
    }

    fn judge(mut self, out: &mut Vec<Diagnostic>) {
        let Some(block) = self.ast.node_of(self.body, SyntaxKind::Block) else {
            return;
        };
        self.walk(block);
        for &(call, look) in &self.stale {
            let message = format!(
                "this change to `{}` rests on an earlier look at it, and another task may change it in between: look and change in one `with`",
                self.cell_name(call)
            );
            out.push(self.report(
                ("task-locked-value-stale", call, message),
                (look, "looked at here"),
            ));
        }
        for &(read, with) in self.split.iter().filter(|(r, _)| !self.rested.contains(r)) {
            let message = format!(
                "another task may change `{}` between the `with` before this `read` and the `read`: return the value from the `with`",
                self.cell_name(read)
            );
            out.push(self.report(
                ("task-locked-read-split", read, message),
                (with, "changed here"),
            ));
        }
    }

    /// An error at the method name of a call, related to that of another.
    fn report(
        &self,
        (code, at, message): (&'static str, u32, String),
        (earlier, what): (u32, &str),
    ) -> Diagnostic {
        let mut d = Diagnostic::error(code, self.method_span(at), message);
        d.related.push(Related {
            span: self.method_span(earlier),
            message: what.to_string(),
        });
        d
    }

    fn method_span(&self, call: u32) -> Span {
        let name = (self.ast.nodes(call).next()).and_then(|c| self.ast.lower(c));
        name.map_or_else(|| self.ast.span(call), |t| self.ast.token_span(t))
    }

    /// The receiver of opening `call`, as it is written.
    fn cell_name(&self, call: u32) -> String {
        let recv = self.w.std_receiver(call).map_or(call, |(r, _, _)| r);
        self.ast.one_line(self.ast.span(bare(self.ast, recv)))
    }

    /// Walks `block` and all it runs.
    fn walk(&mut self, block: u32) {
        let outer = std::mem::replace(&mut self.steps, vec![Step::Node(block)]);
        while let Some(s) = self.steps.pop() {
            self.step(s);
        }
        self.steps = outer;
    }

    /// Puts `next` before the steps still to do.
    fn first(&mut self, next: &[Step]) {
        self.steps.extend(next.iter().rev());
    }

    fn step(&mut self, s: Step) {
        match s {
            Step::Node(n) => self.node(n),
            Step::Fresh => self.values.push(Value::default()),
            Step::Bound(stmt) => {
                let v = self.end_value();
                let whole = v.whole.is_some() && v.whole == value_of(self.ast, stmt);
                self.bind(bound_at(self.ast, stmt), v.made, whole);
            }
            Step::Assigned(stmt) => self.assigned(stmt),
            Step::Returned(n) => {
                let v = self.end_value();
                if let Some(open) = &mut self.open {
                    open.returned.push((v.made, v.whole == Some(n)));
                }
            }
            Step::Put(call) => {
                let v = self.end_value();
                let root = (self.w.std_receiver(call))
                    .and_then(|(r, _, _)| self.w.place_from(r))
                    .map(|p| p.root);
                self.overwrite(root, v.made);
            }
            Step::Tested(n, of) => self.tested(n, of),
            Step::Matched(p) => self.matched(p),
            Step::Open(extent) => {
                let why = match self.forks.last() {
                    Some(f)
                        if extent == Extent::Arm
                            && !f.straight
                            && !matches!(
                                self.ast.kind(f.node),
                                Some(SyntaxKind::GuardStmt | SyntaxKind::ForStmt)
                            ) =>
                    {
                        f.value.made
                    }
                    _ => None,
                };
                self.regions.push(Region {
                    extent,
                    why,
                    changed: HashMap::new(),
                    decided: HashMap::new(),
                    log: self.log.len(),
                });
            }
            Step::Close(n) => self.close(n),
            Step::Joined => self.joined(),
            Step::Called(n) => self.called(n),
            Step::Waited => {
                let v = self.values.pop().unwrap_or_default();
                let made = v.made.map(|m| self.sources.add(Source::Waited(m)));
                self.hold(Value { made, whole: None });
                if self.open.is_none() {
                    self.waits += 1;
                }
            }
        }
    }

    /// Ends the innermost value: what it holds, the value around it holds.
    fn end_value(&mut self) -> Value {
        let v = self.values.pop().unwrap_or_default();
        self.hold(v);
        v
    }

    /// The value that is walked holds `v`.
    fn hold(&mut self, v: Value) {
        if let Some(up) = self.values.last_mut().filter(|_| v.made.is_some()) {
            up.whole = v.whole.filter(|_| up.made.is_none());
            up.made = self.sources.both(up.made, v.made);
        }
    }

    fn node(&mut self, n: u32) {
        if self.open.as_mut().is_some_and(|o| o.tails.remove(&n)) {
            self.first(&[Step::Fresh, Step::Node(n), Step::Returned(n)]);
            return;
        }
        let ast = self.ast;
        let Some(kind) = ast.kind(n) else { return };
        let kids: Vec<u32> = ast.nodes(n).collect();
        let mut next: Vec<Step> = Vec::new();
        match kind {
            SyntaxKind::Lambda => {
                if self.open.is_some() {
                    // What it gives is made from the parameter it names.
                    for s in self.named_under(n) {
                        if self.sources.has_param(Some(s.made)) {
                            self.note(s.made, false, n);
                        }
                    }
                } else if self.given.contains(&n) {
                    self.literal(n);
                }
            }
            SyntaxKind::NameExpr => {
                let seen = (self.w.res.locals.get(&n)).and_then(|id| self.seen.get(id));
                if let Some(&s) = seen {
                    self.note(s.made, s.exact, n);
                }
            }
            SyntaxKind::Block => {
                next.push(Step::Open(Extent::Block));
                next.extend(kids.into_iter().map(Step::Node));
                next.push(Step::Close(n));
            }
            SyntaxKind::LetStmt | SyntaxKind::VarStmt | SyntaxKind::AssignStmt => {
                next.push(Step::Fresh);
                next.extend(value_of(ast, n).map(Step::Node));
                next.push(match kind {
                    SyntaxKind::AssignStmt => Step::Assigned(n),
                    _ => Step::Bound(n),
                });
            }
            SyntaxKind::IfExpr | SyntaxKind::MatchExpr => {
                let (arms, _) = branches(ast, n);
                next.push(Step::Fresh);
                next.extend(kids.first().map(|&c| Step::Node(c)));
                next.push(Step::Tested(n, kids.first().copied()));
                for a in arms {
                    next.push(Step::Open(Extent::Arm));
                    let mut code = a;
                    if ast.kind(a) == Some(SyntaxKind::MatchArm) {
                        let mut parts = ast.nodes(a);
                        next.extend(parts.next().map(Step::Matched));
                        for k in parts {
                            next.push(Step::Node(k));
                            code = k;
                        }
                    } else {
                        next.push(Step::Node(a));
                    }
                    next.push(Step::Close(code));
                }
                next.push(Step::Joined);
            }
            SyntaxKind::GuardStmt => {
                let value = kids.get(1).copied();
                next.push(Step::Fresh);
                next.extend(value.map(Step::Node));
                next.push(Step::Tested(n, value));
                if let Some(b) = ast.node_of(n, SyntaxKind::Block) {
                    next.extend([Step::Open(Extent::Arm), Step::Node(b), Step::Close(b)]);
                }
                next.push(Step::Joined);
            }
            SyntaxKind::ForStmt
            | SyntaxKind::LoopStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt => {
                let body = ast.node_of(n, SyntaxKind::Block);
                let names = matches!(kind, SyntaxKind::ForStmt | SyntaxKind::WhileLetStmt);
                let pattern = kids.first().copied().filter(|_| names);
                let head: Vec<u32> = (kids.into_iter())
                    .skip(usize::from(names))
                    .filter(|&k| Some(k) != body)
                    .collect();
                next.extend([Step::Open(Extent::Apart), Step::Fresh]);
                next.extend(head.iter().map(|&h| Step::Node(h)));
                next.push(Step::Tested(n, head.first().copied()));
                if let Some(b) = body {
                    next.push(Step::Open(Extent::Arm));
                    next.extend(pattern.map(Step::Matched));
                    next.extend([Step::Node(b), Step::Close(b)]);
                }
                next.extend([Step::Joined, Step::Close(n)]);
            }
            SyntaxKind::SelectExpr => {
                next.extend([Step::Fresh, Step::Tested(n, None)]);
                for a in crate::syntax::select_arms(&ast, n) {
                    next.push(Step::Open(Extent::Arm));
                    let code = [a.op, a.guard, a.body];
                    next.extend(code.into_iter().flatten().map(Step::Node));
                    next.push(Step::Close(a.body.unwrap_or(n)));
                }
                next.push(Step::Joined);
            }
            SyntaxKind::DeferStmt => {
                next.push(Step::Open(Extent::Apart));
                next.extend(kids.into_iter().map(Step::Node));
                next.push(Step::Close(n));
            }
            SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt => {
                let label = ast.lower(n).map(|t| ast.text(t));
                for f in self.forks.iter_mut().rev() {
                    let own = ast.lower(f.node).map(|t| ast.text(t));
                    if is_loop(ast, f.node) && (label.is_none() || label == own) {
                        break;
                    }
                    f.exits = true;
                }
            }
            SyntaxKind::ReturnStmt => {
                self.leave();
                next.extend(kids.into_iter().map(Step::Node));
            }
            SyntaxKind::CallExpr => {
                let waits = self.w.can_wait(n);
                next.extend(waits.then_some(Step::Fresh));
                let put = matches!(
                    self.w.std_receiver(n),
                    Some((_, "Map" | "SortedMap", "insert") | (_, "List", "replace"))
                );
                let args = ast.node_of(n, SyntaxKind::ArgList);
                let last = args.and_then(|l| ast.nodes(l).last()).filter(|_| put);
                next.extend(
                    kids.iter()
                        .filter(|&&k| Some(k) != args)
                        .map(|&k| Step::Node(k)),
                );
                for a in args.into_iter().flat_map(|l| ast.nodes(l)) {
                    if Some(a) == last {
                        next.extend([Step::Fresh, Step::Node(a), Step::Put(n)]);
                    } else {
                        next.push(Step::Node(a));
                    }
                }
                next.push(Step::Called(n));
                next.extend(waits.then_some(Step::Waited));
            }
            _ => next.extend(kids.into_iter().map(Step::Node)),
        }
        self.first(&next);
    }

    /// The function ends here, so each fork around this point has an exit.
    fn leave(&mut self) {
        for f in &mut self.forks {
            f.exits = true;
        }
    }

    /// The seen locals that code under `n` names, in literals too.
    fn named_under(&self, n: u32) -> Vec<Seen> {
        let mut seen = Vec::new();
        let mut work = vec![n];
        while let Some(k) = work.pop() {
            seen.extend((self.w.res.locals.get(&k)).and_then(|id| self.seen.get(id)));
            work.extend(self.ast.nodes(k));
        }
        seen
    }

    /// The value that is walked holds `made`, named by expression `e`. When
    /// `e` is `exact`ly its one part, the fields taken of it narrow the part.
    fn note(&mut self, made: usize, exact: bool, e: u32) {
        let part = self.sources.part(made).filter(|_| exact).cloned();
        let v = match part {
            Some(mut part) => {
                let (path, top) = self.fields_of(e);
                let taken = !path.is_empty();
                part.path.extend(path);
                let kept = part.path.len() <= MOST_FIELDS;
                part.path.truncate(MOST_FIELDS);
                Value {
                    made: Some(if taken {
                        self.sources.add(Source::Part(part))
                    } else {
                        made
                    }),
                    whole: kept.then_some(top),
                }
            }
            None => Value {
                made: Some(made),
                whole: None,
            },
        };
        self.hold(v);
    }

    /// The fields taken one after another of expression `e`, and the
    /// outermost expression that is still that part.
    fn fields_of(&self, e: u32) -> (Path<'a>, u32) {
        let ast = self.ast;
        let origins = self.w.origins();
        let mut path: Path<'a> = Vec::new();
        let mut at = e;
        while let Some(up) = origins.parent(at) {
            match ast.kind(up) {
                Some(SyntaxKind::ParenExpr) => {}
                // The `?` on the look, not one on a part of the value.
                Some(SyntaxKind::TryExpr) if path.is_empty() => {}
                Some(SyntaxKind::FieldExpr) => {
                    let called = origins.parent(up).is_some_and(|c| {
                        ast.kind(c) == Some(SyntaxKind::CallExpr) && ast.nodes(c).next() == Some(up)
                    });
                    match ast.lower(up).filter(|_| !called) {
                        Some(name) => path.push(ast.text(name)),
                        None => break,
                    }
                }
                _ => break,
            }
            at = up;
        }
        (path, at)
    }

    /// Notes in the open literal that local `id` is made from its parameter.
    fn derive(&mut self, id: usize, made: usize) {
        if let Some(open) = &mut self.open
            && self.sources.has_param(Some(made))
        {
            open.derived.insert(id);
        }
    }

    /// Binds the names of pattern or statement `p` to a value made from
    /// `made`. `exact` says that the value is its one part.
    fn bind(&mut self, p: u32, made: Made, exact: bool) {
        let Some(made) = made else { return };
        let named = matches!(
            self.ast.kind(p),
            Some(SyntaxKind::BindPat | SyntaxKind::VarStmt)
        );
        let exact = exact && named;
        for id in self.w.names_bound(p) {
            self.seen.insert(id, Seen { made, exact });
            self.derive(id, made);
        }
    }

    fn assigned(&mut self, stmt: u32) {
        let v = self.end_value();
        let Some(to) = (self.ast.nodes(stmt).next()).and_then(|p| self.w.place_from(p)) else {
            return;
        };
        if self.overwrite(Some(to.root), v.made) {
            return;
        }
        let Root::Local(id) = to.root else { return };
        if !to.fields.is_empty() {
            return;
        }
        if let Some(made) = v.made {
            self.derive(id, made);
        }
        let exact = v.whole.is_some() && v.whole == value_of(self.ast, stmt);
        self.set(id, v.made.map(|made| Seen { made, exact }));
    }

    /// Assigns local `id` what `now` holds.
    fn set(&mut self, id: usize, now: Option<Seen>) {
        let before = self.replace(id, now);
        // Most assignments are of values no look is in, on both sides.
        if before.is_some() || now.is_some() {
            self.log.push((id, before));
        }
    }

    /// Puts `now` in place of what local `id` was made from, and gives that.
    fn replace(&mut self, id: usize, now: Option<Seen>) -> Option<Seen> {
        match now {
            Some(s) => self.seen.insert(id, s),
            None => self.seen.remove(&id),
        }
    }

    /// Notes a value put in a place that starts at `root`. Returns whether
    /// that is the parameter of the literal that is walked.
    fn overwrite(&mut self, root: Option<Root>, made: Made) -> bool {
        let Some(open) = &mut self.open else {
            return false;
        };
        if root != Some(Root::Local(open.param)) {
            return false;
        }
        if !self.sources.has_param(made) {
            open.overwrites = self.sources.both(open.overwrites, made);
        }
        true
    }

    fn tested(&mut self, n: u32, of: Option<u32>) {
        let value = self.end_value();
        let straight = value.whole.is_some()
            && value.whole == of
            && of.is_some_and(|e| self.cancellable(e).is_some());
        if self.open.is_some() {
            let mut made = value.made;
            let under = of.map(|e| outside_literals(self.ast, e));
            for k in under.into_iter().flatten() {
                if self.ast.kind(k) == Some(SyntaxKind::Lambda) {
                    for s in self.named_under(k) {
                        made = self.sources.both(made, Some(s.made));
                    }
                }
            }
            if let Some(open) = &mut self.open {
                open.tests.insert(n, made);
            }
        }
        self.forks.push(Fork {
            node: n,
            value,
            straight,
            exits: self.ast.kind(n) == Some(SyntaxKind::GuardStmt),
            chained: None,
            falls: 0,
            ends: BTreeMap::new(),
            decided: HashMap::new(),
        });
    }

    /// `T`, when `e` has type `Result<T, Cancelled>`.
    fn cancellable(&self, e: u32) -> Option<Ty> {
        let Ty::Named(Def::Prelude("Result"), args) = self.w.type_at(e)? else {
            return None;
        };
        let [value, error] = args.as_slice() else {
            return None;
        };
        matches!(error, Ty::Named(Def::Prelude("Cancelled"), _)).then(|| value.clone())
    }

    /// Binds pattern `p` to the value of the innermost fork.
    fn matched(&mut self, p: u32) {
        if let Some(f) = self.forks.last() {
            self.take_value(p, f.value.made, f.straight);
        }
    }

    /// Binds pattern `p` to a scrutinee made from `made`, a look's `Result`
    /// when it is `straight`.
    fn take_value(&mut self, p: u32, made: Made, straight: bool) {
        let ast = self.ast;
        if !straight {
            self.bind(p, made, false);
            return;
        }
        // The value is under `Ok`; `Err` holds `Cancelled`.
        if ast.upper(p).is_some_and(|t| ast.text(t) == "Err") {
            return;
        }
        let subs = ast.node_of(p, SyntaxKind::SubPatList);
        let one = subs.and_then(|l| ast.nodes(l).next()).unwrap_or(p);
        self.bind(one, made, true);
    }

    /// Whether branch `code` never runs to its end.
    fn never_ends(&self, code: u32) -> bool {
        let ast = self.ast;
        let mut at = Some(code);
        while let Some(n) = at {
            at = match ast.kind(n) {
                Some(SyntaxKind::Block) => ast.nodes(n).last(),
                Some(SyntaxKind::ExprStmt | SyntaxKind::ParenExpr) => ast.nodes(n).next(),
                Some(SyntaxKind::ReturnStmt | SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt) => {
                    return true;
                }
                Some(SyntaxKind::CallExpr) => return self.w.lin.never_calls.contains(&n),
                _ => None,
            };
        }
        false
    }

    /// Ends the innermost region. What a branch assigned is undone, and kept
    /// for where the branches meet.
    fn close(&mut self, code: u32) {
        let Some(r) = self.regions.pop() else { return };
        if r.extent != Extent::Arm {
            // A deferred call has not run yet.
            if let Some(up) = self.regions.last_mut()
                && self.ast.kind(code) != Some(SyntaxKind::DeferStmt)
            {
                add_decided(&mut up.decided, r.decided);
            }
            return;
        }
        let falls = !self.never_ends(code);
        let mut ends: HashMap<usize, Option<Seen>> = HashMap::new();
        while self.log.len() > r.log {
            let Some((id, before)) = self.log.pop() else {
                break;
            };
            let after = self.replace(id, before);
            ends.entry(id).or_insert(after);
        }
        if let Some(f) = self.forks.last_mut().filter(|_| falls) {
            f.falls += 1;
            if f.falls == 1 {
                f.decided = r.decided;
            } else {
                f.decided.retain(|part, looks| {
                    let other = r.decided.get(part);
                    *looks = other.map_or(0, |o| (*looks).min(*o));
                    other.is_some()
                });
            }
            for (id, end) in ends {
                let (count, all) = f.ends.entry(id).or_default();
                *count += 1;
                *all = either(&mut self.sources, *all, end);
            }
        }
    }

    fn joined(&mut self) {
        let Some(f) = self.forks.pop() else { return };
        let ast = self.ast;
        let (_, covers) = branches(ast, f.node);
        for (id, (count, mut end)) in f.ends {
            if !covers || count < f.falls {
                let before = self.seen.get(&id).copied();
                end = either(&mut self.sources, end, before);
            }
            self.set(id, end);
        }
        if covers && let Some(r) = self.regions.last_mut() {
            add_decided(&mut r.decided, f.decided);
        }
        let kind = ast.kind(f.node);
        if !matches!(
            kind,
            Some(SyntaxKind::IfExpr | SyntaxKind::MatchExpr | SyntaxKind::GuardStmt)
        ) {
            return;
        }
        let mut why = f.chained;
        if f.exits && !f.straight {
            why = self.sources.both(why, f.value.made);
        }
        let up = self.w.origins().parent(f.node);
        if up.and_then(|u| ast.kind(u)) == Some(SyntaxKind::IfExpr) {
            if let Some(outer) = self.forks.last_mut() {
                outer.chained = self.sources.both(outer.chained, why);
            }
        } else if up
            .is_some_and(|u| matches!(ast.kind(u), Some(SyntaxKind::ExprStmt | SyntaxKind::Block)))
            && let Some(r) = self.regions.last_mut()
        {
            r.why = self.sources.both(r.why, why);
        }
        if kind == Some(SyntaxKind::GuardStmt)
            && let Some(p) = ast.nodes(f.node).next()
        {
            // The names of a `guard` pattern live on after it.
            self.take_value(p, f.value.made, f.straight);
        }
    }

    fn called(&mut self, n: u32) {
        if self.w.lin.never_calls.contains(&n) {
            self.leave();
        }
        if self.open.is_none()
            && let Some((recv, "Locked", name @ ("read" | "with"))) = self.w.std_receiver(n)
            && let Some(cell) = self.cell(recv)
        {
            self.opened(n, cell, name == "read");
        }
    }

    /// Judges opening `call` of `cell`.
    fn opened(&mut self, call: u32, cell: usize, read: bool) {
        if read {
            let (path, _) = self.fields_of(call);
            if let Some(with) = self.changed_before(cell, &path) {
                self.split.push((call, with));
            }
            self.look(call, cell, [&Vec::new()], true);
            return;
        }
        // A literal this body does not hold is not known.
        let l = (self.w.given_literal(call)).and_then(|l| self.literals.get(&l));
        let Some(l) = l.cloned() else { return };
        if l.changes.is_empty() {
            self.look(call, cell, &l.looked, l.exact);
            return;
        }
        let rests = self.rests_on(call, cell, &l);
        let first = rests.iter().min_by_key(|&&c| self.ast.span(c).start);
        if let Some(&first) = first {
            self.stale.push((call, first));
            self.rested.extend(rests);
        }
        // Work that follows a decision made with the change rests on that.
        let decides = l.again.is_some() || self.answers(call, &l);
        let here = (self.ast.span(call).start, call);
        let waits = self.waits;
        let looks = self.looks.len();
        if let Some(r) = self.regions.last_mut() {
            let changed = (r.changed.entry(cell))
                .and_modify(|c| {
                    if c.waits != waits {
                        c.paths.clear();
                    }
                    c.waits = waits;
                    c.last = here;
                })
                .or_insert_with(|| Changed {
                    waits,
                    last: here,
                    paths: BTreeMap::new(),
                });
            (changed.paths).extend(l.changes.iter().map(|p| (p.clone(), here)));
            if decides {
                let parts = l.changes.iter().map(|p| ((cell, p.clone()), looks));
                r.decided.extend(parts);
            }
        }
    }

    /// The last `with` that changed the part of `cell` at `path`, when it
    /// surely ran and nothing after it can wait.
    fn changed_before(&self, cell: usize, path: &[&'a str]) -> Option<u32> {
        for r in self.regions.iter().rev() {
            let changed = r.changed.get(&cell).filter(|c| c.waits == self.waits);
            if let Some(with) = changed.and_then(|c| c.at(path)) {
                return Some(with);
            }
            if r.extent == Extent::Apart {
                break;
            }
        }
        None
    }

    /// Notes look `call` at the parts `paths` of `cell`.
    fn look<'p>(
        &mut self,
        call: u32,
        cell: usize,
        paths: impl IntoIterator<Item = &'p Path<'a>>,
        exact: bool,
    ) where
        'a: 'p,
    {
        let from = Origin::Look(self.looks.len());
        self.looks.push((cell, call));
        let mut made = None;
        for path in paths {
            let path = path.clone();
            let part = self.sources.add(Source::Part(Part { from, path }));
            made = self.sources.both(made, Some(part));
        }
        if let Some(made) = made {
            self.note(made, exact, call);
        }
    }

    /// The looks at `cell` that changing `call`, given literal `l`, rests on.
    fn rests_on(&self, call: u32, cell: usize, l: &Literal<'a>) -> Vec<u32> {
        // The calls of the looks at the cell, but for those `ended` settles.
        let looks = |parts: Vec<&Part<'a>>, ended: &[(&Path<'a>, usize)], met: bool| -> Vec<u32> {
            (parts.into_iter())
                .filter_map(|p| match p.from {
                    Origin::Look(i) if !ended.iter().any(|(q, n)| i < *n && meet(q, &p.path)) => {
                        Some((self.looks.get(i)?, &p.path))
                    }
                    _ => None,
                })
                .filter(|((c, _), path)| {
                    *c == cell && (!met || l.changes.iter().any(|c| meet(c, path)))
                })
                .map(|((_, call), _)| *call)
                .collect()
        };
        // A test of the value the look gave: a compare and swap.
        let compared = !looks(self.sources.parts([l.again], true), &[], false).is_empty();
        let mut rests = Vec::new();
        if !compared {
            rests = looks(self.sources.parts([l.overwrites], true), &[], true);
        }
        if l.again.is_none() && !self.answers(call, l) {
            let ended: Vec<_> = (self.regions.iter().flat_map(|r| &r.decided))
                .filter(|((c, _), _)| *c == cell)
                .map(|((_, path), looks)| (path, *looks))
                .collect();
            let why = self
                .sources
                .parts(self.regions.iter().map(|r| r.why), false);
            rests.extend(looks(why, &ended, true));
        }
        rests
    }

    /// Whether the value of `with` call `call` is used, and is made from what
    /// the cell held then.
    fn answers(&self, call: u32, l: &Literal<'a>) -> bool {
        let ast = self.ast;
        if !l.answers || self.cancellable(call).is_none_or(|t| t == Ty::Unit) {
            return false;
        }
        let origins = self.w.origins();
        let mut at = call;
        while let Some(up) = origins.parent(at) {
            match ast.kind(up) {
                Some(SyntaxKind::ParenExpr | SyntaxKind::TryExpr) => at = up,
                Some(SyntaxKind::LetStmt) => return discarded(ast, up).is_none(),
                Some(SyntaxKind::ExprStmt) => {
                    let block = origins.parent(up);
                    return block.and_then(|b| ast.nodes(b).last()) == Some(up);
                }
                _ => return true,
            }
        }
        true
    }

    /// The shared cell that receiver `recv` names. `None` for a private one,
    /// one no name leads to, and one whose name is changed here.
    fn cell(&mut self, recv: u32) -> Option<usize> {
        let (mut root, mut fields) = path_names(self.ast, recv)?;
        let mut aliases = 0;
        while let Root::Local(id) = self.w.root_at(root)?
            && let Some(value) = self.w.let_value(id)
            && let Some((of, mut path)) = path_names(self.ast, value)
        {
            root = of;
            path.append(&mut fields);
            fields = path;
            aliases += 1;
            if aliases > MOST_ALIASES || fields.len() > MOST_FIELDS {
                return None;
            }
        }
        let root = self.w.root_at(root)?;
        if let Root::Local(id) = root
            && let Some(task) = self.private.locals.get(&id)
            && self.private.bodies.get(&self.body) == Some(task)
        {
            return None;
        }
        let mut place = Place {
            root,
            fields: Vec::new(),
        };
        for f in fields {
            if self.changed.contains(&place) {
                return None;
            }
            place.fields.push(f);
        }
        if self.changed.contains(&place) {
            return None;
        }
        let next = self.cells.len();
        Some(*self.cells.entry(place).or_insert(next))
    }

    /// Walks literal `l`, which a `with` is given, from what is known where
    /// it is made.
    fn literal(&mut self, l: u32) {
        let ast = self.ast;
        let (Some((param, changes)), Some(block)) =
            (self.w.literal_changes(l), ast.node_of(l, SyntaxKind::Block))
        else {
            return;
        };
        let mark = self.log.len();
        let regions = std::mem::take(&mut self.regions);
        let forks = std::mem::take(&mut self.forks);
        self.values.push(Value::default());
        let made = self.sources.add(Source::Part(Part {
            from: Origin::Param,
            path: Vec::new(),
        }));
        self.seen.insert(param, Seen { made, exact: true });
        self.open = Some(Open {
            param,
            tails: self.tails(l, block),
            overwrites: None,
            returned: Vec::new(),
            tests: HashMap::new(),
            derived: HashSet::from([param]),
        });
        self.walk(block);
        self.log.truncate(mark);
        self.values.pop();
        self.regions = regions;
        self.forks = forks;
        let Some(open) = self.open.take() else { return };
        let given = open.returned.iter().map(|&(made, _)| made);
        let looked = (self.sources.parts(given.clone(), true).into_iter())
            .filter(|p| p.from == Origin::Param)
            .map(|p| p.path.clone())
            .collect();
        let literal = Literal {
            again: self.looks_again(&open, block, &changes),
            changes: changes.into_iter().map(|(_, path)| path).collect(),
            overwrites: open.overwrites,
            looked,
            exact: matches!(open.returned.as_slice(), [(_, true)]),
            answers: !open.returned.is_empty()
                && given.into_iter().all(|made| self.sources.has_param(made)),
        };
        self.literals.insert(l, Rc::new(literal));
    }

    /// The expressions whose values literal `l` returns: what each `return`
    /// gives and the end of its `block`, each branch of an `if` or a `match`
    /// by itself.
    fn tails(&self, l: u32, block: u32) -> HashSet<u32> {
        let ast = self.ast;
        let mut work: Vec<u32> = (outside_literals(ast, l).into_iter())
            .filter(|&n| ast.kind(n) == Some(SyntaxKind::ReturnStmt))
            .filter_map(|n| ast.nodes(n).next())
            .collect();
        work.push(block);
        let mut tails = HashSet::new();
        while let Some(n) = work.pop() {
            match ast.kind(n) {
                Some(SyntaxKind::Block) => {
                    let end = ast.nodes(n).last();
                    work.extend(end.filter(|&e| ast.kind(e) == Some(SyntaxKind::ExprStmt)));
                }
                Some(SyntaxKind::ExprStmt) => work.extend(ast.nodes(n)),
                Some(SyntaxKind::IfExpr | SyntaxKind::MatchExpr) => {
                    let arms = branches(ast, n).0;
                    work.extend(arms.into_iter().filter_map(|a| match ast.kind(a) {
                        Some(SyntaxKind::MatchArm) => ast.nodes(a).last(),
                        _ => Some(a),
                    }));
                }
                Some(SyntaxKind::ReturnStmt) => {}
                Some(SyntaxKind::CallExpr) if self.w.lin.never_calls.contains(&n) => {}
                _ => {
                    tails.insert(n);
                }
            }
        }
        tails
    }

    /// What the condition was made from that decides, from the parameter
    /// itself, whether the literal with body `body` makes its `changes`.
    /// `None` when there is none, or a change that it does not decide.
    fn looks_again(&self, open: &Open, body: u32, changes: &[(u32, Path<'a>)]) -> Made {
        let ast = self.ast;
        let earliest = changes.iter().map(|(n, _)| ast.span(*n).start).min()?;
        // Where the condition is looked for: `block`, a loop's body or
        // `outer`, around which no branch or loop is skipped over.
        let (mut outer, mut block) = (body, body);
        let decides = 'found: loop {
            let first = ast.nodes(block).find(|&s| {
                let read_first =
                    matches!(ast.kind(s), Some(SyntaxKind::LetStmt | SyntaxKind::VarStmt))
                        && deciding(ast, s).is_none()
                        && ast.span(s).end <= earliest;
                !read_first && self.touches(open, s)
            })?;
            if ast.kind(first)? == SyntaxKind::ForStmt {
                block = ast.node_of(first, SyntaxKind::Block)?;
                continue;
            }
            let mut d = deciding(ast, first)?;
            loop {
                if (open.tests.get(&d)).is_some_and(|&t| self.sources.has_param(t)) {
                    break 'found d;
                }
                // The condition says nothing of the parameter: the choice may
                // be made in the one branch that does.
                let mut arms = (branches(ast, d).0.into_iter()).filter(|&a| self.touches(open, a));
                let (arm, None) = (arms.next()?, arms.next()) else {
                    return None;
                };
                let code = match ast.kind(arm)? {
                    SyntaxKind::MatchArm => ast.nodes(arm).last()?,
                    _ => arm,
                };
                match ast.kind(code)? {
                    SyntaxKind::Block => {
                        (outer, block) = (code, code);
                        break;
                    }
                    SyntaxKind::IfExpr | SyntaxKind::MatchExpr => d = code,
                    _ => return None,
                }
            }
        };
        let within = |outer: u32, n: u32| {
            let (outer, s) = (ast.span(outer), ast.span(n));
            outer.start <= s.start && s.end <= outer.end
        };
        let end = ast.span(decides).end;
        let (leaves, skips) = self.exits(decides);
        let decided = |n: u32| {
            within(decides, n)
                || ast.span(n).start >= end
                    && (leaves && within(outer, n) || skips && within(block, n))
        };
        (changes.iter().all(|(c, _)| decided(*c)))
            .then(|| open.tests.get(&decides).copied())
            .flatten()
            .flatten()
    }

    /// Whether code under fork `n` can leave the literal it is in, and
    /// whether it can leave the pass of the loop it is in.
    fn exits(&self, n: u32) -> (bool, bool) {
        let ast = self.ast;
        let (mut leaves, mut skips) = (false, false);
        let mut work = vec![(n, false)];
        while let Some((k, looped)) = work.pop() {
            match ast.kind(k) {
                Some(SyntaxKind::Lambda) => continue,
                Some(SyntaxKind::ReturnStmt | SyntaxKind::TryExpr) => leaves = true,
                Some(SyntaxKind::BreakStmt | SyntaxKind::ContinueStmt) => skips |= !looped,
                _ => leaves |= self.w.lin.never_calls.contains(&k),
            }
            let looped = looped || is_loop(ast, k);
            work.extend(ast.nodes(k).map(|c| (c, looped)));
        }
        (leaves, skips)
    }

    /// Whether code under `n` names the parameter or a local made from it.
    fn touches(&self, open: &Open, n: u32) -> bool {
        let mut work = vec![n];
        while let Some(k) = work.pop() {
            if (self.w.res.locals.get(&k)).is_some_and(|id| open.derived.contains(id)) {
                return true;
            }
            work.extend(self.ast.nodes(k));
        }
        false
    }
}

/// What a local holds where two paths meet.
fn either(sources: &mut Sources<'_>, a: Option<Seen>, b: Option<Seen>) -> Option<Seen> {
    let (Some(x), Some(y)) = (a, b) else {
        return a.or(b);
    };
    let made = sources.both(Some(x.made), Some(y.made))?;
    let exact = x.exact && y.exact && made == x.made;
    Some(Seen { made, exact })
}

/// The `if`, `match`, `guard` or `while` that statement `s` is, or whose
/// value it takes.
fn deciding(ast: Ast<'_>, s: u32) -> Option<u32> {
    let d = match ast.kind(s)? {
        SyntaxKind::ExprStmt | SyntaxKind::ReturnStmt => bare(ast, ast.nodes(s).next()?),
        SyntaxKind::LetStmt | SyntaxKind::VarStmt => bare(ast, value_of(ast, s)?),
        _ => s,
    };
    matches!(
        ast.kind(d)?,
        SyntaxKind::IfExpr
            | SyntaxKind::MatchExpr
            | SyntaxKind::GuardStmt
            | SyntaxKind::WhileStmt
            | SyntaxKind::WhileLetStmt
    )
    .then_some(d)
}
