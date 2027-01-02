//! A function's body as `agl query copies` reads it: what each step does to
//! the owners of a buffer, in blocks joined as control flows, with the
//! blocks of each loop side by side.
//!
//! An [`Event`] is what the compiled program does (DOC-SPEC 10, "Copies"):
//! a `let` whose value the last-use pass moves hands it over, and a slot
//! that pass releases ends there. What this reading does not follow gives a
//! new value or ends an owner, so an owner that is left is a true one.
//!
//! The walk has a stack of its own, as every consumer of the IR does.

use crate::own::{LastUses, last_uses};
use crate::walk::{changed, children};
use crate::{
    Arg, Expr, FieldKey, FuncTypes, Loc, Mode, Pat, Place, Program, Shape, Slot, Stmt, ValTy,
};
use std::collections::{BTreeSet, HashMap};

/// A slot, or a temporary numbered past the frame, and the fields read from
/// it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Path<'p> {
    pub(super) root: Slot,
    pub(super) fields: Vec<&'p str>,
}

impl<'p> Path<'p> {
    pub(super) fn slot(root: Slot) -> Self {
        Path {
            root,
            fields: Vec::new(),
        }
    }

    fn of(p: &'p Place) -> Self {
        Path {
            root: p.root,
            fields: p.fields.iter().map(String::as_str).collect(),
        }
    }

    /// `rest` read from it.
    pub(super) fn join(&self, rest: &[&'p str]) -> Self {
        let mut p = self.clone();
        p.fields.extend(rest);
        p
    }

    /// The fields that lead from `outer` to it, when `outer` holds it or is
    /// it.
    pub(super) fn inside(&self, outer: &Path<'p>) -> Option<&[&'p str]> {
        if self.root != outer.root {
            return None;
        }
        self.fields.strip_prefix(outer.fields.as_slice())
    }

    /// Whether one of the two holds the other.
    pub(super) fn meets(&self, other: &Path<'p>) -> bool {
        self.inside(other).is_some() || other.inside(self).is_some()
    }
}

/// One step, by what it does to owners.
#[derive(Clone, Debug)]
pub(super) enum Event<'p> {
    /// `to` gets a value with no owner known here, or its slot ends.
    New { to: Path<'p> },
    /// `to` gets the value of `from`, which keeps it.
    Copy { to: Path<'p>, from: Path<'p> },
    /// `to` gets an item of `of`, which keeps it; with `when`, only when
    /// the key or item that names is present.
    Item {
        to: Path<'p>,
        of: Path<'p>,
        when: Option<&'static str>,
    },
    /// `into` holds the value of `item` too.
    Store { into: Path<'p>, item: Path<'p> },
    /// The collection at `place` is written; `site` indexes
    /// [`Flow::sites`] for one a second owner makes a copy of.
    Write {
        place: Path<'p>,
        site: Option<usize>,
    },
    /// `of` may let go of an item.
    Drain { of: Path<'p> },
}

/// One write to a collection that is copied whole when it is shared.
#[derive(Clone, Debug)]
pub(super) struct Site<'p> {
    pub(super) loc: Loc,
    pub(super) op: &'p str,
    pub(super) place: Path<'p>,
}

#[derive(Clone, Debug, Default)]
pub(super) struct Block<'p> {
    pub(super) events: Vec<Event<'p>>,
    pub(super) next: Vec<usize>,
    /// The innermost loop around it, in [`Flow::loops`].
    pub(super) within: Option<usize>,
}

/// A loop: its blocks are `head..end`, and each pass starts at `head`.
#[derive(Clone, Debug)]
pub(super) struct Loop {
    pub(super) at: Loc,
    pub(super) head: usize,
    pub(super) end: usize,
}

/// A body read. An edge goes to a later block, or to the head of a loop
/// around the block it leaves. A loop comes before those inside it.
#[derive(Debug, Default)]
pub(super) struct Flow<'p> {
    pub(super) blocks: Vec<Block<'p>>,
    pub(super) loops: Vec<Loop>,
    pub(super) sites: Vec<Site<'p>>,
}

/// What an expression gave.
#[derive(Clone, Debug)]
enum Val<'p> {
    /// A value with no owner known here.
    New,
    /// What `path` holds. With `gives`, an owner that takes the value takes
    /// it from there.
    At {
        path: Path<'p>,
        gives: bool,
        seen: u64,
    },
    /// An item that `of` holds, or an `Option` of one; `what` names what
    /// finds it, and `may_miss` says that another value may stand in.
    Item {
        of: Path<'p>,
        what: &'static str,
        may_miss: bool,
        seen: u64,
    },
}

/// What is left to do, the next last.
enum Task<'p> {
    /// Leaves one value.
    Eval(&'p Expr),
    /// Combines the values of that many operands into one.
    Done(&'p Expr, usize),
    /// Leaves a new value.
    New,
    /// Drops the last value.
    Lose,
    Open,
    /// Ends the innermost scope, around the last value.
    Close,
    Stmt(&'p Stmt),
    /// Ends the slots nothing reads after the statement.
    After(&'p Stmt),
    /// Splits the flow; with `true`, on the last value.
    Fork(bool),
    /// Starts a way on from the innermost fork.
    Arm,
    /// Binds the pattern to the value forked on.
    BindFork(&'p Pat),
    /// Ends an arm with the last value.
    ArmEnd,
    /// Joins the arms of the innermost fork, leaving their value.
    Join,
    /// Goes on from the innermost fork in one arm, leaving its value.
    Unfork,
    /// Binds the pattern to the last value, or to what is in it.
    Bind {
        pat: &'p Pat,
        payload: bool,
    },
    /// Gives the slot a new value.
    Fresh(Slot),
    Assign(&'p Place),
    Loop(Loc),
    /// The loop may end here.
    Test,
    LoopEnd,
}

struct Scope<'p> {
    /// How many slots were open before it.
    open: usize,
    /// The places its deferred calls may change.
    defers: BTreeSet<Path<'p>>,
}

struct Fork<'p> {
    from: Option<usize>,
    ends: Vec<usize>,
    /// Where each arm leaves its value.
    out: Slot,
    value: Val<'p>,
}

struct Running {
    id: usize,
    /// The blocks that leave the loop.
    exits: Vec<usize>,
    scopes: usize,
    /// How many slots were bound before it.
    bound: usize,
}

struct Reader<'p> {
    prog: &'p Program,
    types: &'p FuncTypes,
    last: LastUses,
    flow: Flow<'p>,
    /// The block being filled; `None` where no path leads.
    cur: Option<usize>,
    todo: Vec<Task<'p>>,
    vals: Vec<Val<'p>>,
    scopes: Vec<Scope<'p>>,
    /// The slots of the open scopes, and every slot bound so far.
    open: Vec<Slot>,
    bound: Vec<Slot>,
    forks: Vec<Fork<'p>>,
    running: Vec<Running>,
    /// The size of the frame, and the next temporary past it.
    frame: Slot,
    next: Slot,
    /// Counts events; `touched` holds when each slot last changed, so a
    /// value read before that is not taken for the slot's.
    clock: u64,
    touched: HashMap<Slot, u64>,
}

/// The types whose write copies the whole of a shared one (DOC-SPEC 10,
/// "Copies in loops").
const COPIED: [&str; 6] = ["List", "Map", "Set", "Deque", "Slots", "Lru"];

/// The other types of the library that hold items.
const TREES: [&str; 3] = ["SortedMap", "SortedSet", "Heap"];

/// Methods that only read their receiver.
const READS: [&str; 7] = ["len", "is_empty", "has", "get", "first", "last", "peek"];

/// Reads `body`, a function's with frame `types`.
pub(super) fn read<'p>(prog: &'p Program, body: &'p Expr, types: &'p FuncTypes) -> Flow<'p> {
    let frame = Slot::try_from(types.slots.len()).unwrap_or(Slot::MAX);
    let mut r = Reader {
        prog,
        types,
        last: last_uses(body, &prog.lambdas, &types.slots, &prog.types),
        flow: Flow::default(),
        cur: None,
        todo: vec![Task::Eval(body)],
        vals: Vec::new(),
        scopes: Vec::new(),
        open: Vec::new(),
        bound: Vec::new(),
        forks: Vec::new(),
        running: Vec::new(),
        frame,
        next: frame,
        clock: 0,
        touched: HashMap::new(),
    };
    r.flow.blocks.push(Block::default());
    r.cur = Some(0);
    while let Some(t) = r.todo.pop() {
        r.step(t);
    }
    r.flow
}

impl<'p> Reader<'p> {
    /// Does `tasks` next, in their order.
    fn queue(&mut self, tasks: Vec<Task<'p>>) {
        self.todo.extend(tasks.into_iter().rev());
    }

    fn emit(&mut self, e: Event<'p>) {
        self.clock += 1;
        match &e {
            Event::New { to } | Event::Copy { to, .. } | Event::Item { to, .. } => {
                self.touched.insert(to.root, self.clock);
            }
            Event::Write { place: p, .. } | Event::Drain { of: p } => {
                self.touched.insert(p.root, self.clock);
            }
            Event::Store { .. } => {}
        }
        if let Some(b) = self.cur.and_then(|c| self.flow.blocks.get_mut(c)) {
            b.events.push(e);
        }
    }

    /// Fills a new block that `from` lead to; none leads nowhere.
    fn start(&mut self, from: &[usize]) {
        self.cur = None;
        if from.is_empty() {
            return;
        }
        let id = self.flow.blocks.len();
        self.flow.blocks.push(Block {
            within: self.running.last().map(|r| r.id),
            ..Block::default()
        });
        for &f in from {
            self.edge(f, id);
        }
        self.cur = Some(id);
    }

    fn edge(&mut self, from: usize, to: usize) {
        if let Some(b) = self.flow.blocks.get_mut(from) {
            b.next.push(to);
        }
    }

    fn temp(&mut self) -> Path<'p> {
        let t = Path::slot(self.next);
        self.next = self.next.saturating_add(1);
        self.emit(Event::New { to: t.clone() });
        t
    }

    /// The value a temporary holds, which its consumer takes.
    fn given(&self, t: Path<'p>) -> Val<'p> {
        Val::At {
            path: t,
            gives: true,
            seen: self.clock,
        }
    }

    fn is_temp(&self, p: &Path<'p>) -> bool {
        p.root >= self.frame
    }

    /// The last value, as it stands now.
    fn pop(&mut self) -> Val<'p> {
        let v = self.vals.pop().unwrap_or(Val::New);
        self.settled(v)
    }

    /// `v`, if what it was read from has not changed since.
    fn settled(&self, v: Val<'p>) -> Val<'p> {
        match &v {
            Val::At { path: p, seen, .. } | Val::Item { of: p, seen, .. }
                if self.touched.get(&p.root).is_some_and(|t| t > seen) =>
            {
                Val::New
            }
            _ => v,
        }
    }

    /// Drops `v`. A local whose last use may give the value away has ended;
    /// one that is only `read` ends after its statement.
    fn lose(&mut self, v: Val<'p>, read: bool) {
        if let Val::At {
            path, gives: true, ..
        } = v
            && (!read || self.is_temp(&path))
        {
            self.emit(Event::New {
                to: Path::slot(path.root),
            });
        }
    }

    /// `to` gets `v`.
    fn put(&mut self, to: Path<'p>, v: Val<'p>) {
        match v {
            Val::New => self.emit(Event::New { to }),
            Val::At { path, gives, .. } => {
                let end = (gives && path.root != to.root).then(|| Path::slot(path.root));
                self.emit(Event::Copy { to, from: path });
                if let Some(to) = end {
                    self.emit(Event::New { to });
                }
            }
            Val::Item {
                of, what, may_miss, ..
            } => self.emit(Event::Item {
                to,
                of,
                when: may_miss.then_some(what),
            }),
        }
    }

    /// `into` holds `v` as one of its parts.
    fn store(&mut self, into: Path<'p>, v: Val<'p>) {
        if let Val::At { path, .. } = &v {
            self.emit(Event::Store {
                into,
                item: path.clone(),
            });
        }
        self.lose(v, false);
    }

    /// What is in `v`, an `Option` or a `Result`.
    fn payload(&mut self, v: Val<'p>) -> Val<'p> {
        match v {
            Val::At { path, seen, .. } if !self.is_temp(&path) => Val::Item {
                of: path,
                what: "item",
                may_miss: false,
                seen,
            },
            Val::At { .. } => {
                self.lose(v, false);
                Val::New
            }
            v => v,
        }
    }

    fn declare(&mut self, s: Slot) {
        self.open.push(s);
        self.bound.push(s);
    }

    /// The field names of the record that `path`, a whole local, holds.
    fn record(&self, path: &Path<'p>) -> Option<&'p [String]> {
        let ty = self.types.slots.get(path.root as usize)?;
        let ValTy::Named { ty, .. } = ty else {
            return None;
        };
        match &self.prog.types.get(*ty as usize)?.shape {
            Shape::Record(names) if path.fields.is_empty() => Some(names),
            _ => None,
        }
    }

    /// Binds the names of `pat` to `v` or its parts.
    fn bind(&mut self, pat: &'p Pat, v: Val<'p>) {
        if let Pat::Bind(s) = pat {
            self.declare(*s);
            self.put(Path::slot(*s), v);
            return;
        }
        if let (Val::At { path, seen, .. }, Pat::Ctor { fields, .. }) = (&v, pat)
            && let Some(names) = self.record(path)
        {
            for (key, p) in fields {
                let name = match (key, names) {
                    (_, [only]) => only,
                    (FieldKey::Name(n) | FieldKey::Bare(n), _) => n,
                    (FieldKey::Only, _) => continue,
                };
                let part = Val::At {
                    path: path.join(&[name]),
                    gives: false,
                    seen: *seen,
                };
                self.bind(p, part);
            }
            self.lose(v, true);
            return;
        }
        let part = match &v {
            Val::At { path, .. } if self.is_temp(path) => Val::New,
            v => {
                let v = v.clone();
                self.payload(v)
            }
        };
        let mut todo = vec![pat];
        while let Some(p) = todo.pop() {
            match p {
                Pat::Bind(s) => {
                    self.declare(*s);
                    self.put(Path::slot(*s), part.clone());
                }
                Pat::Tuple(ps) => todo.extend(ps),
                Pat::Ctor { fields, .. } => todo.extend(fields.iter().map(|(_, p)| p)),
                Pat::Is { pat, .. } | Pat::Traced { pat, .. } => todo.push(pat),
                Pat::Wild
                | Pat::Int(_)
                | Pat::Str(_)
                | Pat::Bool(_)
                | Pat::Range { .. }
                | Pat::Chars { .. }
                | Pat::Unit
                | Pat::Unsupported { .. } => {}
            }
        }
        self.lose(v, true);
    }

    fn step(&mut self, t: Task<'p>) {
        match t {
            Task::Eval(e) => self.eval(e),
            Task::Done(e, n) => {
                let at = self.vals.len().saturating_sub(n);
                let vals = self.vals.split_off(at);
                let vals = vals.into_iter().map(|v| self.settled(v)).collect();
                let v = self.done(e, vals);
                self.vals.push(v);
            }
            Task::New => self.vals.push(Val::New),
            Task::Lose => {
                let v = self.pop();
                self.lose(v, false);
            }
            Task::Open => self.scopes.push(Scope {
                open: self.open.len(),
                defers: BTreeSet::new(),
            }),
            Task::Close => self.close(),
            Task::Stmt(s) => self.stmt(s),
            Task::After(s) => {
                for slot in self
                    .last
                    .after
                    .get(&std::ptr::from_ref(s))
                    .cloned()
                    .unwrap_or_default()
                {
                    self.emit(Event::New {
                        to: Path::slot(slot),
                    });
                }
            }
            Task::Fork(on_value) => {
                let value = if on_value { self.pop() } else { Val::New };
                let out = self.temp().root;
                self.forks.push(Fork {
                    from: self.cur,
                    ends: Vec::new(),
                    out,
                    value,
                });
            }
            Task::Arm => {
                let from = self.forks.last().and_then(|f| f.from);
                self.start(from.as_slice());
            }
            Task::BindFork(pat) => {
                let v = self.forks.last().map_or(Val::New, |f| f.value.clone());
                self.bind(pat, v);
            }
            Task::ArmEnd => {
                let v = self.pop();
                if let Some(out) = self.forks.last().map(|f| f.out) {
                    self.put(Path::slot(out), v);
                }
                if let Some(f) = self.forks.last_mut() {
                    f.ends.extend(self.cur);
                }
            }
            Task::Join => {
                let Some(f) = self.forks.pop() else { return };
                self.start(&f.ends);
                let v = self.given(Path::slot(f.out));
                self.vals.push(v);
            }
            Task::Unfork => {
                let v = self.forks.pop().map_or(Val::New, |f| f.value);
                self.vals.push(v);
            }
            Task::Bind { pat, payload } => {
                let mut v = self.pop();
                if payload {
                    v = self.payload(v);
                }
                self.bind(pat, v);
            }
            Task::Fresh(s) => {
                self.declare(s);
                self.emit(Event::New { to: Path::slot(s) });
            }
            Task::Assign(p) => {
                let v = self.pop();
                self.put(Path::of(p), v);
            }
            Task::Loop(at) => {
                let id = self.flow.loops.len();
                self.running.push(Running {
                    id,
                    exits: Vec::new(),
                    scopes: self.scopes.len(),
                    bound: self.bound.len(),
                });
                let head = self.flow.blocks.len();
                self.flow.loops.push(Loop {
                    at,
                    head,
                    end: head,
                });
                let from = self.cur;
                self.start(from.as_slice());
            }
            Task::Test => {
                if let (Some(c), Some(r)) = (self.cur, self.running.last_mut()) {
                    r.exits.push(c);
                    self.start(&[c]);
                }
            }
            Task::LoopEnd => self.loop_end(),
        }
    }

    /// Ends the innermost scope: what it yields has an owner of its own
    /// before its slots end.
    fn close(&mut self) {
        let Some(scope) = self.scopes.pop() else {
            return;
        };
        let ends = self.open.split_off(scope.open.min(self.open.len()));
        let v = self.pop();
        if ends.is_empty() && scope.defers.is_empty() {
            self.vals.push(v);
            return;
        }
        let v = if matches!(v, Val::New) {
            v
        } else {
            let t = self.temp();
            self.put(t.clone(), v);
            self.given(t)
        };
        self.deferred(scope.defers);
        for s in ends {
            self.emit(Event::New { to: Path::slot(s) });
        }
        self.vals.push(v);
    }

    /// What the deferred calls may change has any value after them.
    fn deferred(&mut self, changed: BTreeSet<Path<'p>>) {
        for to in changed {
            self.emit(Event::New { to });
        }
    }

    /// `break` and `continue` out of `depth` loops before the one they act
    /// on.
    fn jump(&mut self, depth: u32, again: bool) {
        let at = usize::try_from(depth)
            .ok()
            .and_then(|d| self.running.len().checked_sub(d + 1));
        let Some((at, scopes, id)) =
            at.and_then(|i| self.running.get(i).map(|r| (i, r.scopes, r.id)))
        else {
            self.cur = None;
            return;
        };
        let defers: BTreeSet<Path<'p>> = (self.scopes.get(scopes..).unwrap_or_default().iter())
            .flat_map(|s| s.defers.iter().cloned())
            .collect();
        self.deferred(defers);
        if let Some(c) = self.cur {
            if again {
                if let Some(head) = self.flow.loops.get(id).map(|l| l.head) {
                    self.edge(c, head);
                }
            } else if let Some(r) = self.running.get_mut(at) {
                r.exits.push(c);
            }
        }
        self.cur = None;
    }

    /// Ends a loop. The slots bound in its body end with each pass, however
    /// the pass ends.
    fn loop_end(&mut self) {
        let Some(r) = self.running.pop() else { return };
        let mut ends: Vec<Slot> = self.bound.get(r.bound..).unwrap_or_default().to_vec();
        ends.sort_unstable();
        ends.dedup();
        let end = self.flow.blocks.len();
        let Some(l) = self.flow.loops.get_mut(r.id) else {
            return;
        };
        l.end = end;
        let head = l.head;
        if let Some(c) = self.cur {
            self.edge(c, head);
        }
        let new = |s: &Slot| Event::New { to: Path::slot(*s) };
        if head < end
            && let Some(b) = self.flow.blocks.get_mut(head)
        {
            b.events.splice(0..0, ends.iter().map(new));
        }
        self.start(&r.exits);
        for s in &ends {
            self.emit(new(s));
        }
    }

    fn eval(&mut self, e: &'p Expr) {
        match e {
            Expr::Local(s) => {
                let gives = self.last.moves.contains(&std::ptr::from_ref(e));
                self.vals.push(Val::At {
                    path: Path::slot(*s),
                    gives,
                    seen: self.clock,
                });
            }
            Expr::Block { stmts, tail } => {
                let mut tasks = vec![Task::Open];
                for s in stmts {
                    tasks.extend([Task::Stmt(s), Task::After(s)]);
                }
                tasks.push(tail.as_deref().map_or(Task::New, Task::Eval));
                tasks.push(Task::Close);
                self.queue(tasks);
            }
            Expr::If { cond, then, els } => self.queue(vec![
                Task::Eval(cond),
                Task::Lose,
                Task::Fork(false),
                Task::Arm,
                Task::Eval(then),
                Task::ArmEnd,
                Task::Arm,
                els.as_deref().map_or(Task::New, Task::Eval),
                Task::ArmEnd,
                Task::Join,
            ]),
            // The right side may not run.
            Expr::And(a, b) | Expr::Or(a, b) => self.queue(vec![
                Task::Eval(a),
                Task::Lose,
                Task::Fork(false),
                Task::Arm,
                Task::Eval(b),
                Task::ArmEnd,
                Task::Arm,
                Task::New,
                Task::ArmEnd,
                Task::Join,
            ]),
            Expr::Match {
                scrutinee, arms, ..
            } => {
                let mut tasks = vec![Task::Eval(scrutinee), Task::Fork(true)];
                for (pat, body) in arms {
                    tasks.extend([
                        Task::Arm,
                        Task::Open,
                        Task::BindFork(pat),
                        Task::Eval(body),
                        Task::Close,
                        Task::ArmEnd,
                    ]);
                }
                tasks.push(Task::Join);
                self.queue(tasks);
            }
            Expr::Select { arms, els, .. } => {
                let mut tasks = Vec::new();
                for a in arms {
                    for x in (a.guard.iter())
                        .chain([&a.chan, &a.io])
                        .chain(a.message.iter())
                    {
                        tasks.extend([Task::Eval(x), Task::Lose]);
                    }
                }
                tasks.push(Task::Fork(false));
                for a in arms {
                    tasks.extend([
                        Task::Arm,
                        Task::Open,
                        Task::BindFork(&a.pat),
                        Task::Eval(&a.body),
                        Task::Close,
                        Task::ArmEnd,
                    ]);
                }
                if let Some(x) = els {
                    tasks.extend([Task::Arm, Task::Eval(x), Task::ArmEnd]);
                }
                tasks.push(Task::Join);
                self.queue(tasks);
            }
            _ => {
                let mut kids = Vec::new();
                children(e, &mut kids);
                self.todo.push(Task::Done(e, kids.len()));
                self.todo.extend(kids.into_iter().rev().map(Task::Eval));
            }
        }
    }

    /// The value of `e`, whose operands gave `vals`.
    fn done(&mut self, e: &'p Expr, mut vals: Vec<Val<'p>>) -> Val<'p> {
        match e {
            Expr::Field { name, .. } => match vals.pop() {
                Some(Val::At { path, seen, .. }) => Val::At {
                    gives: self.is_temp(&path),
                    path: path.join(&[name]),
                    seen,
                },
                Some(v) => v,
                None => Val::New,
            },
            Expr::Try { .. } => {
                let v = vals.pop().unwrap_or(Val::New);
                self.payload(v)
            }
            Expr::Tuple(_) | Expr::List(_) => self.built(&[], vals),
            Expr::Construct { ty, variant, .. } => {
                let shape = self.prog.types.get(*ty as usize).map(|t| &t.shape);
                let names: Vec<&'p str> = match (shape, variant) {
                    (Some(Shape::Record(fields)), None) => {
                        fields.iter().map(String::as_str).collect()
                    }
                    (Some(Shape::Newtype), None) => vec!["value"],
                    _ => Vec::new(),
                };
                self.built(&names, vals)
            }
            Expr::Update { ty, fields, .. } => {
                let names = match self.prog.types.get(*ty as usize).map(|t| &t.shape) {
                    Some(Shape::Record(names)) => names.as_slice(),
                    _ => &[],
                };
                let t = self.temp();
                let base = vals.pop().unwrap_or(Val::New);
                self.put(t.clone(), base);
                for ((i, _), v) in fields.iter().zip(vals) {
                    match names.get(*i as usize) {
                        Some(name) => self.put(t.join(&[name]), v),
                        None => self.lose(v, false),
                    }
                }
                self.given(t)
            }
            Expr::Closure(id) => {
                let Some(l) = self.prog.lambdas.get(*id as usize) else {
                    return Val::New;
                };
                let t = self.temp();
                for (outer, _) in &l.captures {
                    self.emit(Event::Store {
                        into: t.clone(),
                        item: Path::slot(*outer),
                    });
                }
                for s in &l.takes {
                    self.emit(Event::New { to: Path::slot(*s) });
                }
                self.given(t)
            }
            Expr::Move(p) => {
                self.emit(Event::New { to: Path::of(p) });
                Val::New
            }
            Expr::Call { func, args, .. } => {
                let f = self.prog.funcs.get(*func as usize);
                let modes = f.map(|f| f.params.as_slice()).unwrap_or_default();
                let read = (args.iter().zip(modes))
                    .filter(|(a, _)| matches!(a, Arg::Value(_)))
                    .map(|(_, p)| p.mode == Mode::Read);
                let mut read: Vec<bool> = read.collect();
                read.resize(vals.len(), false);
                for (v, read) in vals.into_iter().zip(read) {
                    self.lose(v, read);
                }
                self.lent(args);
                if f.and_then(|f| f.types.as_ref())
                    .is_some_and(|t| t.ret == ValTy::Never)
                {
                    self.cur = None;
                }
                Val::New
            }
            Expr::CallValue { args, .. } => {
                self.lose_all(vals);
                self.lent(args);
                Val::New
            }
            Expr::Std { op, args, loc, .. } => match self.prog.std.get(*op as usize) {
                Some(r) => self.member(&r.owner, &r.name, args, *loc, vals),
                None => {
                    self.lose_all(vals);
                    self.lent(args);
                    Val::New
                }
            },
            Expr::Return(_) | Expr::Todo(_) | Expr::Trap { .. } | Expr::Unsupported { .. } => {
                self.lose_all(vals);
                self.cur = None;
                Val::New
            }
            Expr::Break(depth) => {
                self.jump(*depth, false);
                Val::New
            }
            Expr::Continue(depth) => {
                self.jump(*depth, true);
                Val::New
            }
            _ => {
                self.lose_all(vals);
                Val::New
            }
        }
    }

    fn lose_all(&mut self, vals: Vec<Val<'p>>) {
        for v in vals {
            self.lose(v, false);
        }
    }

    /// A callee may give each place of `args` lent as `mut` another value.
    fn lent(&mut self, args: &'p [Arg]) {
        for a in args {
            if let Arg::Mut(p) = a {
                self.emit(Event::New { to: Path::of(p) });
            }
        }
    }

    /// A value made of `vals`: in the fields `names`, or as its items.
    fn built(&mut self, names: &[&'p str], vals: Vec<Val<'p>>) -> Val<'p> {
        if vals.iter().all(|v| matches!(v, Val::New)) {
            return Val::New;
        }
        let t = self.temp();
        for (i, v) in vals.into_iter().enumerate() {
            match names.get(i) {
                Some(name) => self.put(t.join(&[name]), v),
                None => self.store(t.clone(), v),
            }
        }
        self.given(t)
    }

    /// A call of std member `owner.name`.
    fn member(
        &mut self,
        owner: &str,
        name: &'p str,
        args: &'p [Arg],
        loc: Loc,
        mut vals: Vec<Val<'p>>,
    ) -> Val<'p> {
        let copied = COPIED.contains(&owner);
        let what = if matches!(owner, "Map" | "SortedMap" | "Lru") {
            "key"
        } else {
            "item"
        };
        if let Some(Arg::Mut(p)) = args.first()
            && (copied || TREES.contains(&owner))
        {
            let place = Path::of(p);
            let stored = match name {
                "push" | "push_front" | "push_back" => Some(0),
                "insert" if owner == "Slots" => Some(0),
                "insert" if what == "key" => Some(1),
                _ => None,
            };
            let kept = stored.filter(|i| *i < vals.len()).map(|i| vals.remove(i));
            self.lose_all(vals);
            let site = (copied && self.cur.is_some()).then(|| {
                self.flow.sites.push(Site {
                    loc,
                    op: name,
                    place: place.clone(),
                });
                self.flow.sites.len() - 1
            });
            self.emit(Event::Write {
                place: place.clone(),
                site,
            });
            // Every other write may drop an item, `insert` of a key the one
            // it had before.
            let adds = match name {
                "push" | "push_front" | "push_back" | "append" => true,
                "insert" => what == "item",
                "get" => true,
                _ => false,
            };
            if !adds {
                self.emit(Event::Drain { of: place.clone() });
            }
            if let Some(v) = kept {
                self.store(place.clone(), v);
            }
            return if name == "get" {
                Val::Item {
                    of: place,
                    what,
                    may_miss: false,
                    seen: self.clock,
                }
            } else {
                Val::New
            };
        }
        if args.iter().any(|a| matches!(a, Arg::Mut(_))) {
            self.lose_all(vals);
            self.lent(args);
            return Val::New;
        }
        if vals.is_empty() {
            return Val::New;
        }
        let first = vals.remove(0);
        if (copied || TREES.contains(&owner)) && READS.contains(&name) {
            self.lose_all(vals);
            return match first {
                Val::At { path, seen, .. }
                    if !self.is_temp(&path) && !matches!(name, "len" | "is_empty" | "has") =>
                {
                    Val::Item {
                        of: path,
                        what,
                        may_miss: false,
                        seen,
                    }
                }
                v => {
                    self.lose(v, true);
                    Val::New
                }
            };
        }
        if owner == "Option" && matches!(name, "or" | "ok_or") {
            self.lose_all(vals);
            return match self.payload(first) {
                Val::Item { of, what, seen, .. } => Val::Item {
                    of,
                    what,
                    may_miss: name == "or",
                    seen,
                },
                v => v,
            };
        }
        self.lose(first, false);
        self.lose_all(vals);
        Val::New
    }

    fn stmt(&mut self, s: &'p Stmt) {
        match s {
            Stmt::Let(pat, e) => self.queue(vec![
                Task::Eval(e),
                Task::Bind {
                    pat,
                    payload: false,
                },
            ]),
            Stmt::Assign(p, e) => self.queue(vec![Task::Eval(e), Task::Assign(p)]),
            Stmt::Expr(e) => self.queue(vec![Task::Eval(e), Task::Lose]),
            // The message is read only on the way to a trap.
            Stmt::Assert { cond, .. } => self.queue(vec![Task::Eval(cond), Task::Lose]),
            Stmt::Defer(e) => {
                if let Some(s) = self.scopes.last_mut() {
                    s.defers.extend(changed(e).into_iter().map(Path::of));
                }
            }
            Stmt::Guard {
                pat,
                value,
                error,
                els,
                ..
            } => {
                let mut tasks = vec![Task::Eval(value), Task::Fork(true), Task::Arm, Task::Open];
                tasks.extend(error.map(Task::Fresh));
                tasks.extend([
                    Task::Eval(els),
                    Task::Close,
                    Task::Lose,
                    Task::Arm,
                    Task::Unfork,
                    Task::Bind { pat, payload: true },
                ]);
                self.queue(tasks);
            }
            Stmt::While { cond, body, at } => {
                let mut tasks = vec![Task::Loop(*at)];
                if !matches!(cond, Expr::Bool(true)) {
                    tasks.extend([Task::Eval(cond), Task::Lose, Task::Test]);
                }
                tasks.extend([Task::Eval(body), Task::Lose, Task::LoopEnd]);
                self.queue(tasks);
            }
            Stmt::WhileSome {
                pat,
                value,
                body,
                at,
            } => self.queue(vec![
                Task::Loop(*at),
                Task::Eval(value),
                Task::Test,
                Task::Open,
                Task::Bind { pat, payload: true },
                Task::Eval(body),
                Task::Close,
                Task::Lose,
                Task::LoopEnd,
            ]),
            Stmt::ForRange {
                pat,
                low,
                high,
                body,
                at,
                ..
            } => self.for_loop(&[low, high], pat, body, *at),
            Stmt::ForEach {
                pat,
                items,
                body,
                at,
                ..
            } => self.for_loop(&[items], pat, body, *at),
        }
    }

    /// A `for`: what it names holds its item to the end of the pass, so an
    /// item has a new value here, and the name is its owner.
    fn for_loop(&mut self, over: &[&'p Expr], pat: &'p Pat, body: &'p Expr, at: Loc) {
        let mut tasks = Vec::new();
        for e in over {
            tasks.extend([Task::Eval(e), Task::Lose]);
        }
        tasks.extend([
            Task::Loop(at),
            Task::Test,
            Task::Open,
            Task::New,
            Task::Bind {
                pat,
                payload: false,
            },
            Task::Eval(body),
            Task::Close,
            Task::Lose,
            Task::LoopEnd,
        ]);
        self.queue(tasks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// However many deferred calls change a place, each way out of their
    /// block ends it once.
    #[test]
    fn a_jump_ends_a_deferred_place_once() {
        const N: usize = 50;
        let grow = Expr::CallValue {
            callee: Box::new(Expr::Unit),
            args: vec![Arg::Mut(Place {
                root: 0,
                fields: Vec::new(),
            })],
            loc: Loc::default(),
            forward: false,
        };
        let again = Expr::If {
            cond: Box::new(Expr::Bool(true)),
            then: Box::new(Expr::Continue(0)),
            els: None,
        };
        let mut stmts = vec![Stmt::Defer(grow); N];
        stmts.extend(vec![Stmt::Expr(again); N]);
        let body = Expr::Block {
            stmts: vec![Stmt::While {
                cond: Expr::Bool(true),
                body: Expr::Block { stmts, tail: None },
                at: Loc::default(),
            }],
            tail: None,
        };
        let types = FuncTypes {
            slots: vec![ValTy::List(Box::new(ValTy::Bool))],
            names: vec![None],
            ret: ValTy::Unit,
            lambdas: Vec::new(),
        };
        let prog = Program::default();
        let ends = (read(&prog, &body, &types).blocks.iter())
            .flat_map(|b| &b.events)
            .filter(|e| matches!(e, Event::New { to } if to.root == 0))
            .count();
        assert_eq!(ends, N + 1);
    }
}
