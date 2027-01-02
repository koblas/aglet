//! How much of a function its contract test can show (DOC-SPEC 12, "How a
//! contract is backed"; design 1092), read from the program without a run.

use crate::forall::Few;
use agl_ir::walk::children;
use agl_ir::{
    Codec, CodecId, ContractTest, Expr, FuncId, OrdBy, Program, Slot, StdRef, StreamImpl,
};
use std::collections::{HashMap, HashSet};

/// Whether contract test `test` tries every argument set, as it does when
/// there are few; `None` when a parameter's type has no generator, so that
/// the test cannot run.
pub fn few_sets(prog: &Program, test: &ContractTest) -> Option<bool> {
    let mut seen = HashSet::new();
    let mut todo = vec![test.args];
    while let Some(c) = todo.pop() {
        if seen.insert(c) {
            let codec = prog.codecs.get(c as usize)?;
            if matches!(codec, Codec::Unsupported(_)) {
                return None;
            }
            parts(codec, &mut todo);
        }
    }
    Some(Few::new(prog, test.args).is_some())
}

/// The functions of a program that can build a `Map` or a `Set`, whose
/// order may change a result. It over-approximates: everything a body names
/// counts as run.
pub struct Unordered<'p> {
    prog: &'p Program,
    found: HashSet<Part>,
}

/// A part of a program that code names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Part {
    /// A function with all of its clauses.
    Func(FuncId),
    Lambda(u32),
    Const(u32),
    /// A value of this codec that is made.
    Codec(CodecId),
}

impl<'p> Unordered<'p> {
    /// Reads each part of `prog` once.
    pub fn new(prog: &'p Program) -> Self {
        let ids = |n: usize| 0..u32::try_from(n).unwrap_or(u32::MAX);
        let parts = (ids(prog.funcs.len()).map(Part::Func))
            .chain(ids(prog.lambdas.len()).map(Part::Lambda))
            .chain(ids(prog.consts.len()).map(Part::Const))
            .chain(ids(prog.codecs.len()).map(Part::Codec));
        // Who names each part, and the parts that build one themselves.
        let mut named_by: HashMap<Part, Vec<Part>> = HashMap::new();
        let mut todo = Vec::new();
        for part in parts {
            let mut names = Names::new(prog);
            names.part(part);
            if names.builds {
                todo.push(part);
            }
            for n in names.out {
                named_by.entry(n).or_default().push(part);
            }
        }
        let mut found = HashSet::new();
        while let Some(part) = todo.pop() {
            if found.insert(part) {
                todo.extend(named_by.get(&part).into_iter().flatten());
            }
        }
        Unordered { prog, found }
    }

    /// Whether a run of `func` that checks no `ensures` clause but number
    /// `clause` of those its contract keeps can build one.
    pub fn reaches(&self, func: FuncId, clause: usize) -> bool {
        let Some(f) = self.prog.funcs.get(func as usize) else {
            return true;
        };
        let mut names = Names::new(self.prog);
        names.code([&f.body]);
        if let Some(c) = &f.contract {
            names.code(c.requires.iter().map(|k| &k.cond));
            if let Some(k) = c.ensures.get(clause) {
                let read = names.code([&k.cond]);
                let olds = c.olds.iter().filter(|(slot, _)| read.contains(slot));
                names.code(olds.map(|(_, e)| e));
            }
        }
        names.builds || names.out.iter().any(|p| self.found.contains(p))
    }
}

/// Whether std member `owner.name` can give a `Map` or a `Set` that it was
/// not given: a member of either type, and what makes one of something else.
pub fn makes_unordered(owner: &str, name: &str) -> bool {
    matches!(owner, "Map" | "Set" | "json") || (owner, name) == ("Seq", "to_set")
}

/// What code names and builds, without what it names in turn.
struct Names<'p> {
    prog: &'p Program,
    out: HashSet<Part>,
    /// It builds a `Map` or a `Set` itself.
    builds: bool,
}

impl<'p> Names<'p> {
    fn new(prog: &'p Program) -> Self {
        Names {
            prog,
            out: HashSet::new(),
            builds: false,
        }
    }

    /// Adds what `part` names.
    fn part(&mut self, part: Part) {
        let prog = self.prog;
        match part {
            Part::Func(id) => {
                let Some(f) = prog.funcs.get(id as usize) else {
                    return;
                };
                self.code([&f.body]);
                if let Some(c) = &f.contract {
                    let clauses = c.requires.iter().chain(&c.ensures);
                    self.code(clauses.map(|k| &k.cond));
                    self.code(c.olds.iter().map(|(_, e)| e));
                }
            }
            Part::Lambda(id) => {
                self.code(prog.lambdas.get(id as usize).map(|l| &l.body));
            }
            Part::Const(id) => {
                self.code(prog.consts.get(id as usize).map(|c| &c.body));
            }
            Part::Codec(id) => {
                if let Some(codec) = prog.codecs.get(id as usize) {
                    self.codec(codec);
                }
            }
        }
    }

    /// Adds what the expressions `roots` name; the slots that they read.
    fn code(&mut self, roots: impl IntoIterator<Item = &'p Expr>) -> HashSet<Slot> {
        let mut read = HashSet::new();
        let mut todo: Vec<&Expr> = roots.into_iter().collect();
        while let Some(e) = todo.pop() {
            if let Expr::Local(slot) = e {
                read.insert(*slot);
            }
            self.expr(e);
            children(e, &mut todo);
        }
        read
    }

    /// Adds what `e` names beside its children.
    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Call { func, .. } | Expr::Func(func) | Expr::Foreign { func, .. } => {
                self.out.insert(Part::Func(*func));
            }
            Expr::Closure(id) => {
                self.out.insert(Part::Lambda(*id));
            }
            Expr::Const(id) => {
                self.out.insert(Part::Const(*id));
            }
            Expr::Std {
                op,
                ord,
                codec,
                stream,
                ..
            }
            | Expr::StdFunc {
                op,
                ord,
                codec,
                stream,
                ..
            } => {
                self.order(*ord);
                match stream {
                    Some(StreamImpl::Source { fill }) => {
                        self.out.insert(Part::Func(*fill));
                    }
                    Some(StreamImpl::Sink { drain, finish }) => {
                        self.out.extend([Part::Func(*drain), Part::Func(*finish)]);
                    }
                    None => {}
                }
                self.builds |= (self.prog.std.get(*op as usize))
                    .is_none_or(|StdRef { owner, name, .. }| makes_unordered(owner, name));
                self.out.extend(codec.map(Part::Codec));
            }
            _ => {}
        }
    }

    fn order(&mut self, ord: Option<OrdBy>) {
        if let Some(OrdBy::Func(f)) = ord {
            self.out.insert(Part::Func(f));
        }
    }

    /// Adds what a value of `codec` holds, and the functions that making
    /// one runs.
    fn codec(&mut self, codec: &Codec) {
        match codec {
            Codec::Map { .. } | Codec::Set(_) | Codec::Value => self.builds = true,
            Codec::TreeSet { ord, .. } | Codec::TreeMap { ord, .. } => self.order(Some(*ord)),
            Codec::Record { holds: Some(h), .. } => {
                self.out.insert(Part::Func(h.func));
            }
            _ => {}
        }
        let mut inside = Vec::new();
        parts(codec, &mut inside);
        self.out.extend(inside.into_iter().map(Part::Codec));
    }
}

/// Pushes the codecs directly inside `codec` onto `out`.
fn parts(codec: &Codec, out: &mut Vec<CodecId>) {
    match codec {
        Codec::Unit
        | Codec::Bool
        | Codec::Char
        | Codec::Int(_)
        | Codec::Float(_)
        | Codec::Str
        | Codec::Bytes
        | Codec::Instant
        | Codec::Duration
        | Codec::Value
        | Codec::Unsupported(_) => {}
        Codec::List(c)
        | Codec::Set(c)
        | Codec::TreeSet { item: c, .. }
        | Codec::Option { some: c, .. }
        | Codec::Newtype { inner: c, .. }
        | Codec::Refine { base: c, .. } => out.push(*c),
        Codec::Map { key, value, .. } | Codec::TreeMap { key, value, .. } => {
            out.extend([*key, *value]);
        }
        Codec::Tuple(cs) | Codec::Record { fields: cs, .. } | Codec::Union(cs) => out.extend(cs),
        Codec::Sum { variants, .. } => out.extend(variants.iter().flatten()),
    }
}
