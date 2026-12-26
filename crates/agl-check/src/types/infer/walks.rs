//! What to write when a `for` loop is refused (spec sections 7, 13 and 14):
//! the method that walks a value the loop does not take, and how to change
//! a collection's elements when its loop name, a copy, was changed instead.

use super::Walk;
use crate::types::env::Found;
use crate::types::ty::{Def, Mode, Ty};
use agl_syntax::diag::{Applicability, Diagnostic, Edit};
use agl_syntax::{Span, SyntaxKind};

/// The names a method that walks its receiver has in the library.
const WALKS: [&str; 2] = ["seq", "scalars"];

/// The method of a type that a `for` loop looks for.
enum Method {
    /// `x.name()` gives the elements, as a value of this type.
    Walks(&'static str, Ty),
    /// The type has a method of the name that a loop cannot use.
    Unusable,
    Missing,
}

impl Walk<'_, '_> {
    /// `type-value-not-iterable` for the looped expression `iter` of type
    /// `t`. The fix calls the method of `t` that walks it.
    pub(super) fn not_iterable(&mut self, iter: u32, t: &Ty) {
        let head = format!(
            "`for` loops over a `List`, `Set`, `Seq` or `Map`, not a `{}`",
            self.name_of(t)
        );
        let span = self.ast.span(iter);
        let code = "type-value-not-iterable";
        let d = match self.walk_method(t) {
            Method::Walks(name, result) => Diagnostic::error(
                code,
                span,
                format!(
                    "{head}: call `{name}()` on it, which gives a `{}` to loop over",
                    self.name_of(&result)
                ),
            )
            .with_fix(
                format!("walk it with `.{name}()`"),
                Applicability::Safe,
                self.call_edits(iter, name),
            ),
            Method::Unusable => Diagnostic::error(code, span, head),
            Method::Missing => Diagnostic::error(
                code,
                span,
                format!("{head}, which has no method that walks it"),
            ),
        };
        self.out.push(d);
    }

    fn walk_method(&self, t: &Ty) -> Method {
        let mut found = Method::Missing;
        for name in WALKS {
            if let Some((sig, _)) = self.method_on(t, name) {
                let usable = sig.params.is_empty()
                    && matches!(sig.receiver, Some((Mode::Read, _)))
                    && matches!(
                        self.env.root(&sig.result),
                        Ty::Named(Def::Prelude("List" | "Set" | "Seq" | "Map"), _)
                    )
                    && self.callable_here(t, name, sig.tparams.len());
                if usable {
                    return Method::Walks(name, sig.result);
                }
                found = Method::Unusable;
            } else if self.env.lost_param(t)
                || !matches!(self.env.member(t, name, true), Found::Nothing)
            {
                // Two bounds give it, say, or it has a report of its own.
                found = Method::Unusable;
            }
        }
        found
    }

    /// Whether a call of `t`'s method `name`, whose signature has `tparams`
    /// type parameters, has no diagnostic of its own here: one that `t` does
    /// not give would need a type argument. Inside the method itself, where
    /// the call could recurse for ever, the answer is no.
    fn callable_here(&self, t: &Ty, name: &str, tparams: usize) -> bool {
        let Some(served) = self.env.own_method(t, name) else {
            // A type parameter's bound declares it.
            return tparams == 0;
        };
        tparams <= self.env.served_binds(&served).len()
            && self.env.served_unmet(&served).is_none()
            && served.item().is_none_or(|it| {
                let inside = it.unit == self.unit && self.fns.iter().any(|(f, _)| *f == it.node);
                !inside
                    && self.visible(&it)
                    && !self.deprecated(&it)
                    && self.env.pkg.test_use(self.unit, it.unit).is_none()
            })
    }

    /// The edits that call `name` on expression `e`. Only an operator binds
    /// looser than the call, and `agl fmt` drops any other parentheses.
    fn call_edits(&self, e: u32, name: &str) -> Vec<Edit> {
        let span = self.ast.span(e);
        let insert = |at: u32, replace: String| Edit {
            span: Span::new(at as usize, at as usize),
            replace,
        };
        if matches!(
            self.ast.kind(e),
            Some(SyntaxKind::BinExpr | SyntaxKind::PrefixExpr)
        ) {
            vec![
                insert(span.start, "(".into()),
                insert(span.end, format!(").{name}()")),
            ]
        } else {
            vec![insert(span.end, format!(".{name}()"))]
        }
    }

    /// Adds the advice to each `name-binding-immutable` that the scope walk
    /// raised on the name of an element, once every loop is typed.
    pub(super) fn advise_copies(&mut self) {
        let res = self.res;
        for &(index, stmt, name) in &res.copied {
            let advice =
                (self.facts.loop_tys.get(&stmt)).and_then(|t| self.change_advice(stmt, name, t));
            if let Some(advice) = advice
                && let Some(d) = self.out.get_mut(index)
            {
                d.message.push_str(&advice);
            }
        }
    }

    /// [`Self::change_advice`] for the open loop `stmt`.
    pub(super) fn open_loop_advice(&self, stmt: u32, name: Span) -> Option<String> {
        let (_, t) = self.loops.iter().rev().find(|(n, _)| *n == stmt)?;
        self.change_advice(stmt, name, &self.tab.resolve(t))
    }

    /// How to change the collection that `for` loop `stmt` walks, a value of
    /// type `t`: the tail of a `name-binding-immutable` on `name`, which its
    /// pattern binds. `None` unless `name` is a whole element or value of a
    /// place that the body could write it back to.
    fn change_advice(&self, stmt: u32, name: Span, t: &Ty) -> Option<String> {
        let ast = &self.ast;
        let mut kids = ast.nodes(stmt);
        let (pattern, iter) = (kids.next()?, kids.next()?);
        let (place, owner, view) = match self.std_receiver(iter) {
            Some(call) => call,
            None => match self.env.root(t) {
                Ty::Named(Def::Prelude(owner), _) => (iter, owner, ""),
                _ => return None,
            },
        };
        let element = match (owner, view) {
            ("List" | "Set" | "SortedSet", "" | "seq") => Some(pattern),
            ("List", "enumerate")
            | ("Map" | "SortedMap", "" | "seq" | "entries")
            | ("Slots", "seq") => ast.nodes(pattern).nth(1),
            _ => None,
        };
        if ast.span(element?) != name {
            return None;
        }
        if matches!(owner, "Set" | "SortedSet") {
            return Some("; to change a set, build a new one".into());
        }
        let root = self.res.loop_roots.get(&stmt)?;
        if !self.open_place(place) {
            return None;
        }
        let xs = ast.one_line(ast.span(place)).replace(' ', "");
        let how = match owner {
            "List" => format!(
                "walk `{xs}.enumerate()` and write each changed element back with `let _ = {xs}.replace(i, changed)`"
            ),
            "Slots" => format!(
                "walk `{xs}.seq()` as `(id, item)` and write each changed item back with `let _ = {xs}.replace(id, changed)`"
            ),
            _ => format!(
                "walk `{xs}{}` as `(key, value)` and write each changed value back with `{xs}.insert(key, changed)`",
                if owner == "Map" { "" } else { ".seq()" }
            ),
        };
        Some(format!("; to change `{xs}`, {how}{root}"))
    }

    /// The receiver of `e`, a call of a std method, with the type whose
    /// method it is and the method's name.
    fn std_receiver(&self, e: u32) -> Option<(u32, &'static str, &str)> {
        if self.ast.kind(e) != Some(SyntaxKind::CallExpr) {
            return None;
        }
        let callee = self.ast.nodes(e).next()?;
        let fact = self.facts.std.get(&callee).filter(|f| f.method)?;
        Some((self.ast.nodes(callee).next()?, fact.owner, &fact.name))
    }

    /// Whether `place` is a field path of a name on which no value has a
    /// refinement or an invariant that a write could break (decision IV-7).
    fn open_place(&self, mut place: u32) -> bool {
        loop {
            if let Some(t) = self.lin.place_tys.get(&place) {
                let t = self.tab.settle(t);
                if self.env.refinement_base(&t).is_some() || self.env.invariant(&t).is_some() {
                    return false;
                }
            }
            match (self.ast.kind(place), self.ast.nodes(place).next()) {
                (Some(SyntaxKind::NameExpr), _) => return true,
                (Some(SyntaxKind::FieldExpr), Some(base)) => place = base,
                _ => return false,
            }
        }
    }
}
