//! The reach sites only `agl api` reads (designs 026 and 069): implicit
//! dispatch narrowed to the impls a site can run, and the functions that
//! may abandon a foreign resource. Each is recorded only when the run is
//! for `agl api`; the sites `agl check` needs too (`Item`, `Method`,
//! `Taken`, `ValueCall`) are recorded in `infer.rs` whatever the run.
//!
//! An operator, an `f` literal placeholder or a std method may call a
//! package impl of one prelude interface on the value it is given; a call
//! with type parameters may call, through each bound, that interface's impl
//! for the type argument. The site is resolved once the file's types are
//! settled: a package type reaches its own impl of the interface, and the
//! walk enters type arguments, tuples and unions, since a `List<Money>`'s
//! `sort` runs `Money.cmp`. Fields are not entered: no `Show` or `Ord` is
//! derived for a record. A `Map`'s key and a `Set`'s element are ordered
//! by their `Ord` whatever the method. A type parameter or an undecided
//! type may be any type with the bound, so it reaches every package impl
//! of the interface (one hub node per interface), and may be a
//! dependency's type; so may a `stream.Boxed`, which hides a source or a
//! sink. A callee with no signature may call any interface a package type
//! implements.
//!
//! A foreign resource is abandoned by its C symbol (spec section 8) at the
//! end of its scope, on `?`, on a trap and on cancellation (section 10), so
//! a function that owns one may run foreign code. It owns one when a `take`
//! parameter or receiver holds one, or a call it makes returns one. A type
//! parameter, an undecided type or a `stream.Boxed` may be one.

use super::{Reach, Walk};
use crate::types::ty::Mode;
use crate::types::{Def, ParamId, Tri, Ty};
use agl_syntax::{Keyword, Span, SyntaxKind};
use std::collections::HashSet;

/// A type walk stops this deep: a generic type that grows its own
/// arguments ends.
const DEPTH: usize = 32;

/// One site, resolved after the file.
pub(super) enum Site {
    /// Interfaces `ifaces` may be called on a value of the type; `None`
    /// is every interface a package type implements.
    Dispatch(Option<Vec<Def>>, Ty),
    /// Type parameter `param` of a call was given the type: each of its
    /// bounds may be called on it.
    Bound(ParamId, Ty),
}

impl Walk<'_, '_> {
    /// Records, at `span`, that prelude interfaces `ifaces` may be called on
    /// a value of type `t`.
    pub(super) fn dispatch_site(&mut self, span: Span, ifaces: &[&'static str], t: &Ty) {
        if !self.env.api {
            return;
        }
        let ifaces = ifaces.iter().map(|i| Def::Prelude(i)).collect();
        self.api_sites
            .push((span, Site::Dispatch(Some(ifaces), t.clone())));
    }

    /// Records, at `span`, that code with no signature is given a value of
    /// type `t`: it may call any interface a package type implements.
    pub(super) fn open_site(&mut self, span: Span, t: &Ty) {
        if self.env.api {
            self.api_sites.push((span, Site::Dispatch(None, t.clone())));
        }
    }

    /// Records, at `span`, the type arguments of a call for their bounds.
    pub(super) fn bound_sites(&mut self, span: Span, vars: &[(ParamId, Ty)]) {
        if !self.env.api {
            return;
        }
        for (p, v) in vars {
            self.api_sites
                .push((span, Site::Bound(p.clone(), v.clone())));
        }
    }

    /// A std or prelude method `member` called on a value of type `t`:
    /// a prelude interface's method dispatches on the receiver; any other
    /// calls package code only through its bounds, recorded with them, and
    /// through what the receiver's type orders or hides (a `Map`'s key, a
    /// `stream.Boxed`), which the walk finds.
    pub(super) fn method_site(&mut self, span: Span, member: &str, t: &Ty) {
        if !self.env.api {
            return;
        }
        let iface = crate::types::env::PRELUDE_IFACE_METHODS
            .iter()
            .find(|(_, ms)| ms.contains(&member))
            .map(|(i, _)| *i);
        match iface {
            Some(i) => self.dispatch_site(span, &[i], t),
            None => self.dispatch_site(span, &[], t),
        }
    }

    /// Records a reach at `span`. Every push goes through here: one that
    /// only `agl api` reads is dropped on any other run (design 069).
    pub(super) fn push_reach(&mut self, span: Span, r: Reach) {
        if self.env.api || !r.api_only() {
            self.reach.push((span, r));
        }
    }

    /// Resolves the sites against the settled types, and records the
    /// foreign resources the file's functions own.
    pub(super) fn settle_api_reach(&mut self) {
        if !self.env.api {
            return;
        }
        let mut every: Vec<Def> = Vec::new();
        for i in self.env.live_impls().filter_map(|e| e.iface.clone()) {
            if !every.contains(&i) {
                every.push(i);
            }
        }
        for (span, site) in std::mem::take(&mut self.api_sites) {
            let (ifaces, t) = match site {
                Site::Dispatch(Some(ifaces), t) => (ifaces, t),
                Site::Dispatch(None, t) => (every.clone(), t),
                Site::Bound(p, t) => {
                    let ifaces: Vec<Def> =
                        self.env.bounds(&p).into_iter().map(|b| b.iface).collect();
                    (ifaces, t)
                }
            };
            let t = self.tab.settle(&t);
            self.dispatch(span, &ifaces, &every, &t);
        }
        self.owned_foreign();
    }

    /// The reach of calling `ifaces` on a value of type `t`.
    /// `every` is each interface a package impl implements.
    fn dispatch(&mut self, span: Span, ifaces: &[Def], every: &[Def], t: &Ty) {
        let ord = [Def::Prelude("Ord")];
        let hidden = [Def::Std("stream", "Source"), Def::Std("stream", "Sink")];
        // Each type with whether only its `Ord` is called (a key).
        let mut stack = vec![(t.clone(), 0usize, false)];
        let mut seen: HashSet<(Ty, bool)> = HashSet::new();
        let mut hubs: Vec<Def> = Vec::new();
        let mut open = false;
        while let Some((t, depth, key)) = stack.pop() {
            let here: &[Def] = if key { &ord } else { ifaces };
            // Past the cap what the type holds is not known (a key below
            // it would be ordered): every interface, as for a callee with
            // no signature.
            if depth > DEPTH {
                open = true;
                hubs.extend(every.iter().cloned());
                continue;
            }
            if !seen.insert((t.clone(), key)) {
                continue;
            }
            match &t {
                Ty::Param(_) | Ty::Unknown | Ty::Var(_) => {
                    open = true;
                    hubs.extend(here.iter().cloned());
                }
                Ty::Named(Def::Std("stream", "Boxed"), _) => {
                    open = true;
                    hubs.extend(hidden.iter().cloned());
                }
                Ty::Named(d, args) => {
                    for i in here {
                        for m in self.env.iface_fn_names(i) {
                            let found = self.env.served(&t, i, &m);
                            if let Some(it) = found.and_then(|s| s.item()) {
                                self.push_reach(span, Reach::Dispatch(it));
                            }
                        }
                    }
                    // A map orders its keys, a set and a `Heap` their items.
                    if matches!(
                        d,
                        Def::Prelude("Map" | "Set")
                            | Def::Std("collections", "Heap" | "SortedMap" | "SortedSet")
                    ) && let Some(k) = args.first()
                    {
                        stack.push((k.clone(), depth + 1, true));
                    }
                    stack.extend(args.iter().map(|a| (a.clone(), depth + 1, key)));
                }
                Ty::Tuple(ts) | Ty::Union(ts) => {
                    stack.extend(ts.iter().map(|a| (a.clone(), depth + 1, key)));
                }
                _ => {}
            }
        }
        let mut done: Vec<Def> = Vec::new();
        for i in hubs {
            if !done.contains(&i) {
                self.push_reach(span, Reach::Hub(i.clone()));
                done.push(i);
            }
        }
        if open {
            self.push_reach(span, Reach::Open);
        }
    }

    /// A `Foreign` reach for each `take` parameter or receiver, and each
    /// call, whose type holds a foreign resource.
    fn owned_foreign(&mut self) {
        let ast = self.ast;
        let mut owned: Vec<(Span, Ty)> = Vec::new();
        for (&f, (receiver, _)) in &self.lin.fns {
            if let Some((Mode::Take, t)) = receiver {
                owned.push((ast.span(f), t.clone()));
            }
        }
        for ev in ast.tree().preorder() {
            let agl_syntax::WalkEvent::Enter(n) = ev else {
                continue;
            };
            if !matches!(
                ast.kind(n),
                Some(SyntaxKind::ParamList | SyntaxKind::LamParamList)
            ) {
                continue;
            }
            for p in ast.nodes(n) {
                if !ast.has_keyword(p, Keyword::Take) {
                    continue;
                }
                let t = self.res.binds.get(&p).and_then(|id| self.bindings.get(id));
                if let Some(t) = t {
                    owned.push((ast.span(p), t.clone()));
                }
            }
        }
        for (n, t) in &self.node_tys {
            if ast.kind(*n) == Some(SyntaxKind::CallExpr) {
                owned.push((ast.span(*n), t.clone()));
            }
        }
        // One answer per type: most calls return a few types.
        let mut memo: std::collections::HashMap<Ty, Tri> = std::collections::HashMap::new();
        for (span, t) in owned {
            let t = self.tab.settle(&t);
            let held = match memo.get(&t) {
                Some(r) => *r,
                None => {
                    let r = self.holds_foreign(&t, 0, &mut HashSet::new());
                    memo.insert(t, r);
                    r
                }
            };
            match held {
                Tri::Yes => self.push_reach(span, Reach::Foreign),
                Tri::Unknown => self.push_reach(span, Reach::MaybeForeign),
                Tri::No => {}
            }
        }
    }

    /// Whether a value of `t` is, or holds, a foreign resource: through
    /// type arguments (a std resource's included, spec section 10 rule
    /// 6), tuples, a package type's fields and variants, and a
    /// refinement's base; not through a function type. A type parameter,
    /// an undecided type or a `stream.Boxed` may be one.
    fn holds_foreign(&self, t: &Ty, depth: usize, seen: &mut HashSet<Ty>) -> Tri {
        if depth > DEPTH {
            return Tri::Unknown;
        }
        let any = |ts: &[Ty], seen: &mut HashSet<Ty>| {
            let mut acc = Tri::No;
            for x in ts {
                match self.holds_foreign(x, depth + 1, seen) {
                    Tri::Yes => return Tri::Yes,
                    Tri::Unknown => acc = Tri::Unknown,
                    Tri::No => {}
                }
            }
            acc
        };
        match t {
            Ty::Param(_) | Ty::Unknown | Ty::Var(_) => Tri::Unknown,
            Ty::Named(Def::Std("stream", "Boxed"), _) => Tri::Unknown,
            Ty::Named(Def::Pkg { .. }, args) => {
                if self.env.foreign(t) {
                    return Tri::Yes;
                }
                if !seen.insert(t.clone()) {
                    return Tri::No;
                }
                let mut inner: Vec<Ty> = args.clone();
                if let Some(b) = self.env.refinement_base(t)
                    && b != *t
                {
                    inner.push(b);
                }
                inner.extend(self.env.fields(t).into_iter().flatten().map(|(_, f)| f));
                inner.extend(self.env.payloads(t).into_iter().flatten());
                any(&inner, seen)
            }
            Ty::Named(_, args) | Ty::Tuple(args) | Ty::Union(args) => any(args, seen),
            _ => Tri::No,
        }
    }
}
