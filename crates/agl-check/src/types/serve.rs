//! What a type gives an interface (DOC-SPEC 6): an `impl` line has no body,
//! so each function its interface declares is a method or an associated
//! function of the type itself, one of its std listing, a built-in one, or,
//! for a type parameter, one its bounds declare.

use super::env::{Env, IfaceMember, ImplEntry, PRELUDE_IFACE_METHODS, Sig, fit_params, impl_key};
use super::ty::{Bound, Def, ParamId, Tri, Ty, has_unknown, subst};
use crate::items::{Item, ItemKind};
use std::collections::HashSet;
use std::rc::Rc;

/// What runs for one function of an interface, with the level of the type
/// it is read at: the type itself, or a base of its refinement chain.
#[derive(Clone)]
pub(crate) enum Served {
    /// An item of the package.
    Own(Item, Ty),
    /// A member of the std listing.
    Std(Rc<Sig>, Ty),
    /// The built-in method of this prelude interface.
    Builtin(&'static str, Ty),
    /// The method a type parameter's bound declares.
    Bound(Bound),
    /// An item that has its own report, so its uses add nothing.
    Stray,
}

impl Served {
    /// The package item, when one runs.
    pub(crate) fn item(&self) -> Option<Item> {
        match self {
            Self::Own(it, _) => Some(*it),
            _ => None,
        }
    }
}

impl Env<'_> {
    /// Whether item `it` is a method: a function with a receiver.
    pub(crate) fn takes_self(&self, it: &Item) -> bool {
        it.kind == ItemKind::Fn
            && self
                .ast(it.unit)
                .is_some_and(|ast| crate::relied::takes_self(&ast, it.node))
    }

    /// Whether `name` is written on `t`'s head by a module that may not:
    /// that item has its `type-method-misplaced`, so a use of it is silent.
    pub(crate) fn stray(&self, t: &Ty, name: &str) -> bool {
        impl_key(t)
            .and_then(|k| self.strays.get(&k))
            .is_some_and(|ns| ns.contains(name))
    }

    /// The method `name` of the nearest level of `t`'s refinement chain
    /// that has one (DOC-SPEC 5): at each level the package's own, then the
    /// std listing's, then a built-in one. No interface takes part.
    pub(crate) fn own_method(&self, t: &Ty, name: &str) -> Option<Served> {
        self.levels(t).find_map(|l| self.method_here(&l, name))
    }

    /// [`Env::own_method`] at `t`'s own level only.
    pub(crate) fn method_here(&self, t: &Ty, name: &str) -> Option<Served> {
        if matches!(t, Ty::Param(_)) {
            return None;
        }
        if let Some(it) = self.method(t, name).filter(|it| self.takes_self(it)) {
            return Some(Served::Own(it, t.clone()));
        }
        if self.stray(t, name) {
            return Some(Served::Stray);
        }
        if let Some((_, sig)) = self
            .std_member(t, name)
            .filter(|(_, s)| s.receiver.is_some())
        {
            return Some(Served::Std(Rc::clone(sig), t.clone()));
        }
        PRELUDE_IFACE_METHODS
            .iter()
            .find(|(_, ms)| ms.contains(&name))
            .filter(|(i, _)| self.built_in(t, &Def::Prelude(i)))
            .map(|(i, _)| Served::Builtin(i, t.clone()))
    }

    /// The associated function `name` of `t` itself: a base's is not
    /// reached (DOC-SPEC 12).
    pub(crate) fn function_here(&self, t: &Ty, name: &str) -> Option<Served> {
        if matches!(t, Ty::Param(_)) {
            return None;
        }
        if let Some(it) = self
            .method(t, name)
            .filter(|it| it.kind == ItemKind::Fn && !self.takes_self(it))
        {
            return Some(Served::Own(it, t.clone()));
        }
        if self.stray(t, name) {
            return Some(Served::Stray);
        }
        self.std
            .member(t, name)
            .filter(|s| s.receiver.is_none())
            .map(|s| Served::Std(Rc::clone(s), t.clone()))
    }

    /// Whether `t` has no `member` only because of a mistake that has its
    /// report elsewhere: an `impl` line for a level of `t` that lacks it, or
    /// an item of the name whose owner names nothing.
    pub(crate) fn lacks_reported(&self, t: &Ty, member: &str) -> bool {
        self.levels(t).enumerate().any(|(i, l)| {
            self.mislaid(&l, member)
                || self
                    .impl_ids_for(std::slice::from_ref(&l))
                    .into_iter()
                    .any(|id| {
                        self.impls
                            .get(id)
                            .is_some_and(|e| self.line_lacks(e, id, &l, member, i == 0))
                    })
        })
    }

    /// Whether `impl` line `e`, the `id`th, is for `level` and has a
    /// `type-impl-member-missing` for `member`; an associated function
    /// counts only at the type's `own` level. A blanket line gives no type a
    /// member.
    fn line_lacks(&self, e: &ImplEntry, id: usize, level: &Ty, member: &str, own: bool) -> bool {
        let Some(iface) = &e.iface else { return false };
        !matches!(e.target, Ty::Param(_))
            && e.over_base.is_none()
            && !super::impls::is_misplaced(e)
            && self
                .iface_method(iface, member)
                .is_some_and(|method| method || own)
            && fit_params(&e.target, e.node, level, &mut Vec::new())
            && self.serving(e, level, member).is_none()
            && super::impls::shadowed(self, id).is_none()
    }

    /// Whether the module of package type `t` has an item `name` on an owner
    /// that names nothing: `t` may be the type it was meant for.
    pub(crate) fn mislaid(&self, t: &Ty, name: &str) -> bool {
        let Ty::Named(Def::Pkg { module, .. }, _) = t else {
            return false;
        };
        self.table(*module).is_some_and(|tb| {
            tb.strays
                .iter()
                .any(|(n, it)| n == name && self.owner_head(it.unit, it.owner) == Ty::Unknown)
        })
    }

    /// Whether interface `iface` declares `member` as a method: a function
    /// with a receiver. `None` when it declares no function of the name.
    pub(crate) fn iface_method(&self, iface: &Def, member: &str) -> Option<bool> {
        match self.iface_member(iface, member) {
            IfaceMember::Fn(s) => Some(s.receiver.is_some()),
            _ => None,
        }
    }

    /// The package items that serve `impl` line `e`; none for a blanket
    /// line, which other lines' items serve.
    pub(crate) fn items_of(&self, e: &ImplEntry) -> Vec<Item> {
        let names = e.iface.as_ref().map(|i| self.iface_fn_names(i));
        names
            .into_iter()
            .flatten()
            .filter_map(|m| self.serving(e, &e.target, &m)?.item())
            .collect()
    }

    /// What gives `impl` line `e` its interface's function `member`, on a
    /// type whose level `at` the line's target fits. `None` when nothing
    /// does: the line has its `type-impl-member-missing`.
    pub(crate) fn serving(&self, e: &ImplEntry, at: &Ty, member: &str) -> Option<Served> {
        let iface = e.iface.as_ref()?;
        let method = self.iface_method(iface, member)?;
        let blanket = matches!(e.target, Ty::Param(_));
        self.gives(if blanket { &e.target } else { at }, member, method)
    }

    /// The level of `t`'s chain that `e`'s target fits.
    pub(crate) fn level_of(&self, e: &ImplEntry, t: &Ty) -> Option<Ty> {
        self.levels(t)
            .find(|l| fit_params(&e.target, e.node, l, &mut Vec::new()))
    }

    /// What `iface.member` runs for `t`, through as many blanket `impl`
    /// lines as lead there: never [`Served::Bound`] unless `t` is a type
    /// parameter with that bound.
    pub(crate) fn served(&self, t: &Ty, iface: &Def, member: &str) -> Option<Served> {
        let mut iface = iface.clone();
        let mut seen = HashSet::new();
        // Blanket lines bounded by each other lead nowhere (IL-17).
        while seen.insert(iface.clone()) {
            if let Ty::Param(p) = t
                && let Some(b) = self.bounds(p).into_iter().find(|b| b.iface == iface)
            {
                return Some(Served::Bound(b));
            }
            let Some(e) = self.impl_for(t, &iface) else {
                // Built in: only a prelude or a std interface can be.
                return (!matches!(iface, Def::Pkg { .. }))
                    .then(|| self.own_method(t, member))
                    .flatten();
            };
            match self.serving(e, &self.level_of(e, t)?, member)? {
                Served::Bound(b) => iface = b.iface,
                found => return Some(found),
            }
        }
        None
    }

    /// The function `member` of `t` itself, a method with its base chain's:
    /// for a type parameter, one its bounds declare.
    fn gives(&self, t: &Ty, member: &str, method: bool) -> Option<Served> {
        if let Ty::Param(p) = t {
            return self
                .bounds(p)
                .into_iter()
                .find(|b| self.iface_method(&b.iface, member) == Some(method))
                .map(Served::Bound);
        }
        if method {
            self.own_method(t, member)
        } else {
            self.function_here(t, member)
        }
    }

    /// What each parameter of the owner of `found` stands for at the level
    /// it is read at.
    pub(crate) fn served_binds(&self, found: &Served) -> Vec<(ParamId, Ty)> {
        match found {
            Served::Own(it, level) => self.owner_binds(it, level),
            Served::Std(sig, level) => self.std_binds(sig, level),
            _ => Vec::new(),
        }
    }

    /// The first bound on the owner of `found` that its level does not meet,
    /// and what the parameter stands for there: the member is only for some
    /// arguments of the type.
    pub(crate) fn served_unmet(&self, found: &Served) -> Option<(Ty, Bound)> {
        let binds = self.served_binds(found);
        let map = |q: &ParamId| binds.iter().find(|(k, _)| k == q).map(|(_, t)| t.clone());
        binds.iter().find_map(|(p, arg)| {
            let unmet = |b: &Bound| self.implements(arg, b) == Tri::No;
            let b = (self.bounds(p).into_iter())
                .map(|b| b.subst(&map))
                .find(unmet)?;
            Some((arg.clone(), b))
        })
    }

    /// The signature of `found`, the function `name` of `t`: its owner's
    /// parameters are what `t` gives them. `None` for one with a report of
    /// its own.
    pub(crate) fn served_sig(&self, found: &Served, name: &str, t: &Ty) -> Option<Sig> {
        let sig = match found {
            Served::Own(it, _) => self.item_sig(it),
            Served::Std(sig, _) => Sig::clone(sig),
            Served::Builtin(i, level) => {
                return self.bound_member(&Bound::bare(Def::Prelude(i)), name, level);
            }
            Served::Bound(b) => return self.bound_member(b, name, t),
            Served::Stray => return None,
        };
        let binds = self.served_binds(found);
        let map = |p: &ParamId| binds.iter().find(|(q, _)| q == p).map(|(_, t)| t.clone());
        Some(sig.map(&|t| subst(t, &map, 0)))
    }

    /// The type each parameter of `it`'s owner stands for when it is a
    /// member of `at`, a type its owner's head is the head of.
    pub(crate) fn owner_binds(&self, it: &Item, at: &Ty) -> Vec<(ParamId, Ty)> {
        let mut binds = Vec::new();
        if let Some(own) = self.owner_type(it) {
            fit_params(&own, it.owner, at, &mut binds);
        }
        binds
    }

    /// The type `it` is a member of, with its owner's parameters.
    pub(crate) fn owner_type(&self, it: &Item) -> Option<Ty> {
        self.owner_scope(it.unit, it.owner)?.self_ty
    }

    /// The type parameters `it`'s owner lists.
    pub(crate) fn owner_params(&self, it: &Item) -> Vec<ParamId> {
        match self.owner_type(it) {
            Some(Ty::Named(_, args)) => args
                .into_iter()
                .filter_map(|a| match a {
                    Ty::Param(p) => Some(p),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The type each parameter of the owner of std member `sig` stands for
    /// at `at`: the listing's owners name them in the type's order.
    pub(crate) fn std_binds(&self, sig: &Sig, at: &Ty) -> Vec<(ParamId, Ty)> {
        let args = match at {
            Ty::Named(_, args) => args.as_slice(),
            _ => &[],
        };
        sig.tparams
            .iter()
            .filter(|p| self.std.is_owner_param(p))
            .filter_map(|p| Some((p.clone(), args.get(p.index)?.clone())))
            .collect()
    }

    /// The signature bound `b` gives `member` for a receiver `me`: its own
    /// arguments and `Self` put in.
    pub(crate) fn bound_member(&self, b: &Bound, member: &str, me: &Ty) -> Option<Sig> {
        let IfaceMember::Fn(sig) = self.iface_member(&b.iface, member) else {
            return None;
        };
        // `Self` is last of an interface function's parameters.
        let own = sig.tparams.last()?.clone();
        let map = |p: &ParamId| {
            if *p == own {
                return Some(me.clone());
            }
            (p.owner == own.owner && p.unit == own.unit)
                .then(|| b.args.get(p.index).cloned().unwrap_or(Ty::Unknown))
        };
        Some(sig.map(&|t| subst(t, &map, 0)))
    }
}

impl Sig {
    /// This signature with `f` applied to each of its types.
    pub(crate) fn map(&self, f: &dyn Fn(&Ty) -> Ty) -> Sig {
        let mut out = self.clone();
        for p in &mut out.params {
            p.ty = f(&p.ty);
        }
        out.result = f(&out.result);
        if let Some((_, t)) = &mut out.receiver {
            *t = f(t);
        }
        out
    }

    /// Whether a call through one is a call through the other: the same
    /// receiver, parameters, labels and result. A type that did not resolve
    /// has its own report and equals any.
    pub(crate) fn same(&self, o: &Sig) -> bool {
        let eq = |a: &Ty, b: &Ty| a == b || has_unknown(a, 0) || has_unknown(b, 0);
        self.params.len() == o.params.len()
            && self.receiver.as_ref().map(|(m, _)| *m) == o.receiver.as_ref().map(|(m, _)| *m)
            && self.params.iter().zip(&o.params).all(|(a, b)| {
                a.labeled == b.labeled
                    && a.mode == b.mode
                    && (!a.labeled || a.name == b.name)
                    && eq(&a.ty, &b.ty)
            })
            && eq(&self.result, &o.result)
    }
}

impl Env<'_> {
    /// Whether the compiler gives `t` itself prelude interface `iface`.
    fn built_in(&self, t: &Ty, iface: &Def) -> bool {
        match t {
            Ty::Named(Def::Std(m, n), _) => self.std.implements(m, n, iface) == Some(true),
            _ => super::bounds::builtin(t, iface) == Some(Tri::Yes),
        }
    }
}
