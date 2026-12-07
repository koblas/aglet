//! The replacement `testing.stand_in` registers (DOC-SPEC 8, "Testing";
//! ruling #349): for a target of type `F` that takes no `Io`, it may be an
//! `F`, or an `F` with a leading `Io` parameter, which is passed an `Io`
//! when it runs; lowering reads which from [`super::Facts::leading_io`].
//! Anything else is E0200, as for any argument.

use super::{Expect, Walk};
use crate::types::ty::{Def, Mode, Ty};
use agl_syntax::SyntaxKind;

impl Walk<'_, '_> {
    /// What `value`, of kind `kind`, the expression of argument `arg`,
    /// expects, when `arg` is the `with:` of `testing.stand_in` and the
    /// target, already typed, takes no `Io`: a literal with one parameter
    /// more than the target expects the leading-`Io` form; any other value
    /// expects nothing and is judged once typed, by [`Walk::stand_in_with`].
    /// Either leaves the join of the call's `F`. `None` for every other
    /// argument and literal.
    pub(super) fn stand_in_expect(
        &mut self,
        arg: u32,
        value: u32,
        kind: SyntaxKind,
    ) -> Option<Expect> {
        let (list, callee, target) = self.stand_in_target(arg)?;
        let (io_form, params) = io_form(&self.tab.resolve(&target))?;
        if kind == SyntaxKind::Lambda {
            let written = self
                .ast
                .node_of(value, SyntaxKind::LamParamList)
                .map_or(0, |l| {
                    self.ast
                        .nodes(l)
                        .filter(|&p| self.ast.kind(p) == Some(SyntaxKind::LamParam))
                        .count()
                });
            if written != params + 1 {
                return None;
            }
            self.leave_join(list, arg);
            self.facts.leading_io.insert(callee);
            return Some(Expect::Ty(io_form));
        }
        self.leave_join(list, arg);
        self.stand_in_withs.insert(arg, (target, callee));
        Some(Expect::None)
    }

    /// Takes argument `arg` out of the joins of argument list `list`.
    fn leave_join(&mut self, list: u32, arg: u32) {
        if let Some(joins) = self.arg_joins.get_mut(&list) {
            for j in joins {
                j.args.retain(|&a| a != arg);
            }
        }
    }

    /// E0200 at `value`, typed `got`, the `with:` of `testing.stand_in` at
    /// argument `arg`, unless it is the target's type or that type with a
    /// leading `Io` parameter; the second is recorded for lowering.
    pub(super) fn stand_in_with(&mut self, arg: u32, value: u32, got: &Ty) {
        let Some((want, callee)) = self.stand_in_withs.remove(&arg) else {
            return;
        };
        if self.fits(got, &want) {
            return;
        }
        if let Some((io_form, _)) = io_form(&self.tab.resolve(&want))
            && self.fits(got, &io_form)
        {
            self.facts.leading_io.insert(callee);
            return;
        }
        self.mismatch(self.ast.span(value), &want, got);
    }

    /// When `arg` is the `with:` argument of a call of `testing.stand_in`:
    /// its argument list, the call's callee, and the type of the target,
    /// the argument before.
    fn stand_in_target(&self, arg: u32) -> Option<(u32, u32, Ty)> {
        if super::arg_label(&self.ast, arg).as_deref() != Some("with") {
            return None;
        }
        let mut up = self.frames.iter().rev();
        let list = up.find(|f| f.kind == Some(SyntaxKind::ArgList))?;
        let call = up.find(|f| f.kind == Some(SyntaxKind::CallExpr))?;
        let callee = self.ast.nodes(call.node).next()?;
        let std = self.facts.std.get(&callee)?;
        if std.owner != "testing" || std.name != "stand_in" || std.method {
            return None;
        }
        let (_, target) = list.kids.get(1)?;
        Some((list.node, callee, target.clone()))
    }
}

/// Function type `t` with a leading `Io` parameter, and how many
/// parameters `t` has; `None` when `t` is no function type or already
/// takes an `Io`.
fn io_form(t: &Ty) -> Option<(Ty, usize)> {
    let Ty::Fn(ps, r) = t else {
        return None;
    };
    let io = Ty::Named(Def::Prelude("Io"), Vec::new());
    if ps.iter().any(|(_, p)| *p == io) {
        return None;
    }
    let params = std::iter::once((Mode::Read, io))
        .chain(ps.iter().cloned())
        .collect();
    Some((Ty::Fn(params, r.clone()), ps.len()))
}
