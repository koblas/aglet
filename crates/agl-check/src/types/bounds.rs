//! Whether a type implements an interface (spec section 6, design 018):
//! through a bound, a built-in implementation, `Data`'s structural rule,
//! or an `impl` whose own bounds hold for the type (conditional
//! implementations, decision MB-5).

use super::env::{Env, ImplEntry, ImplKey, fit};
use super::ty::{Bound, Def, ParamId, Prim, Tri, Ty, args_match, subst};
use std::collections::HashMap;

/// One `implements` query: the pairs being decided, so a cycle of blanket
/// impls bounded by each other ends (`Unknown`), and the pairs decided,
/// so a diamond of bounds is walked once.
#[derive(Default)]
pub(crate) struct Query {
    open: Vec<(Ty, Bound)>,
    done: HashMap<(Ty, Bound), Tri>,
}

/// The prelude error types, which implement `Show` (DOC-SPEC 3). Sums
/// such as `Ordering` get no derived `Show` (decision GN-9).
const SHOWN_PRELUDE: &[&str] = &["Cancelled", "Trap"];

/// The prelude sums, which have no `Show` (DOC-SPEC 4: no derived
/// `Show`).
const NO_SHOW_PRELUDE: &[&str] = &["Ordering", "TrapKind"];

/// The prelude collections, which have no `Show`: `f"{xs}"` on one is
/// E0240, fixed with `string.debug` (DOC-SPEC 6). `Option` and `Result`
/// are sums, which get no derived `Show` (DOC-SPEC 4), and the same fix.
pub(crate) const NO_SHOW_CONTAINERS: &[&str] = &["List", "Map", "Set", "Option", "Result"];

/// Whether `t` is a collection, tuple, `Option`, `Result` or `Seq`, whose
/// text is `string.debug`'s and which can take no `impl Show` of its own.
pub(crate) fn debug_only(t: &Ty) -> bool {
    match t {
        Ty::Tuple(_) => true,
        Ty::Named(Def::Prelude(n), _) => NO_SHOW_CONTAINERS.contains(n) || *n == "Seq",
        _ => false,
    }
}

impl<'a> Env<'a> {
    /// Whether `t` implements bound `b`: its interface, with its type
    /// arguments exactly (decision GN-21). `Unknown` when `t` is not
    /// decided, or not modelled (std and foreign types, prelude
    /// containers' `Show`).
    pub(crate) fn implements(&self, t: &Ty, b: &Bound) -> Tri {
        self.implements_at(t, b, &mut Query::default())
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

    fn implements_at(&self, t: &Ty, b: &Bound, q: &mut Query) -> Tri {
        let key = (t.clone(), b.clone());
        if let Some(r) = q.done.get(&key) {
            return *r;
        }
        if q.open.len() > 16 || q.open.contains(&key) {
            return Tri::Unknown;
        }
        q.open.push(key.clone());
        let r = self.implements_uncached(t, b, q);
        q.open.pop();
        q.done.insert(key, r);
        r
    }

    fn implements_uncached(&self, t: &Ty, b: &Bound, q: &mut Query) -> Tri {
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
            match self.implements_here(&l, b, q) {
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
    fn implements_here(&self, t: &Ty, b: &Bound, q: &mut Query) -> Tri {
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
                return self.by_impl(t, b, q);
            }
            // A union meets a bound when every member does and the
            // interface takes `Self` only as a receiver (decision UN-7).
            Ty::Union(ms) => {
                if !self.union_callable(iface) {
                    return Tri::No;
                }
                let mut acc = Tri::Yes;
                for m in ms {
                    match self.implements_at(m, b, q) {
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
        self.by_impl(t, b, q)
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
    fn by_impl(&self, t: &Ty, b: &Bound, q: &mut Query) -> Tri {
        let mut acc = Tri::No;
        for e in self
            .impls_for(t)
            .filter(|e| e.iface.as_ref() == Some(&b.iface))
        {
            match self.applies_in(e, t, Some(&b.args), q) {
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
        let q = &mut Query::default();
        self.impls_for(t)
            .filter(|e| e.iface.as_ref() == Some(&b.iface))
            .find_map(|e| match self.unmet(e, t, Some(&b.args), q) {
                Some(Some((arg, b, Tri::No))) => Some((arg, b)),
                _ => None,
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
    pub(crate) fn impl_applies(&self, e: &ImplEntry<'_>, t: &Ty) -> Tri {
        self.applies_in(e, t, None, &mut Query::default())
    }

    fn applies_in(&self, e: &ImplEntry<'_>, t: &Ty, args: Option<&[Ty]>, q: &mut Query) -> Tri {
        match self.unmet(e, t, args, q) {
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
        e: &ImplEntry<'_>,
        t: &Ty,
        args: Option<&[Ty]>,
        q: &mut Query,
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
                match self.implements_at(&arg, &b, q) {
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
fn fit_impl(e: &ImplEntry<'_>, t: &Ty) -> Option<Vec<(usize, Ty)>> {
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
fn impl_map<'b>(
    e: &ImplEntry<'_>,
    binds: &'b [(usize, Ty)],
) -> impl Fn(&ParamId) -> Option<Ty> + 'b {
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

/// The interfaces built-in types implement (DOC-SPEC 6 and 13).
fn builtin(t: &Ty, iface: &Def) -> Option<Tri> {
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
            "Show" if NO_SHOW_PRELUDE.contains(n) => yes(false),
            // `List`, `Map` and `Set` have no `Show` (DOC-SPEC 6), nor do
            // the sums `Option` and `Result` (DOC-SPEC 4): their text is
            // `string.debug`'s. Nor does `Seq`, to which the spec gives no
            // `Show` (decision SR-14).
            "Show" if NO_SHOW_CONTAINERS.contains(n) || *n == "Seq" => yes(false),
            "Show" => Some(Tri::Unknown),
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
