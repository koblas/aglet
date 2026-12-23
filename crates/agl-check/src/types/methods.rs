//! The items that name their type, `fn Money.half(self)` (DOC-SPEC 5):
//!
//! - `type-method-misplaced`: a type of another module, or one the language
//!   or the library defines, takes no item here;
//! - `type-method-duplicate`: a type has one item per name, and a
//!   refinement has the methods of every level of its base chain;
//! - the owner itself, which names a type, lists that type's parameters
//!   one for one, and meets their bounds.

use super::env::Env;
use super::serve::Served;
use super::ty::{Def, Ty, plain};
use crate::items::{Item, ItemKind};
use agl_syntax::diag::Related;
use agl_syntax::{Diagnostic, Span, SyntaxKind, WalkEvent};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    strays(env, unit, out);
    owners(env, unit, out);
    duplicates(env, unit, out);
}

/// Takes back what the passes said inside an item of no type of this module,
/// or of one instance of a type: its owner has the one report. An owner that
/// names nothing is `name-type-unknown`, and its item is checked.
pub(crate) fn settle(env: &Env<'_>, extra: &mut [Vec<Diagnostic>]) {
    for (unit, out) in extra.iter_mut().enumerate() {
        let (Some(table), Some(ast)) = (
            env.module_of(unit).and_then(|m| env.table(m)),
            env.ast(unit),
        ) else {
            continue;
        };
        let dropped: Vec<(Span, Span)> = table
            .strays
            .iter()
            .filter(|(_, it)| it.unit == unit && env.owner_head(unit, it.owner) != Ty::Unknown)
            .map(|(_, it)| (it.node, it.owner))
            .chain(
                (ast.tree().root().into_iter())
                    .flat_map(|r| ast.nodes(r))
                    .filter_map(|n| Some((n, ast.owner(n)?)))
                    .filter(|&(_, o)| env.owner_instance(unit, o)),
            )
            .map(|(item, owner)| (ast.span(item), ast.span(owner)))
            .collect();
        let within = |a: Span, b: Span| b.start <= a.start && a.end <= b.end;
        out.retain(|d| {
            !(dropped.iter()).any(|&(item, owner)| within(d.span, item) && !within(d.span, owner))
        });
    }
}

fn strays(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let (Some(table), Some(ast)) = (
        env.module_of(unit).and_then(|m| env.table(m)),
        env.ast(unit),
    ) else {
        return;
    };
    for (name, it) in table.strays.iter().filter(|(_, it)| it.unit == unit) {
        let Some(at) = ast.upper(it.owner) else {
            continue;
        };
        // A type dropped by E0196 is that diagnostic's alone.
        if ast.qualifier(it.owner).is_none() && table.dropped.contains(ast.text(at)) {
            continue;
        }
        let head = env.owner_head(unit, it.owner);
        let shown = match &head {
            Ty::Unknown => continue,
            Ty::Named(d, _) => env.def_name(unit, d),
            t => plain(t),
        };
        let span = ast.token_span(at);
        if matches!(&head, Ty::Named(d, _) if env.is_iface(d)) {
            out.push(Diagnostic::error(
                "type-interface-value-forbidden",
                span,
                format!(
                    "`{shown}` is an interface, not a type, so it has no `{name}` of its own: declare the function in the interface, or on the type that implements it"
                ),
            ));
            continue;
        }
        let what = if it.kind == ItemKind::Const {
            "constant"
        } else if env.takes_self(it) {
            "method"
        } else {
            "function"
        };
        let what_plain = if it.kind == ItemKind::Const {
            "constant"
        } else {
            "function"
        };
        let whose = match &head {
            Ty::Named(Def::Pkg { module, .. }, _) => format!(
                "module `{}` defines `{shown}`",
                env.pkg.modules.get(*module).map_or("", |m| m.path.as_str())
            ),
            _ => format!("`{shown}` is not a type of this module"),
        };
        out.push(Diagnostic::error(
            "type-method-misplaced",
            span,
            format!(
                "{whose}, and only the module that defines a type gives it a {what}: write a plain {what_plain}, or wrap the value in a newtype of your own"
            ),
        ));
    }
}

/// The checks on an owner that names a type of this module.
fn owners(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    for n in ast.tree().root().into_iter().flat_map(|r| ast.nodes(r)) {
        let Some(owner) = ast.owner(n) else { continue };
        let head = env.owner_head(unit, owner);
        let Ty::Named(d @ Def::Pkg { module, .. }, _) = &head else {
            continue;
        };
        if Some(*module) != env.module_of(unit) || env.is_iface(d) {
            continue;
        }
        let params: Vec<u32> = ast
            .node_of(owner, SyntaxKind::TypeParams)
            .map(|p| ast.nodes(p).collect())
            .unwrap_or_default();
        let Some(taken) = env.takes(&head) else {
            continue;
        };
        let name = env.def_name(unit, d);
        // A constant's owner lists none, so its type can name none.
        if ast.kind(n) == Some(SyntaxKind::ConstDecl) {
            if taken > 0
                && let Some(ty) =
                    (ast.nodes(n)).find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                && let Some(at) = self_type(&ast, ty)
            {
                out.push(Diagnostic::error(
                    "type-argument-count-mismatch",
                    ast.span(at),
                    format!(
                        "`Self` is `{name}` with its type arguments, and a constant has none to give: write the type, as in `{name}<Int>`"
                    ),
                ));
            }
            continue;
        }
        if params.len() != taken {
            out.push(super::kinds::arity_error(
                ast.span(owner),
                &name,
                taken,
                params.len(),
            ));
            continue;
        }
        let Some(sc) = env.owner_scope(unit, owner) else {
            continue;
        };
        if let Some(Ty::Named(d, args)) = &sc.self_ty {
            super::kinds::args_meet_bounds(env, &sc, d, args, &params, out);
        }
    }
}

/// The first `Self` inside type node `n`.
fn self_type(ast: &crate::syntax::Ast<'_>, n: u32) -> Option<u32> {
    let end = ast.span(n).end;
    ast.tree().preorder_from(n).find_map(|ev| match ev {
        WalkEvent::Enter(m)
            if ast.span(m).start < end && ast.has_keyword(m, agl_syntax::Keyword::SelfType) =>
        {
            Some(m)
        }
        _ => None,
    })
}

fn duplicates(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let (Some(module), Some(ast)) = (env.module_of(unit), env.ast(unit)) else {
        return;
    };
    let Some(table) = env.table(module) else {
        return;
    };
    for r in table.repeats.iter().filter(|r| r.item.unit == unit) {
        let mut d = Diagnostic::error(
            "type-method-duplicate",
            r.item.span,
            format!(
                "`{}` already has an item named `{}`: a type has one method, associated function or constant of a name",
                r.ty, r.name
            ),
        );
        first(env, unit, &r.first, &mut d);
        out.push(d);
    }
    for n in ast.tree().root().into_iter().flat_map(|r| ast.nodes(r)) {
        let (Some(ty), Some(t)) = (ast.owner_name(n), ast.lower(n)) else {
            continue;
        };
        let name = ast.text(t);
        let own = table.methods.get(ty).and_then(|ms| ms.get(name));
        let Some(own) = own.filter(|it| it.unit == unit && it.node == n) else {
            continue;
        };
        let me = Ty::Named(
            Def::Pkg {
                module,
                name: ty.into(),
            },
            Vec::new(),
        );
        let Some(found) = env.inherited(&me, name, own) else {
            continue;
        };
        let (base, item) = match &found {
            Inherited::Of => {
                out.push(Diagnostic::error(
                    "type-method-duplicate",
                    own.span,
                    format!(
                        "`{ty}` is a refinement, so it already has `{ty}.of`, which checks a value against its constraint: give this another name"
                    ),
                ));
                continue;
            }
            Inherited::Method(Served::Own(it, l)) => (l, Some(it)),
            Inherited::Method(Served::Std(_, l) | Served::Builtin(_, l)) => (l, None),
            // Its owner has the report.
            Inherited::Method(Served::Stray | Served::Bound(_)) => continue,
        };
        let shown = match base {
            Ty::Named(d, _) => env.def_name(unit, d),
            t => plain(t),
        };
        let mut d = Diagnostic::error(
            "type-method-duplicate",
            own.span,
            format!(
                "`{ty}` already has the method `{name}` of its base `{shown}`: a refinement has every method of its base, and a method cannot be replaced; give this another name, or declare a newtype"
            ),
        );
        if let Some(it) = item {
            first(env, unit, it, &mut d);
        }
        out.push(d);
    }
}

/// Points `d` at the earlier item, when it is in the same file.
fn first(env: &Env<'_>, unit: usize, it: &Item, d: &mut Diagnostic) {
    if it.unit == unit && env.ast(unit).is_some() {
        d.related.push(Related {
            span: it.span,
            message: "the first is here".to_string(),
        });
    }
}

/// What a refinement already has under the name of an item of its own.
pub(crate) enum Inherited {
    /// The `of` built in for every refinement.
    Of,
    /// A method of a base.
    Method(Served),
}

impl Env<'_> {
    /// What refinement `t` already has under `name`, for which it declares
    /// `own`: the built-in `of`, or a method of its base chain. An item with
    /// no receiver meets only the first (DOC-SPEC 12).
    pub(crate) fn inherited(&self, t: &Ty, name: &str, own: &Item) -> Option<Inherited> {
        let base = self.refinement_base(t).filter(|b| b != t)?;
        if name == "of" {
            return Some(Inherited::Of);
        }
        // Each level of a cycle is a base of the others: E0254 is the report.
        if !self.takes_self(own) || self.in_cycle(t) {
            return None;
        }
        self.own_method(&base, name).map(Inherited::Method)
    }

    /// Whether item `name` of `level` has a `type-method-duplicate`: what
    /// relies on it adds nothing.
    pub(crate) fn contested(&self, level: &Ty, name: &str) -> bool {
        let Ty::Named(Def::Pkg { module, name: ty }, _) = level else {
            return false;
        };
        let Some(table) = self.table(*module) else {
            return false;
        };
        table.repeats.iter().any(|r| r.ty == **ty && r.name == name)
            || self
                .method(level, name)
                .is_some_and(|own| self.inherited(level, name, &own).is_some())
    }
}
