//! Whether a type implements an interface (spec section 6, design 018):
//! through a bound, a built-in implementation, `Data`'s structural rule,
//! or an `impl` whose own bounds hold for the type (conditional
//! implementations, decision MB-5).

use super::env::{Env, ImplEntry, ImplKey, fit};
use super::ty::{Def, ParamId, Prim, Tri, Ty};

/// The prelude error types, which implement `Show` (DOC-SPEC 3). Sums
/// such as `Ordering` get no derived `Show` (decision GN-9).
const SHOWN_PRELUDE: &[&str] = &["Cancelled", "Trap"];

impl<'a> Env<'a> {
    /// Whether `t` implements `iface`. `Unknown` when `t` is not decided,
    /// or not modelled (std and foreign types, prelude containers' `Show`).
    pub(crate) fn implements(&self, t: &Ty, iface: &Def) -> Tri {
        self.implements_at(t, iface, 0)
    }

    fn implements_at(&self, t: &Ty, iface: &Def, depth: usize) -> Tri {
        if depth > 16 {
            return Tri::Unknown;
        }
        if *iface == Def::Prelude("Data") {
            return self.is_data(t);
        }
        match t {
            Ty::Unknown | Ty::Var(_) | Ty::Never => return Tri::Unknown,
            Ty::Param(p) => {
                if self.bounds(p).contains(iface) {
                    return Tri::Yes;
                }
                return self.by_impl(t, iface, depth);
            }
            Ty::Union(ms) => {
                let mut acc = Tri::Yes;
                for m in ms {
                    match self.implements_at(m, iface, depth + 1) {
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
        match self.by_impl(t, iface, depth) {
            Tri::No => match self.refinement_base(t) {
                Some(b) if b != *t => self.implements_at(&b, iface, depth + 1),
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
    fn by_impl(&self, t: &Ty, iface: &Def, depth: usize) -> Tri {
        let mut acc = Tri::No;
        for e in self
            .impls
            .iter()
            .filter(|e| e.iface.as_ref() == Some(iface))
        {
            match self.impl_applies(e, t, depth) {
                Tri::Yes => return Tri::Yes,
                Tri::Unknown => acc = Tri::Unknown,
                Tri::No => {}
            }
        }
        acc
    }

    /// Whether impl `e` applies to `t`: its target fits, and each of its
    /// parameters' bounds holds for what that parameter stands for.
    pub(crate) fn impl_applies(&self, e: &ImplEntry<'_>, t: &Ty, depth: usize) -> Tri {
        match self.unmet(e, t, depth) {
            None => Tri::No,
            Some(None) => Tri::Yes,
            Some(Some((_, _, Tri::Unknown))) => Tri::Unknown,
            Some(Some(_)) => Tri::No,
        }
    }

    /// `None` when `e`'s target does not fit `t`; else the first bound of
    /// `e`'s parameters that does not hold (the argument, the bound, and
    /// `No` or `Unknown`), or `None` inside when all hold.
    pub(crate) fn unmet(
        &self,
        e: &ImplEntry<'_>,
        t: &Ty,
        depth: usize,
    ) -> Option<Option<(Ty, Def, Tri)>> {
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
                match self.implements_at(&arg, &b, depth + 1) {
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
            // Prelude containers' `Show` is not modelled.
            "Show" => Some(Tri::Unknown),
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        Ty::Tuple(_) | Ty::Fn(..) => match *i {
            "Ord" | "Add" | "Sub" | "Mul" => yes(false),
            _ => None,
        },
        _ => None,
    }
}
