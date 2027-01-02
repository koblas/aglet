//! Whether a type implements an interface (spec section 6, design 018):
//! through a bound, a built-in implementation, `Data`'s structural rule,
//! or an `impl` whose own bounds hold for the type (conditional
//! implementations, decision MB-5).

use super::StdSigs;
use super::env::{Env, ImplEntry, ImplKey, fit, nodes};
use super::std_sigs::Owner;
use super::ty::{Bound, Def, ParamId, Prim, Tri, Ty, args_match, subst};
use crate::std_lib;
use std::collections::HashMap;

/// The nodes of the types one [`Query`] judges, beside those its package's
/// `impl` lines can ask for: only a type that grows as its refinement base
/// or its lines unfold, which has its own report, passes it.
const MAX_QUERY_NODES: usize = 1 << 18;

/// One `implements` query. A goal is a type and a bound, and holds only by a
/// chain of `impl` lines that ends (DOC-SPEC 6, decision IL-17), so each
/// starts at `No` and is judged again whenever one it asked for rises: a
/// `No` read from a goal still open is never kept.
#[derive(Default)]
struct Query {
    goals: Vec<Goal>,
    ids: HashMap<(Ty, Bound), usize>,
    /// The goals to judge, the last first.
    todo: Vec<usize>,
    /// The nodes of types left before a new goal is not judged.
    room: usize,
}

struct Goal {
    key: (Ty, Bound),
    answer: Tri,
    queued: bool,
    /// The goals judged with this answer.
    readers: Vec<usize>,
}

impl Query {
    /// The answer so far to whether `t` implements `b`, for goal `reader`.
    fn ask(&mut self, t: &Ty, b: &Bound, reader: Option<usize>) -> Tri {
        let key = (t.clone(), b.clone());
        let id = match self.ids.get(&key) {
            Some(id) => *id,
            None => {
                let size = b.args.iter().map(nodes).sum::<usize>() + nodes(t);
                let Some(room) = self.room.checked_sub(size) else {
                    return Tri::Unknown;
                };
                self.room = room;
                let id = self.goals.len();
                self.ids.insert(key.clone(), id);
                self.goals.push(Goal {
                    key,
                    answer: Tri::No,
                    queued: true,
                    readers: Vec::new(),
                });
                self.todo.push(id);
                id
            }
        };
        let Some(goal) = self.goals.get_mut(id) else {
            return Tri::Unknown;
        };
        if let Some(r) = reader
            && goal.readers.last() != Some(&r)
        {
            goal.readers.push(r);
        }
        goal.answer
    }

    /// The next goal to judge.
    fn next(&mut self) -> Option<(usize, (Ty, Bound))> {
        let id = self.todo.pop()?;
        let goal = self.goals.get_mut(id)?;
        goal.queued = false;
        Some((id, goal.key.clone()))
    }

    /// Records answer `r` of goal `id`, and has its readers judged again
    /// when it rose. An answer never falls, so a query ends.
    fn answer(&mut self, id: usize, r: Tri) {
        let rank = |t: Tri| match t {
            Tri::No => 0,
            Tri::Unknown => 1,
            Tri::Yes => 2,
        };
        let Some(goal) = self.goals.get_mut(id) else {
            return;
        };
        if rank(r) <= rank(goal.answer) {
            return;
        }
        goal.answer = r;
        for reader in std::mem::take(&mut goal.readers) {
            if let Some(g) = self.goals.get_mut(reader)
                && !g.queued
            {
                g.queued = true;
                self.todo.push(reader);
            }
        }
    }
}

/// Whether a type implements a bound, as far as the asker knows.
type Ask<'q> = dyn FnMut(&Ty, &Bound) -> Tri + 'q;

/// The prelude error types, which implement `Show` (DOC-SPEC 3). Sums
/// such as `Ordering` get no derived `Show` (decision GN-9).
const SHOWN_PRELUDE: &[&str] = &["Cancelled", "Trap"];

/// The prelude types without `Show` whose text is `string.debug`'s:
/// `f"{xs}"` on one is E0240, fixed with `string.debug` (DOC-SPEC 6). The
/// collections have no `Show`, and `Option`, `Result` and `Timed` are
/// sums, which get no derived one (DOC-SPEC 4, decision GN-30).
const DEBUG_ONLY: &[&str] = &["List", "Map", "Set", "Option", "Result", "Timed"];

/// Whether `t` is a collection, tuple, `Option`, `Result`, `Timed` or
/// `Seq`, whose text is `string.debug`'s and which can take no
/// `impl Show` of its own.
pub(crate) fn debug_only(t: &Ty) -> bool {
    match t {
        Ty::Tuple(_) => true,
        Ty::Named(Def::Prelude(n), _) => DEBUG_ONLY.contains(n) || *n == "Seq",
        _ => false,
    }
}

impl<'a> Env<'a> {
    /// Whether `t` implements bound `b`: its interface, with its type
    /// arguments exactly (decision GN-21). `Unknown` when `t` is not
    /// decided, or not modelled (std and foreign types).
    pub(crate) fn implements(&self, t: &Ty, b: &Bound) -> Tri {
        let mut q = Query {
            room: MAX_QUERY_NODES.saturating_add(self.impls.len().saturating_mul(nodes(t))),
            ..Query::default()
        };
        q.ask(t, b, None);
        while let Some((id, (t, b))) = q.next() {
            let r = self.judge(&t, &b, &mut |t, b| q.ask(t, b, Some(id)));
            if id == 0 && r == Tri::Yes {
                return r;
            }
            q.answer(id, r);
        }
        q.goals.first().map_or(Tri::Unknown, |g| g.answer)
    }

    /// [`Env::implements`] for a bound checked in `unit`: `Json` depends
    /// on where it is checked, since an opaque type has a codec only in
    /// its home module.
    pub(crate) fn implements_in(&self, t: &Ty, b: &Bound, unit: usize) -> Tri {
        if b.iface == Def::Prelude("Json") {
            self.is_json(t, self.module_of(unit))
        } else {
            self.implements(t, b)
        }
    }

    /// [`Env::implements`], one step: `ask` answers for each bound it rests on.
    fn judge(&self, t: &Ty, b: &Bound, ask: &mut Ask<'_>) -> Tri {
        let iface = &b.iface;
        if *iface == Def::Prelude("Data") {
            return self.is_data(t);
        }
        if *iface == Def::Prelude("Json") {
            return self.is_json(t, self.json_home.get());
        }
        // Each level of `t`'s refinement chain, nearest first, as dispatch
        // walks it (decision IV-22b): a level past a legal chain's
        // `MAX_DEPTH` refinements and its root is not seen.
        let mut last = t.clone();
        for (i, l) in self.levels(t).enumerate() {
            match self.implements_here(&l, b, ask) {
                Tri::No => {}
                r => return r,
            }
            if i == 0 {
                // A set-aside operator `impl` is the root cause: the bound
                // counts as met (OP-R2).
                if self.poisoned(t, iface) {
                    return Tri::Yes;
                }
                // A refinement does not itself implement `Add`, `Sub`, `Mul`
                // or another interface that hands back `Self`: only its
                // base does (DOC-SPEC 12).
                if self.refinement_lacks(iface) && self.refinement_base(t).is_some() {
                    return Tri::No;
                }
            }
            last = l;
        }
        // A chain on a cycle has its own E0254.
        if self.meets_cycle(&last) {
            return Tri::Unknown;
        }
        Tri::No
    }

    /// [`Env::implements`] at `t` alone, not its refinement bases.
    fn implements_here(&self, t: &Ty, b: &Bound, ask: &mut Ask<'_>) -> Tri {
        let iface = &b.iface;
        // A std type has exactly the prelude and std interfaces its listing
        // names (decisions SL-21, STB-2), and a std interface's std impls
        // are all listed (SL-28). Every std error type has `Show` (DOC-SPEC
        // 3). A std refinement (`http.Status`) has its base's, below, as a
        // package one does; a package's own interface is the package's
        // impls' to answer (SL-24).
        if let Ty::Named(Def::Std(m, n), _) = t
            && matches!(iface, Def::Prelude(_) | Def::Std(..))
            && self.std.refinement_base(m, n).is_none()
        {
            if self.std.implements(m, n, iface) == Some(true)
                || (*iface == Def::Prelude("Show") && super::std_sigs::std_error(m, n))
            {
                return Tri::Yes;
            }
            return Tri::No;
        }
        match t {
            Ty::Unknown | Ty::Var(_) | Ty::Never => return Tri::Unknown,
            Ty::Param(p) => {
                // An interface is implemented once, whatever the arguments
                // (DOC-SPEC 6): the bound that names it decides.
                if let Some(have) = self.bounds(p).into_iter().find(|x| x.iface == *iface) {
                    return args_match(&b.args, &have.args);
                }
                return self.by_impl(t, b, ask);
            }
            // A union meets a bound when every member does and the
            // interface takes `Self` only as a receiver (decision UN-7).
            Ty::Union(ms) => {
                if !self.union_callable(iface) {
                    return Tri::No;
                }
                let mut acc = Tri::Yes;
                for m in ms {
                    match ask(m, b) {
                        Tri::No => return Tri::No,
                        Tri::Unknown => acc = Tri::Unknown,
                        Tri::Yes => {}
                    }
                }
                return acc;
            }
            _ => {}
        }
        if let Some(b) = builtin(t, iface) {
            return b;
        }
        self.by_impl(t, b, ask)
    }

    /// Whether a type argument inferred at `t` from values of types `met`
    /// fails a bound of `iface` only because of a set-aside operator
    /// `impl` (decision OP-R2): each value is at a refinement of `t`'s
    /// root where `iface` is poisoned. A generic call reads a refinement
    /// at its root, where the poison is not seen.
    pub(crate) fn poisoned_args(&self, met: &[Ty], t: &Ty, iface: &Def) -> bool {
        let root = self.root(t);
        let mut any = false;
        for a in met {
            if matches!(a, Ty::Never | Ty::Unknown | Ty::Var(_)) {
                continue;
            }
            if !(self.poisoned(a, iface) && self.root(a) == root) {
                return false;
            }
            any = true;
        }
        any
    }

    /// An `impl` of `b`'s interface that fits `t` with `b`'s arguments,
    /// its own bounds judged against what its parameters stand for.
    fn by_impl(&self, t: &Ty, b: &Bound, ask: &mut Ask<'_>) -> Tri {
        let mut acc = Tri::No;
        for e in self
            .impls_for(t)
            .filter(|e| e.iface.as_ref() == Some(&b.iface))
        {
            match self.applies_in(e, t, Some(&b.args), ask) {
                Tri::Yes => return Tri::Yes,
                Tri::Unknown => acc = Tri::Unknown,
                Tri::No => {}
            }
        }
        acc
    }

    /// Whether a value of type `want` can occur inside a value of type `e`,
    /// where `e.find_cause<want>()` looks (spec section 9; decisions UN-5,
    /// UN-13): `e` itself, a union's members, a record's fields, a sum's
    /// payloads and a newtype's `.value`, with type arguments substituted,
    /// and through `Option`. Not collections, functions or tuples. A std
    /// type with no body answers `Unknown`.
    pub(crate) fn cause_occurs(&self, e: &Ty, want: &Ty) -> Tri {
        let mut seen: Vec<Ty> = Vec::new();
        self.occurs_in(e, want, &mut seen)
    }

    fn occurs_in(&self, e: &Ty, want: &Ty, seen: &mut Vec<Ty>) -> Tri {
        // A refinement's value is a value of its base (DOC-SPEC 4).
        if e == want || self.refinement_base(e).as_ref() == Some(want) {
            return Tri::Yes;
        }
        // A revisit adds nothing; a walk past the cap (a type that grows
        // as it unfolds) stays silent.
        if seen.contains(e) {
            return Tri::No;
        }
        if seen.len() > 64 {
            return Tri::Unknown;
        }
        let parts: Vec<Ty> = match e {
            Ty::Unknown | Ty::Var(_) | Ty::Param(_) => return Tri::Unknown,
            Ty::Union(ms) => ms.clone(),
            Ty::Named(Def::Prelude("Option"), args) => args.clone(),
            Ty::Named(Def::Pkg { .. } | Def::Std(..), _) => {
                match (self.fields(e), self.payloads(e)) {
                    (Some(fs), _) => fs.into_iter().map(|(_, t)| t).collect(),
                    (None, Some(ps)) => ps,
                    // A std type with no body (`time.Instant`) is opaque.
                    (None, None) if matches!(e, Ty::Named(Def::Std(..), _)) => return Tri::Unknown,
                    (None, None) => Vec::new(),
                }
            }
            _ => Vec::new(),
        };
        if parts.is_empty() {
            return Tri::No;
        }
        seen.push(e.clone());
        let mut acc = Tri::No;
        for p in &parts {
            match self.occurs_in(p, want, seen) {
                Tri::Yes => return Tri::Yes,
                Tri::Unknown => acc = Tri::Unknown,
                Tri::No => {}
            }
        }
        acc
    }

    /// Whether every function of `iface` takes `Self` as its receiver
    /// alone, so the compiler's per-member `match` can run it on a union
    /// (decision UN-7). Laws do not count.
    pub(crate) fn union_callable(&self, iface: &Def) -> bool {
        let names: Vec<String> = match iface {
            Def::Prelude(n) => super::env::PRELUDE_IFACE_METHODS
                .iter()
                .find(|(i, _)| i == n)
                .map(|(_, ms)| ms.iter().map(|m| (*m).to_string()).collect())
                .unwrap_or_default(),
            Def::Pkg { module, name } => self.iface_methods(*module, name).unwrap_or_default(),
            Def::Std(m, n) => self.std_iface_methods(m, n),
        };
        names.iter().all(|m| match self.iface_member(iface, m) {
            super::env::IfaceMember::Fn(sig) => super::infer::self_only_receiver(&sig),
            _ => true,
        })
    }

    /// For `t` that does not implement `b`: the argument and bound of an
    /// `impl` of `b` that fits `t` but whose bound fails, as in
    /// "`Pair<Point>` implements `Show` only where `Point: Show`".
    pub(crate) fn blocked_by(&self, t: &Ty, b: &Bound) -> Option<(Ty, Bound)> {
        self.impls_for(t)
            .filter(|e| e.iface.as_ref() == Some(&b.iface))
            .find_map(|e| {
                match self.unmet(e, t, Some(&b.args), &mut |t, b| self.implements(t, b)) {
                    Some(Some((arg, b, Tri::No))) => Some((arg, b)),
                    _ => None,
                }
            })
    }

    /// How `t` implements generic interface `iface`, when it does with
    /// some arguments: its bound's, or a fitting impl's. For messages: "it
    /// implements `Into<Int>`".
    pub(crate) fn implemented_as(&self, t: &Ty, iface: &Def) -> Option<Bound> {
        if self.iface_arity(iface) == 0 {
            return None;
        }
        if let Ty::Param(p) = t
            && let Some(b) = self.bounds(p).into_iter().find(|b| b.iface == *iface)
        {
            return Some(b);
        }
        self.impls_for(t)
            .filter(|e| e.iface.as_ref() == Some(iface))
            .find_map(|e| {
                let binds = fit_impl(e, t)?;
                let map = impl_map(e, &binds);
                Some(Bound {
                    iface: iface.clone(),
                    args: e.iface_args.iter().map(|a| subst(a, &map, 0)).collect(),
                })
            })
    }

    /// Whether impl `e` applies to `t`: its target fits, and each of its
    /// parameters' bounds holds for what that parameter stands for.
    pub(crate) fn impl_applies(&self, e: &ImplEntry, t: &Ty) -> Tri {
        self.applies_in(e, t, None, &mut |t, b| self.implements(t, b))
    }

    fn applies_in(&self, e: &ImplEntry, t: &Ty, args: Option<&[Ty]>, ask: &mut Ask<'_>) -> Tri {
        match self.unmet(e, t, args, ask) {
            None => Tri::No,
            Some(None) => Tri::Yes,
            Some(Some((_, _, Tri::Unknown))) => Tri::Unknown,
            Some(Some(_)) => Tri::No,
        }
    }

    /// `None` when `e`'s target does not fit `t`, or its interface's
    /// arguments are not `args` (when given); else the first bound of
    /// `e`'s parameters that does not hold (the argument, the bound, and
    /// `No` or `Unknown`), or `None` inside when all hold. Arguments not
    /// decided count as an `Unknown` bound.
    fn unmet(
        &self,
        e: &ImplEntry,
        t: &Ty,
        args: Option<&[Ty]>,
        ask: &mut Ask<'_>,
    ) -> Option<Option<(Ty, Bound, Tri)>> {
        let binds = fit_impl(e, t)?;
        let map = impl_map(e, &binds);
        let mut unknown = None;
        if let (Some(want), Some(iface)) = (args, &e.iface) {
            let have: Vec<Ty> = e.iface_args.iter().map(|a| subst(a, &map, 0)).collect();
            match args_match(want, &have) {
                Tri::No => return None,
                Tri::Unknown => {
                    let b = Bound {
                        iface: iface.clone(),
                        args: want.to_vec(),
                    };
                    unknown = Some((t.clone(), b, Tri::Unknown));
                }
                Tri::Yes => {}
            }
        }
        let names = self
            .ast(e.unit)
            .map(|a| Env::tparam_names(&a, e.node))
            .unwrap_or_default();
        for (index, name) in names.iter().enumerate() {
            let p = ParamId {
                unit: e.unit,
                owner: e.node,
                index,
                name: name.as_str().into(),
            };
            let arg = binds
                .iter()
                .find(|(i, _)| *i == index)
                .map_or(Ty::Unknown, |(_, a)| a.clone());
            for b in self.bounds(&p) {
                let b = b.subst(&map);
                match ask(&arg, &b) {
                    Tri::No => return Some(Some((arg, b, Tri::No))),
                    Tri::Unknown if unknown.is_none() => {
                        unknown = Some((arg.clone(), b, Tri::Unknown));
                    }
                    _ => {}
                }
            }
        }
        Some(unknown)
    }
}

/// What impl `e`'s parameters stand for when its target fits `t`, by
/// index; `None` when it does not fit.
fn fit_impl(e: &ImplEntry, t: &Ty) -> Option<Vec<(usize, Ty)>> {
    let key_ok = match (&e.key, t) {
        (ImplKey::Blanket, _) => true,
        (ImplKey::Other, _) => false,
        (ImplKey::Named(d), Ty::Named(x, _)) => d == x,
        (ImplKey::Prim(p), Ty::Prim(q)) => p == q,
        (ImplKey::Tuple(n), Ty::Tuple(ts)) => *n == ts.len(),
        (ImplKey::Unit, Ty::Unit) => true,
        _ => false,
    };
    let mut binds = Vec::new();
    (key_ok && fit(&e.target, e.node, t, 0, &mut binds)).then_some(binds)
}

/// The substitution of impl `e`'s parameters by `binds`; one the target
/// leaves open is undecided.
fn impl_map<'b>(e: &ImplEntry, binds: &'b [(usize, Ty)]) -> impl Fn(&ParamId) -> Option<Ty> + 'b {
    let node = e.node;
    move |p: &ParamId| {
        (p.owner == node).then(|| {
            binds
                .iter()
                .find(|(i, _)| *i == p.index)
                .map_or(Ty::Unknown, |(_, a)| a.clone())
        })
    }
}

/// Whether `iface` is prelude `Add`, `Sub` or `Mul`, which a refinement
/// does not implement (DOC-SPEC 12).
pub(crate) fn is_arithmetic(iface: &Def) -> bool {
    matches!(iface, Def::Prelude("Add" | "Sub" | "Mul"))
}

/// The type that has a method `name`, among prelude type `base`, or that of
/// std module `module`, and its own bases: a method of its listing, or one
/// built in, as `cmp` and `show` are for `Int`.
pub(crate) fn std_method_level(
    std: &StdSigs,
    module: Option<&str>,
    base: &str,
    name: &str,
) -> Option<&'static str> {
    let mut t = match module {
        Some(m) => {
            let (m, n) = super::std_sigs::std_type(m, base)?;
            Ty::Named(Def::Std(m, n), Vec::new())
        }
        None => match Prim::from_name(base) {
            Some(p) => Ty::Prim(p),
            None => {
                let n = std_lib::prelude_type(base)?;
                Ty::prelude(n, Vec::new())
            }
        },
    };
    loop {
        let level = match &t {
            Ty::Prim(p) => p.name(),
            Ty::Named(Def::Prelude(n) | Def::Std(_, n), _) => n,
            _ => return None,
        };
        let shared = matches!(t, Ty::Named(Def::Prelude("Io" | "TaskScope"), _));
        let listed = std
            .member(&t, name)
            .or_else(|| std.member(&shared.then(|| Owner::CALLER.ty())?, name))
            .is_some_and(|s| s.receiver.is_some());
        let built_in = || {
            (super::env::PRELUDE_IFACE_METHODS.iter())
                .filter(|(_, ms)| ms.contains(&name))
                .map(|(i, _)| Def::Prelude(i))
                .any(|i| match &t {
                    Ty::Named(Def::Std(m, n), _) => std.implements(m, n, &i) == Some(true),
                    _ => builtin(&t, &i) == Some(Tri::Yes),
                })
        };
        if listed || built_in() {
            return Some(level);
        }
        // Each step leaves a refinement for its base, so the loop ends.
        t = match &t {
            Ty::Named(Def::Prelude(n), _) if std_lib::PRELUDE_REFINEMENTS.contains(n) => {
                Ty::Prim(Prim::Int)
            }
            Ty::Named(Def::Std(m, n), _) => std.refinement_base(m, n)?.clone(),
            _ => return None,
        };
    }
}

/// The interfaces built-in types implement (DOC-SPEC 6 and 13).
pub(crate) fn builtin(t: &Ty, iface: &Def) -> Option<Tri> {
    let Def::Prelude(i) = iface else {
        return None;
    };
    let yes = |b: bool| Some(if b { Tri::Yes } else { Tri::No });
    match t {
        Ty::Prim(p) => match *i {
            // Every width of `Int` and `Float`, `Bool` and `String`
            // (decision GN-9).
            "Show" => yes(*p != Prim::Bytes),
            "Ord" => yes(*p != Prim::Bool),
            "Add" | "Sub" | "Mul" => yes(p.is_int() || p.is_float()),
            _ => None,
        },
        Ty::Unit => match *i {
            "Show" => yes(true),
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        // A prelude refinement implements what its base does (DOC-SPEC 4):
        // `Natural` is `Ord` through `Int`.
        Ty::Named(Def::Prelude(n), _) if crate::std_lib::PRELUDE_REFINEMENTS.contains(n) => None,
        Ty::Named(Def::Prelude(n), _) => match *i {
            "Show" if SHOWN_PRELUDE.contains(n) => yes(true),
            // No other prelude type has `Show`: not `List`, `Map` and `Set`
            // (DOC-SPEC 6), nor the sums `Option`, `Result`, `Timed`,
            // `Ordering` and `TrapKind` (DOC-SPEC 4: no derived `Show`),
            // nor `Seq` (decision SR-14), nor the handles `Io`, `Task`,
            // `Sender` and the rest, to which the spec gives none (GN-30).
            "Show" => yes(false),
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        // Tuples have no `Show` (DOC-SPEC 6, decision GN-9).
        Ty::Tuple(_) => match *i {
            "Show" => yes(false),
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        Ty::Fn(..) => match *i {
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::{PackageSource, check_package};
    use std::fmt::Write;

    /// The codes of the reports on a one-file package holding `body`, its
    /// layout aside.
    fn codes(body: &str) -> Vec<&'static str> {
        let manifest =
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2027\"\n".to_string();
        let report = check_package(PackageSource {
            manifest: manifest.into_bytes(),
            files: vec![(
                "src/main.agl".to_string(),
                format!("module app\n\n{body}").into_bytes(),
            )],
        });
        (report.files.iter())
            .flat_map(|f| f.diagnostics.iter().map(|d| d.code))
            .filter(|c| *c != "format-file-not-canonical")
            .collect()
    }

    /// Interfaces `I0` to `I{n}`, a line for every type from each to the
    /// next, and a call that needs `I0` of a type with the method.
    fn lines(n: usize) -> String {
        let mut s = String::from(
            "type Box = { n: Int }\n\nfn Box.m(self) -> Int {\n  self.n\n}\n\nfn need<T: I0>(x: T) -> Int {\n  x.m()\n}\n\nfn go(x: Box) -> Int {\n  need(x)\n}\n",
        );
        for i in 0..=n {
            write!(s, "\ninterface I{i} {{\n  fn m(self) -> Int\n}}\n").expect("a string");
        }
        for i in 0..n {
            write!(s, "\nimpl<T: I{}> I{i} for T\n", i + 1).expect("a string");
        }
        s
    }

    /// A chain counts at any length when it ends, and never when it does
    /// not (IL-17).
    #[test]
    fn a_long_chain_of_blanket_lines_counts_only_when_it_ends() {
        for n in [3, 20, 200] {
            let chain = lines(n);
            let ended = format!("{chain}\nimpl I{n} for Box\n");
            assert_eq!(codes(&ended), [""; 0], "{n} lines and an end");
            let ring = format!("{chain}\nimpl<T: I0> I{n} for T\n");
            assert_eq!(codes(&ring), ["type-bound-not-satisfied"], "a ring of {n}");
        }
    }

    /// Each level of a nested type is judged, however deep.
    #[test]
    fn a_nested_type_is_judged_to_its_end() {
        let nested = |inner: &str| {
            let t = format!("{}{inner}{}", "Pack<".repeat(40), ">".repeat(40));
            format!(
                "interface Named {{\n  fn name(self) -> Int\n}}\n\ntype Pack<T> = {{ item: T }}\n\nfn Pack<T: Named>.name(self) -> Int {{\n  self.item.name()\n}}\n\nimpl<T: Named> Named for Pack<T>\n\ntype Dog = {{ n: Int }}\n\nfn Dog.name(self) -> Int {{\n  self.n\n}}\n\nimpl Named for Dog\n\nfn need<T: Named>(x: T) -> Int {{\n  x.name()\n}}\n\nfn go(x: {t}) -> Int {{\n  need(x)\n}}\n"
            )
        };
        assert_eq!(codes(&nested("Dog")), [""; 0]);
        assert_eq!(codes(&nested("Int")), ["type-bound-not-satisfied"]);
    }

    /// A refinement whose base holds a larger instance of it asks for a new
    /// type at each step: the query still ends, and the call adds no
    /// report.
    #[test]
    fn a_type_that_grows_as_it_unfolds_ends_the_query() {
        let found = codes(
            "interface P {\n  fn p(self) -> Int\n}\n\nimpl<T: P> P for List<T>\n\ntype A<T> = List<A<List<T>>> len 0..=3\n\nfn need<T: P>(x: T) -> Int {\n  1\n}\n\nfn go(x: A<Int>) -> Int {\n  need(x)\n}\n",
        );
        assert_eq!(
            found,
            ["type-impl-member-missing", "type-instantiation-unbounded"]
        );
    }
}
