//! Making a value of an interface's type, `Handler(x)` (spec section 6;
//! decisions IF-1 to IF-4 and IF-7 to IF-9): the record with one lambda
//! for each function of `Handler`, which captures `x` and calls its
//! method. A call through such a value is typed as a call through a bound
//! ([`Walk::bound_call`]).

use super::{Callee, Origin, Reach, Walk};
use crate::items::ItemKind;
use crate::types::env::Param;
use crate::types::ty::{Bound, Def, Mode, ParamId, Tri, Ty};
use crate::types::{Served, Unusable};
use agl_syntax::{Diagnostic, Span, SyntaxKind};

/// A call that makes a value of an interface's type.
pub(super) struct Make {
    /// The node that names the interface, the key of its fact
    /// ([`super::Facts::iface_makes`]).
    callee: u32,
    call: u32,
}

impl Walk<'_, '_> {
    /// The interface that the upper-case name `name` of module `m` is.
    pub(super) fn iface_named(&self, m: usize, name: &str) -> Option<Def> {
        let it = self.env.table(m)?.types.get(name)?;
        let visible = m == self.module || it.public;
        (it.kind == ItemKind::Interface && visible).then(|| Def::Pkg {
            module: m,
            name: name.into(),
        })
    }

    /// The type of interface `d` named at `n` where a value goes: the
    /// callee of a call that makes a value of it.
    pub(super) fn iface_ctor(&mut self, n: u32, d: Def) -> Ty {
        // `Area` of `Area.area(x)` names the interface.
        if self.is_member_base(n) {
            return Ty::Unknown;
        }
        let name = self.env.def_name(self.unit, &d);
        if let Err(why) = self.env.iface_value(&d) {
            self.unusable_iface(n, &name, &why);
            return Ty::Unknown;
        }
        let Some(call) = self
            .frames
            .last()
            .map(|f| f.node)
            .filter(|_| self.is_callee(n))
        else {
            self.iface_not_value(n, &name);
            return Ty::Unknown;
        };
        let args: Vec<Ty> = (0..self.env.iface_arity(&d))
            .map(|_| self.tab.fresh(Origin::Param))
            .collect();
        let of = self.tab.fresh(Origin::Param);
        let made = Ty::Named(d, args.clone());
        self.facts.iface_makes.insert(n, (made.clone(), of.clone()));
        self.iface_calls.push(Make { callee: n, call });
        // Its argument is given away, as a constructor's is.
        self.lin.ctor_callees.insert(n);
        self.callees.insert(
            n,
            Callee {
                name,
                params: vec![Param {
                    node: 0,
                    name: "value".to_string(),
                    labeled: false,
                    mode: Mode::Read,
                    ty: of.clone(),
                }],
                result: made.clone(),
                targs: vec![of.clone()],
                written: Some(args),
                decl: Vec::new(),
            },
        );
        Ty::Fn(vec![(Mode::Read, of)], Box::new(made))
    }

    fn unusable_iface(&mut self, n: u32, name: &str, why: &Unusable) {
        self.error(
            "type-interface-value-forbidden",
            self.ast.span(n),
            crate::types::unusable(name, why),
        );
    }

    /// An interface named as a function value (decision IF-9).
    fn iface_not_value(&mut self, n: u32, name: &str) {
        self.error(
            "name-constructor-value-forbidden",
            self.ast.span(n),
            format!(
                "`{name}` makes a value only where it is called, as nothing else says which type goes in: write a lambda, such as `fn(x) {{ {name}(x) }}`"
            ),
        );
    }

    /// Decides the interface arguments of the value that callee `n` makes,
    /// from how its argument's type implements the interface (decision
    /// IF-8). Nothing when that type is not known yet, or does not agree
    /// with what the call is expected to be.
    pub(super) fn iface_args(&mut self, n: u32) {
        let Some((made, of)) = self.facts.iface_makes.get(&n).cloned() else {
            return;
        };
        let Ty::Named(iface, args) = &made else {
            return;
        };
        if args.is_empty() {
            return;
        }
        let of = self.made_from(&of);
        let have = match &of {
            Ty::Union(ms) => {
                let mut all = ms.iter().map(|m| self.implemented_at(m, iface));
                let first = all.next().flatten();
                first.filter(|f| all.all(|b| b.as_ref() == Some(f)))
            }
            t => self.implemented_at(t, iface),
        };
        let mut open = Vec::new();
        self.tab.free_vars(&of, &mut open);
        match have {
            Some(b) => {
                self.try_unify(&Ty::Named(iface.clone(), b.args), &made);
            }
            // [`Self::check_iface_makes`] has a report: what it leaves
            // open gets no E0210.
            None if open.is_empty() => self.tab.free_vars(&made, &mut self.quiet_vars),
            None => {}
        }
    }

    /// What a mismatch at `span` adds when interface type `expected` could
    /// be made from the value found, of type `found` (decision IF-2):
    /// nothing for a value that one cannot hold (decision IF-4).
    pub(super) fn iface_hint(&self, span: Span, expected: &Ty, found: &Ty) -> String {
        /// The longest value the message repeats, in bytes.
        const SHOWN: u32 = 40;
        let (made, of) = (self.tab.resolve(expected), self.made_from(found));
        let Ty::Named(iface, args) = &made else {
            return String::new();
        };
        let b = Bound {
            iface: iface.clone(),
            args: args.clone(),
        };
        if !self.env.is_iface_type(&made) || self.env.implements_in(&of, &b, self.unit) != Tri::Yes
        {
            return String::new();
        }
        let name = self.env.def_name(self.unit, iface);
        if self.iface_holds(&of, &name, span).is_some() {
            return String::new();
        }
        let value = match span.end - span.start <= SHOWN {
            true => self.ast.one_line(span),
            false => "…".to_string(),
        };
        format!(": write `{name}({value})`")
    }

    /// The type `of` stands for, a literal as the number type it settles to.
    fn made_from(&self, of: &Ty) -> Ty {
        match self.tab.shallow(of) {
            Ty::Var(v) => match self.tab.literal_default(v) {
                Some(t) => t,
                None => Ty::Var(v),
            },
            _ => self.tab.resolve(of),
        }
    }

    /// How `t`, or the nearest level of its refinement chain that does,
    /// implements `iface`.
    fn implemented_at(&self, t: &Ty, iface: &Def) -> Option<Bound> {
        (self.env.levels(t)).find_map(|l| self.env.implemented_as(&l, iface))
    }

    /// Judges what each value of an interface's type is made from, once the
    /// file is typed: it must implement the interface, and be what a
    /// closure may capture (decision IF-4).
    pub(super) fn check_iface_makes(&mut self) {
        for at in 0..self.iface_calls.len() {
            let Some(&Make { callee, call }) = self.iface_calls.get(at) else {
                break;
            };
            self.iface_args(callee);
            let Some((made, of)) = self.facts.iface_makes.get(&callee).cloned() else {
                continue;
            };
            let Some(t) = self.settled_use(&of) else {
                continue;
            };
            let (Some(span), Ty::Named(iface, _)) = (self.made_arg(call), &made) else {
                continue;
            };
            let name = self.env.def_name(self.unit, iface);
            let held = self.iface_holds(&t, &name, span);
            if held.is_some() {
                self.lin.refused_makes.insert(call);
            }
            if let Some(d) = held.or_else(|| self.iface_made_wrong(&made, &t, span)) {
                self.out.push(d);
                self.tab.free_vars(&made, &mut self.quiet_vars);
            }
        }
    }

    /// The span of the argument of `call`, which makes a value of an
    /// interface's type.
    fn made_arg(&self, call: u32) -> Option<Span> {
        let list = self.ast.node_of(call, SyntaxKind::ArgList)?;
        let arg = self.ast.nodes(list).next()?;
        Some(self.ast.span(self.ast.nodes(arg).last()?))
    }

    /// E0210 at the argument of each call that makes a value of an
    /// interface's type from one whose type nothing decides, as `H([])`:
    /// which `impl` it calls is not known. After [`Walk::undecided_calls`],
    /// so an argument a generic call left open has that call's report.
    pub(super) fn undecided_makes(&mut self) {
        for at in 0..self.iface_calls.len() {
            let Some(&Make { callee, call }) = self.iface_calls.get(at) else {
                break;
            };
            let Some((made, of)) = self.facts.iface_makes.get(&callee).cloned() else {
                continue;
            };
            let of = self.tab.resolve(&of);
            let mut open = Vec::new();
            self.tab.free_vars(&of, &mut open);
            if open.is_empty() {
                continue;
            }
            // An `Unknown` argument of the interface has the report of what
            // left it open, as `let p = P([])` does at `p`.
            let known = !crate::types::ty::has_unknown(&self.tab.resolve(&made), 0);
            if known
                && !self.quiet(&open)
                && let (Some(span), Ty::Named(iface, _)) = (self.made_arg(call), &made)
            {
                let name = self.env.def_name(self.unit, iface);
                let what = match &of {
                    Ty::Var(_) => String::new(),
                    _ => format!(" beyond `{}`", self.name_of(&of)),
                };
                let message = format!(
                    "cannot infer the type of this value{what}, so which `impl {name}` it calls is not known: give it a written type, as in an annotated `let`"
                );
                self.error("call-type-argument-missing", span, message);
            }
            for v in open {
                self.tab.bind(v, Ty::Unknown);
            }
        }
    }

    /// The error set of a `Result` whose errors come from several places,
    /// each a type with the span that gives it. An interface beside another
    /// member is reported once, at the first place that gives one, and the
    /// set is then `Unknown` (decision IF-10).
    pub(super) fn joined_errors(&mut self, parts: &[(Span, Ty)]) -> Ty {
        let set = Ty::union(parts.iter().map(|(_, t)| t.clone()).collect());
        let found = parts.iter().find_map(|(span, t)| {
            let m = (t.members().into_iter()).find(|m| self.env.is_iface_type(m))?;
            Some((*span, m))
        });
        let Some((span, iface)) = found else {
            return set;
        };
        let others: Vec<String> = (set.members().iter())
            .filter(|m| **m != iface && !matches!(m, Ty::Unknown | Ty::Var(_) | Ty::Never))
            .map(|m| self.name_of(m))
            .collect();
        if others.is_empty() {
            return set;
        }
        let code = "type-union-member-invalid";
        // The values of a branch are joined again as part of a larger one.
        if !self.out.iter().any(|d| d.code == code && d.span == span) {
            let message = format!(
                "`{}` cannot be a union member, as it is an interface, and here it joins {} in one error set: wrap it in a variant of a sum type",
                self.name_of(&iface),
                crate::types::ty::join_names(&others)
            );
            self.error(code, span, message);
        }
        Ty::Unknown
    }

    /// Why a value of type `t`, the argument at `span`, which a value of an
    /// interface's type may hold, makes no `made`.
    fn iface_made_wrong(&self, made: &Ty, t: &Ty, span: Span) -> Option<Diagnostic> {
        let made = self.tab.resolve(made);
        let Ty::Named(iface, args) = &made else {
            return None;
        };
        let name = self.env.def_name(self.unit, iface);
        let b = Bound {
            iface: iface.clone(),
            args: args.clone(),
        };
        if self.env.implements_in(t, &b, self.unit) == Tri::No {
            let who = format!("`{name}(…)` needs");
            let d = crate::types::kinds::unmet(self.env, self.unit, span, t, &b, &who);
            return Some(d);
        }
        let Ty::Union(ms) = t else {
            return None;
        };
        // Each member implements it, and no one argument list fits them all
        // (GN-28).
        let mut all = ms
            .iter()
            .filter_map(|m| Some((m, self.implemented_at(m, iface)?)));
        let (m1, b1) = all.next()?;
        let (m2, b2) = all.find(|(_, b)| *b != b1)?;
        let shown = |m: &Ty, b: &Bound| {
            let (m, b) = (self.name_of(m), self.name_of(&b.as_ty()));
            format!("`{m}` implements `{b}`")
        };
        Some(Diagnostic::error(
            "type-bound-not-satisfied",
            span,
            format!(
                "{} and {}, so no one type `{name}<…>` fits a value of `{}`: `match` on it, and make a value of each member",
                shown(m2, &b2),
                shown(m1, &b1),
                self.name_of(t),
            ),
        ))
    }

    /// Records what making each value reaches, as the lambdas of its record
    /// would: each function of the interface at the type inside (decision
    /// IF-7).
    pub(super) fn iface_make_reach(&mut self) {
        for at in 0..self.iface_calls.len() {
            let Some(&Make { callee, .. }) = self.iface_calls.get(at) else {
                break;
            };
            let Some((Ty::Named(iface, _), of)) = self.facts.iface_makes.get(&callee).cloned()
            else {
                continue;
            };
            let ms = match self.tab.settle(&of) {
                Ty::Union(ms) => ms,
                t => vec![t],
            };
            for m in self.env.iface_fn_names(&iface) {
                for t in &ms {
                    self.iface_method_reach(callee, &iface, &m, t);
                }
            }
        }
    }

    fn iface_method_reach(&mut self, n: u32, iface: &Def, member: &str, t: &Ty) {
        if let Ty::Param(_) = t {
            self.reaches_bound(n, iface, member);
            self.dispatches_on(n, t, iface, member);
            return;
        }
        let span = self.ast.span(n);
        match self.env.served(t, iface, member) {
            Some(Served::Own(it, level)) => {
                self.push_reach(span, Reach::Item(it));
                let targs: Vec<(ParamId, Ty)> = self.env.owner_binds(&it, &level);
                if targs.is_empty() {
                    return;
                }
                self.bound_sites(span, &targs);
                let instance = Reach::Instance {
                    callee: it,
                    targs,
                    taken: false,
                };
                self.push_reach(span, instance);
            }
            Some(Served::Std(..)) if self.env.api && super::std_contract(t, member) => {
                self.push_reach(span, Reach::StdContract);
            }
            _ => {}
        }
    }
}
