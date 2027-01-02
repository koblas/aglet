//! When the narrowed capabilities `Fs.dir`, `Fs.add_only`, `Net.only` and
//! `Proc.only` make are freed (`agl-rt` `view`; design 926, Part E), and
//! those a narrowed part of a capability type makes in another scope
//! (design 1095).
//!
//! The running task lists its views, newest first. A capability cannot be
//! stored, assigned, captured or sent, so none made inside a function
//! outlives it unless it returns one, and none made in a loop's pass
//! reaches the next. Code that can make one therefore notes how many the
//! task has, and frees back to that many:
//!
//! - as a function returns, after its deferred calls, unless its result is
//!   a capability or a record of them, which leaves its views to the
//!   caller;
//! - as a loop's next pass starts, so `break` and `continue` need nothing;
//! - where `Io.isolate` catches a trap, and where a serve's handler does
//!   (`agl_rt_handler_trapped`, back to none). A trap that goes on is some
//!   outer catch point's or the end of its task, which frees what is left.
//!
//! A view made in a block that no loop repeats lives until its function
//! returns: a frame holds at most one for each place that makes one, and
//! those that a call returning a capability left it.

use super::{Fn, Module};
use agl_ir::{Expr, ValTy};

/// Whether std member `owner.name` makes a view. `Fs.read_only` and the
/// other calls that only narrow the type give their receiver.
fn narrows(owner: &str, name: &str) -> bool {
    matches!(
        (owner, name),
        ("Fs", "dir" | "add_only") | ("Net" | "Proc", "only") | ("Io", "in")
    )
}

impl Module<'_> {
    /// Whether the program makes a view at all; the code of one that does
    /// not is left as it was.
    fn any_views(&self) -> bool {
        self.prog.std.iter().any(|r| narrows(&r.owner, &r.name))
    }

    /// Whether a value of type `t` may be a view or hold one: a capability,
    /// or a value of a capability type, the one record that holds any.
    pub(super) fn is_capability(&self, t: &ValTy) -> bool {
        match t {
            ValTy::Io => true,
            ValTy::Named { ty, .. } => self
                .prog
                .types
                .get(*ty as usize)
                .is_some_and(agl_ir::TypeInfo::is_capability),
            _ => false,
        }
    }
}

impl Fn<'_, '_> {
    /// Whether running `parts` can leave this frame a view: one narrows a
    /// capability, or calls what may return one. A call of a function
    /// value is taken for such a call.
    pub(super) fn makes_views<'a>(&self, parts: impl IntoIterator<Item = &'a Expr>) -> bool {
        if !self.m.any_views() {
            return false;
        }
        let mut todo: Vec<&Expr> = parts.into_iter().collect();
        while let Some(e) = todo.pop() {
            let made = match e {
                Expr::Std { op, .. } => self
                    .m
                    .prog
                    .std
                    .get(*op as usize)
                    .is_some_and(|r| narrows(&r.owner, &r.name)),
                Expr::Call { func, .. } => self
                    .m
                    .prog
                    .funcs
                    .get(*func as usize)
                    .and_then(|f| f.types.as_ref())
                    .is_none_or(|t| self.m.is_capability(&t.ret)),
                Expr::CallValue { .. } => true,
                _ => false,
            };
            if made {
                return true;
            }
            agl_ir::walk::children(e, &mut todo);
        }
        false
    }

    /// Whether this function's own code can leave it a view: its body, or
    /// a clause of its contract.
    pub(super) fn frame_makes_views(&self) -> bool {
        let clauses = self.f.contract.iter().flat_map(|c| {
            let conds = c.requires.iter().chain(&c.ensures).map(|k| &k.cond);
            conds.chain(c.olds.iter().map(|(_, e)| e))
        });
        self.makes_views(clauses.chain([&self.f.body]))
    }

    /// Whether an `Io.isolate` here has views to free: its body may be any
    /// function's.
    pub(super) fn may_have_views(&self) -> bool {
        self.m.any_views()
    }

    /// Notes how many views the running task has, in a frame slot that is
    /// `volatile` as [`Fn::save_depth`]'s is.
    pub(super) fn mark_views(&mut self) -> String {
        let (n, slot) = (self.t(), self.alloca("i64"));
        self.line(&format!("{n} = call i64 @agl_rt_views()"));
        self.line(&format!("store volatile i64 {n}, ptr {slot}"));
        slot
    }

    /// Frees the views made since [`Fn::mark_views`] gave `slot`.
    pub(super) fn free_views(&mut self, slot: Option<&str>) {
        let Some(slot) = slot else {
            return;
        };
        let n = self.t();
        self.line(&format!("{n} = load volatile i64, ptr {slot}"));
        self.line(&format!("call void @agl_rt_views_free(i64 {n})"));
    }
}
