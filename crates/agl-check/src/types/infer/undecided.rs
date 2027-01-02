//! E0210 at a generic call whose type argument nothing decides (DOC-SPEC 6,
//! "Type arguments"; decisions T-9d, T-9e, T-9g): once the file is typed and its
//! literals defaulted, each type argument still free is reported at the
//! call that created it, then becomes `Unknown`.

use super::Walk;
use crate::types::env::Sig;
use crate::types::std_sigs::is_caller;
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
    /// mentions, as `Seq<T>`'s for `Seq.range`: no call can decide them, so
    /// one with a bound is E0210 (decision T-9g).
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
    /// parameters are written at a call, unless they come from the receiver
    /// (decision GN-11); a value takes an annotation instead.
    pub(super) fn sig_site(&mut self, n: u32, name: &str, sig: &Sig, from_receiver: bool) {
        let last = sig.tparams.last().map(|l| (l.unit, l.owner));
        let call = !from_receiver && self.is_callee(n);
        let written = sig
            .tparams
            .iter()
            .filter(|p| call && !is_caller(p) && Some((p.unit, p.owner)) == last)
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
        self.late_callers(&sites);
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
            // An unused parameter with no bound is `()` already; one whose
            // bound is bad has that bound's diagnostic (decision T-9g).
            if site.unused.contains(p) && !self.env.bounds_known(p) {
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
            // No call writes `C`: the argument it is read from has the report.
            if !is_caller(p)
                && !free
                    .iter()
                    .all(|&v| quiet.contains(&self.tab.resolve(&Ty::Var(v))))
            {
                named.push(p);
            }
            open.extend(free);
        }
        let message = (!named.is_empty()).then(|| undecided_message(site, &named));
        if let Some(message) = message {
            self.error("call-type-argument-missing", self.ast.span(n), message);
        }
        for v in open {
            self.tab.bind(v, Ty::Unknown);
        }
    }
}

/// E0210's message for the parameters `named` of `site`: each keeps its own
/// remedy. An unused owner parameter has none a call can give (decision
/// T-9g); a written one is written; any other takes an annotation.
fn undecided_message(site: &Site, named: &[&ParamId]) -> String {
    let all: Vec<String> = named.iter().map(|p| p.name.to_string()).collect();
    let what = match all.as_slice() {
        [one] => format!("type argument `{one}`"),
        _ => format!("type arguments {}", join_names(&all)),
    };
    let callee = &site.name;
    let (unused, rest): (Vec<&ParamId>, Vec<&ParamId>) =
        named.iter().partition(|p| site.unused.contains(p));
    let pronoun = |n: usize| if n == 1 { "it" } else { "them" };
    let names =
        |ps: &[&ParamId]| join_names(&ps.iter().map(|p| p.name.to_string()).collect::<Vec<_>>());
    let rest_remedy = if rest.iter().all(|p| site.written.contains(p)) {
        let it = if unused.is_empty() {
            pronoun(rest.len()).to_string()
        } else {
            names(&rest)
        };
        format!("write {it}, as in `{callee}<…>(…)`")
    } else {
        "give the value a written type, as in an annotated `let`".to_string()
    };
    if unused.is_empty() {
        return format!("cannot infer {what} of `{callee}`: {rest_remedy}");
    }
    let it = pronoun(unused.len());
    if rest.is_empty() {
        return format!(
            "cannot infer {what} of `{callee}`: the signature never mentions {it}, so no call can decide {it} (a path takes no type arguments)"
        );
    }
    format!(
        "cannot infer {what} of `{callee}`: the signature never mentions {}, so no call can decide {it}; {rest_remedy}",
        names(&unused)
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    fn param(owner: u32, index: usize, name: &str) -> ParamId {
        ParamId {
            unit: 0,
            owner,
            index,
            name: name.into(),
        }
    }

    fn site(written: Vec<ParamId>, unused: Vec<ParamId>) -> Site {
        Site {
            name: "Bar.pick".to_string(),
            call: Span::new(0, 0),
            written,
            unused,
        }
    }

    #[test]
    fn unused_beside_an_own_parameter_not_written_takes_an_annotation() {
        let (t, u) = (param(1, 0, "T"), param(2, 0, "U"));
        let message = undecided_message(&site(Vec::new(), vec![t.clone()]), &[&t, &u]);
        assert_eq!(
            message,
            "cannot infer type arguments `T` and `U` of `Bar.pick`: the signature never mentions `T`, so no call can decide it; give the value a written type, as in an annotated `let`"
        );
    }

    #[test]
    fn unused_beside_a_written_own_parameter_names_it() {
        let (t, u) = (param(1, 0, "T"), param(2, 0, "U"));
        let message = undecided_message(&site(vec![u.clone()], vec![t.clone()]), &[&t, &u]);
        assert_eq!(
            message,
            "cannot infer type arguments `T` and `U` of `Bar.pick`: the signature never mentions `T`, so no call can decide it; write `U`, as in `Bar.pick<…>(…)`"
        );
    }
}
