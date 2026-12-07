//! A resource inside `Option` or `Result` (spec section 6, "Type
//! arguments"): it can only be matched or propagated with `?`, so a method
//! call on such a value is E0422. Design note 064, decision STB-3.
//!
//! This is also what keeps a std function that decides how often to call
//! its argument pure (spec section 8): `o.map(fn(r) { … })` over a reader
//! would give a function a resource parameter. Every other route to such a
//! function is closed by its own rule: a capability in a type argument is
//! E0440, a captured one E0441, a captured resource E0421, a collection of
//! resources E0422 at its type, and a function that takes `Io` does not fit
//! `fn(T) -> U` (E0200).

use super::Walk;
use super::capture::resource_head;
use crate::types::ty::{Def, MAX_DEPTH, Ty};

/// A std method call on a prelude `Option` or `Result`, judged once the
/// file's types are settled.
pub(super) struct WrappedCall {
    /// The callee node, `o.map`.
    pub(super) callee: u32,
    /// The receiver's type.
    pub(super) receiver: Ty,
    pub(super) method: String,
}

/// Whether `t` is a resource, or an `Option`, `Result` or tuple holding one
/// directly. A resource deeper inside another type (`Option<List<R>>`) is
/// that type's E0422 (decision FL-5), not this call's.
fn direct_resource(w: &Walk<'_, '_>, t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Named(Def::Prelude("Option" | "Result"), a) | Ty::Tuple(a) => {
            a.iter().any(|x| direct_resource(w, x, depth + 1))
        }
        Ty::Named(d, _) => resource_head(w.env, d),
        _ => false,
    }
}

impl Walk<'_, '_> {
    /// E0422 at each method call on an `Option` or `Result` that holds a
    /// resource.
    pub(super) fn check_wrapped_calls(&mut self) {
        for c in std::mem::take(&mut self.wrapped_calls) {
            let t = self.tab.resolve(&c.receiver);
            if !matches!(t, Ty::Named(Def::Prelude("Option" | "Result"), _))
                || !direct_resource(self, &t, 0)
            {
                continue;
            }
            let tn = self.name_of(&t);
            let span = self.ast.span(c.callee);
            self.error(
                "E0422",
                span,
                format!(
                    "`{tn}` holds a resource, which can only be matched or propagated with `?`, so `{}` cannot be called on it: take the resource out with `match`",
                    c.method
                ),
            );
        }
    }
}
