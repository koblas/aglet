//! E0210 at a generic call whose type argument nothing decides (DOC-SPEC 6,
//! "Type arguments"; decisions T-9d, T-9e): once the file is typed and its
//! literals defaulted, each type argument still free is reported at the
//! call that created it, then becomes `Unknown`.

use super::Walk;
use crate::types::env::Sig;
use crate::types::ty::{ParamId, Ty, any_sub, join_names};
use agl_syntax::Span;
use std::collections::HashSet;

/// How E0210 names a generic call site.
pub(super) struct Site {
    /// How a message names the callee.
    name: String,
    /// The whole call when the site is its callee, else the site itself:
    /// a call inside another's arguments or receiver ends first.
    call: Span,
    /// The type parameters a written type-argument list at the site gives.
    written: Vec<ParamId>,
    /// The owner's type parameters a static call's signature never
    /// mentions, as `Seq<T>`'s for `Seq.range`: nothing could decide them.
    unused: Vec<ParamId>,
}

impl Walk<'_, '_> {
    /// Records generic call site `n`, named `name`, whose written list
    /// gives `written`, for [`Walk::undecided_calls`].
    pub(super) fn targ_site(
        &mut self,
        n: u32,
        name: &str,
        written: Vec<ParamId>,
        unused: Vec<ParamId>,
    ) {
        let call = match self.frames.last() {
            Some(f) if self.is_callee(n) => self.ast.span(f.node),
            _ => self.ast.span(n),
        };
        self.targ_sites.insert(
            n,
            Site {
                name: name.to_string(),
                call,
                written,
                unused,
            },
        );
    }

    /// [`Walk::targ_site`] for a use of signature `sig`: its own type
    /// parameters are written, unless they come from the receiver
    /// (decision GN-11).
    pub(super) fn sig_site(&mut self, n: u32, name: &str, sig: &Sig, from_receiver: bool) {
        let last = sig.tparams.last().map(|l| (l.unit, l.owner));
        let written = sig
            .tparams
            .iter()
            .filter(|p| !from_receiver && Some((p.unit, p.owner)) == last)
            .cloned()
            .collect();
        self.targ_site(n, name, written, unmentioned(sig, last));
    }

    /// Marks the owner's type parameters that static call `n` of `sig`
    /// never mentions as unused: those not owned by `own`, the function's
    /// declaration; when `own` is unknown (a std function), those before
    /// the last of two owners, or every one when there is one owner
    /// (`Seq.range`'s `T`).
    pub(super) fn static_site(&mut self, n: u32, sig: &Sig, own: Option<(usize, u32)>) {
        let own = own.or_else(|| {
            let first = sig.tparams.first().map(|f| (f.unit, f.owner));
            let last = sig.tparams.last().map(|l| (l.unit, l.owner));
            (first != last).then_some(last).flatten()
        });
        if let Some(site) = self.targ_sites.get_mut(&n) {
            site.unused = unmentioned(sig, own);
        }
    }

    /// E0210 at each call whose type argument is still free (decision
    /// T-9d). Pass 1 reports at the site whose argument is the bare
    /// variable, innermost call first, so the call that created it
    /// reports; pass 2 at any site still holding a free variable inside a
    /// structure. Each site names its non-quiet free parameters once, then
    /// binds their variables to `Unknown`, so sites sharing a variable
    /// report once.
    pub(super) fn undecided_calls(&mut self) {
        self.unused_placeholders();
        let mut sites: Vec<(Span, u32)> = self
            .facts
            .targs
            .keys()
            .filter_map(|n| self.targ_sites.get(n).map(|s| (s.call, *n)))
            .collect();
        // A call inside another's arguments or receiver ends first.
        sites.sort_by_key(|(s, n)| (s.end, std::cmp::Reverse(s.start), *n));
        // The quiet roots, resolved once: binding a reported variable to
        // `Unknown` never makes a quiet root free again.
        let quiet: HashSet<Ty> = self
            .quiet_vars
            .iter()
            .chain(&self.err_fed)
            .map(|&q| self.tab.resolve(&Ty::Var(q)))
            .collect();
        for bare in [true, false] {
            for &(_, n) in &sites {
                self.undecided_site(n, bare, &quiet);
            }
        }
    }

    /// Binds the free variables of each static call's unused owner
    /// parameter that has no bound to `()`: nothing needs to decide it, so
    /// a placeholder fills it (DOC-SPEC 6; decision T-9f). One with a
    /// bound, or whose bounds are unknown (a bad bound), is left free.
    fn unused_placeholders(&mut self) {
        for (n, targs) in &self.facts.targs {
            let Some(site) = self.targ_sites.get(n) else {
                continue;
            };
            for (p, t) in targs.iter().filter(|(p, _)| site.unused.contains(p)) {
                if self.env.bounds_known(p) && self.env.bounds(p).is_empty() {
                    let mut open = Vec::new();
                    self.tab.free_vars(t, &mut open);
                    for v in open {
                        self.tab.bind(v, Ty::Unit);
                    }
                }
            }
        }
    }

    /// Reports and binds the free type arguments of site `n`: only those
    /// that are a bare variable when `bare`. A parameter is quiet when an
    /// earlier diagnostic is its root cause, or an argument with an error
    /// fed it (DI-5b); an error elsewhere in the call keeps its E0210.
    fn undecided_site(&mut self, n: u32, bare: bool, quiet: &HashSet<Ty>) {
        let (Some(targs), Some(site)) = (self.facts.targs.get(&n), self.targ_sites.get(&n)) else {
            return;
        };
        let mut named: Vec<&ParamId> = Vec::new();
        let mut open = Vec::new();
        for (p, t) in targs {
            if site.unused.contains(p) {
                continue;
            }
            let mut free = Vec::new();
            if bare {
                if let Ty::Var(v) = self.tab.walk(t) {
                    free.push(*v);
                }
            } else {
                self.tab.free_vars(t, &mut free);
            }
            if free.is_empty() {
                continue;
            }
            if !free
                .iter()
                .all(|&v| quiet.contains(&self.tab.resolve(&Ty::Var(v))))
            {
                named.push(p);
            }
            open.extend(free);
        }
        let message = named.first().map(|first| {
            let names: Vec<String> = named.iter().map(|p| p.name.to_string()).collect();
            let what = if names.len() == 1 {
                format!("type argument `{}`", first.name)
            } else {
                format!("type arguments {}", join_names(&names))
            };
            let callee = &site.name;
            if named.iter().all(|p| site.written.contains(p)) {
                let it = if names.len() == 1 { "it" } else { "them" };
                format!("cannot infer {what} of `{callee}`: write {it}, as in `{callee}<…>(…)`")
            } else {
                format!(
                    "cannot infer {what} of `{callee}`: give the value a written type, as in an annotated `let`"
                )
            }
        });
        if let Some(message) = message {
            self.error("E0210", self.ast.span(n), message);
        }
        for v in open {
            self.tab.bind(v, Ty::Unknown);
        }
    }
}

/// The type parameters of `sig` not owned by `own` that its parameters,
/// result and receiver never mention.
fn unmentioned(sig: &Sig, own: Option<(usize, u32)>) -> Vec<ParamId> {
    let tys: Vec<&Ty> = (sig.params.iter().map(|p| &p.ty))
        .chain([&sig.result])
        .chain(sig.receiver.as_ref().map(|(_, t)| t))
        .collect();
    sig.tparams
        .iter()
        .filter(|p| Some((p.unit, p.owner)) != own)
        .filter(|p| {
            !tys.iter()
                .any(|t| any_sub(t, 0, &|x, _| matches!(x, Ty::Param(q) if q == *p)))
        })
        .cloned()
        .collect()
}
