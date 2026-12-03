//! Whether a type implements an interface (spec section 6, design 018):
//! through a bound, a built-in implementation, `Data`'s structural rule,
//! or an `impl` whose own bounds hold for the type (conditional
//! implementations, decision MB-5).

use super::env::{Env, ImplEntry, ImplKey, fit};
use super::ty::{Def, ParamId, Prim, Tri, Ty};
use std::collections::HashMap;

/// One `implements` query: the pairs being decided, so a cycle of blanket
/// impls bounded by each other ends (`Unknown`), and the pairs decided,
/// so a diamond of bounds is walked once.
#[derive(Default)]
pub(crate) struct Query {
    open: Vec<(Ty, Def)>,
    done: HashMap<(Ty, Def), Tri>,
}

/// The prelude error types, which implement `Show` (DOC-SPEC 3). Sums
/// such as `Ordering` get no derived `Show` (decision GN-9).
const SHOWN_PRELUDE: &[&str] = &["Cancelled", "Trap"];

/// The prelude sums, which have no `Show` (DOC-SPEC 4: no derived
/// `Show`).
const NO_SHOW_PRELUDE: &[&str] = &["Ordering", "TrapKind"];

impl<'a> Env<'a> {
    /// Whether `t` implements `iface`. `Unknown` when `t` is not decided,
    /// or not modelled (std and foreign types, prelude containers' `Show`).
    pub(crate) fn implements(&self, t: &Ty, iface: &Def) -> Tri {
        self.implements_at(t, iface, &mut Query::default())
    }

    fn implements_at(&self, t: &Ty, iface: &Def, q: &mut Query) -> Tri {
        let key = (t.clone(), iface.clone());
        if let Some(r) = q.done.get(&key) {
            return *r;
        }
        if q.open.len() > 16 || q.open.contains(&key) {
            return Tri::Unknown;
        }
        q.open.push(key.clone());
        let r = self.implements_uncached(t, iface, q);
        q.open.pop();
        q.done.insert(key, r);
        r
    }

    fn implements_uncached(&self, t: &Ty, iface: &Def, q: &mut Query) -> Tri {
        if *iface == Def::Prelude("Data") {
            return self.is_data(t);
        }
        match t {
            Ty::Unknown | Ty::Var(_) | Ty::Never => return Tri::Unknown,
            Ty::Param(p) => {
                if self.bounds(p).contains(iface) {
                    return Tri::Yes;
                }
                return self.by_impl(t, iface, q);
            }
            // A union meets a bound when every member does and the
            // interface takes `Self` only as a receiver (decision UN-7).
            Ty::Union(ms) => {
                if !self.union_callable(iface) {
                    return Tri::No;
                }
                let mut acc = Tri::Yes;
                for m in ms {
                    match self.implements_at(m, iface, q) {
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
        match self.by_impl(t, iface, q) {
            Tri::No => match self.refinement_base(t) {
                Some(b) if b != *t => self.implements_at(&b, iface, q),
                _ => match t {
                    Ty::Named(Def::Std(..), _) => Tri::Unknown,
                    _ => Tri::No,
                },
            },
            r => r,
        }
    }

    /// An `impl iface for …` of the package that fits `t`, its own bounds
    /// judged against what its parameters stand for.
    fn by_impl(&self, t: &Ty, iface: &Def, q: &mut Query) -> Tri {
        let mut acc = Tri::No;
        for e in self
            .impls
            .iter()
            .filter(|e| e.iface.as_ref() == Some(iface))
        {
            match self.applies_in(e, t, q) {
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
    /// and through `Option`. Not collections, functions or tuples. Std
    /// types are not modelled (STD-1), so they answer `Unknown`.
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
            Ty::Unknown | Ty::Var(_) | Ty::Param(_) | Ty::Named(Def::Std(..), _) => {
                return Tri::Unknown;
            }
            Ty::Union(ms) => ms.clone(),
            Ty::Named(Def::Prelude("Option"), args) => args.clone(),
            Ty::Named(Def::Pkg { .. }, _) => match (self.fields(e), self.payloads(e)) {
                (Some(fs), _) => fs.into_iter().map(|(_, t)| t).collect(),
                (None, Some(ps)) => ps,
                (None, None) => Vec::new(),
            },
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
            Def::Std(..) => return true,
        };
        names.iter().all(|m| match self.iface_member(iface, m) {
            super::env::IfaceMember::Fn(sig) => super::infer::self_only_receiver(&sig),
            _ => true,
        })
    }

    /// For `t` that does not implement `iface`: the argument and bound of
    /// an `impl iface` that fits `t` but whose bound fails, as in
    /// "`Pair<Point>` implements `Show` only where `Point: Show`".
    pub(crate) fn blocked_by(&self, t: &Ty, iface: &Def) -> Option<(Ty, Def)> {
        let q = &mut Query::default();
        self.impls
            .iter()
            .filter(|e| e.iface.as_ref() == Some(iface))
            .find_map(|e| match self.unmet(e, t, q) {
                Some(Some((arg, b, Tri::No))) => Some((arg, b)),
                _ => None,
            })
    }

    /// Whether impl `e` applies to `t`: its target fits, and each of its
    /// parameters' bounds holds for what that parameter stands for.
    pub(crate) fn impl_applies(&self, e: &ImplEntry<'_>, t: &Ty) -> Tri {
        self.applies_in(e, t, &mut Query::default())
    }

    fn applies_in(&self, e: &ImplEntry<'_>, t: &Ty, q: &mut Query) -> Tri {
        match self.unmet(e, t, q) {
            None => Tri::No,
            Some(None) => Tri::Yes,
            Some(Some((_, _, Tri::Unknown))) => Tri::Unknown,
            Some(Some(_)) => Tri::No,
        }
    }

    /// `None` when `e`'s target does not fit `t`; else the first bound of
    /// `e`'s parameters that does not hold (the argument, the bound, and
    /// `No` or `Unknown`), or `None` inside when all hold.
    fn unmet(&self, e: &ImplEntry<'_>, t: &Ty, q: &mut Query) -> Option<Option<(Ty, Def, Tri)>> {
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
        if !key_ok || !fit(&e.target, e.node, t, 0, &mut binds) {
            return None;
        }
        let names = self
            .ast(e.unit)
            .map(|a| Env::tparam_names(&a, e.node))
            .unwrap_or_default();
        let mut unknown = None;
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
        Ty::Named(Def::Prelude(n), _) => match *i {
            "Show" if SHOWN_PRELUDE.contains(n) => yes(true),
            "Show" if NO_SHOW_PRELUDE.contains(n) => yes(false),
            // Prelude containers' `Show` is not modelled.
            "Show" => Some(Tri::Unknown),
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        // Tuples' `Show` is not modelled (decision GN-9).
        Ty::Tuple(_) => match *i {
            "Show" => Some(Tri::Unknown),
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
