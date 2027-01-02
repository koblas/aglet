//! Capability types (DOC-SPEC 8, "Capability types"):
//!
//! - `capability-part-invalid`: each part is one capability, and none of
//!   the whole sets;
//! - `type-method-duplicate`: no part and no item of the type has a name
//!   that every capability type has already.

use super::env::{Env, Scope, TEST};
use super::std_sigs::Owner;
use super::ty::{Def, Ty, has_unknown};
use crate::std_lib;
use agl_syntax::{Diagnostic, SyntaxKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let root = ast.tree().root();
    for n in root.into_iter().flat_map(|r| ast.nodes(r)) {
        if ast.capability_type(n) {
            parts(env, unit, n, out);
        }
    }
    let Some(table) = env.module_of(unit).and_then(|m| env.table(m)) else {
        return;
    };
    for ty in &table.capabilities {
        for (name, it) in table.methods.get(ty).into_iter().flatten() {
            if it.unit == unit && env.every_caller_has(name) {
                out.push(Diagnostic::error(
                    "type-method-duplicate",
                    it.span,
                    format!(
                        "`{ty}` already has `{name}`, as every capability type does: give this another name"
                    ),
                ));
            }
        }
    }
}

/// The report at each part of `decl` with a wrong type or a taken name.
fn parts(env: &Env<'_>, unit: usize, decl: u32, out: &mut Vec<Diagnostic>) {
    let Some(ast) = env.ast(unit) else { return };
    let ty = ast.upper(decl).map_or("", |t| ast.text(t));
    for f in ast.parts(decl) {
        if let Some((n, t)) = env.bad_part(unit, f) {
            let why = match &t {
                Ty::Named(Def::Prelude("Io"), _) => {
                    "holds every capability: name the ones this type needs"
                }
                Ty::Named(Def::Prelude("TaskScope"), _) => {
                    "is in every capability type already, as `scope`: leave it out"
                }
                Ty::Named(Def::Prelude("Group"), _) => {
                    "belongs to one `group` call: pass the group itself"
                }
                t if env.capability_type(t) => {
                    "is a capability type: name its parts here, or pass it on its own"
                }
                _ => "is not a capability: pass the value as a parameter of its own",
            };
            out.push(Diagnostic::error(
                "capability-part-invalid",
                ast.span(n),
                format!(
                    "a part of `{ty}` is one capability, such as `FsRead` or `Log`, and `{}` {why}",
                    env.show_ty(unit, &t)
                ),
            ));
        }
        if let Some(t) = ast.lower(f)
            && env.every_caller_has(ast.text(t))
        {
            out.push(Diagnostic::error(
                "type-method-duplicate",
                ast.token_span(t),
                format!(
                    "`{ty}` already has `{}`, as every capability type does: give this part another name",
                    ast.text(t)
                ),
            ));
        }
    }
}

impl Env<'_> {
    /// Whether `Io`, `TaskScope` and every capability type have `name`:
    /// `scope`, and the methods a listing gives `C`.
    fn every_caller_has(&self, name: &str) -> bool {
        name == "scope" || self.std.member(&Owner::CALLER.ty(), name).is_some()
    }

    /// Whether a capability type may have a part of type `t`: a capability
    /// of section 8's table that is no whole set.
    pub(crate) fn is_part(t: &Ty) -> bool {
        matches!(t, Ty::Named(Def::Prelude(n), _) if std_lib::may_be_part(n))
    }

    /// The type node and type of `Field` `f` of a capability type, when a
    /// part may not have it. A type that is not known has its own report.
    pub(crate) fn bad_part(&self, unit: usize, f: u32) -> Option<(u32, Ty)> {
        let ast = self.ast(unit)?;
        let n = ast
            .nodes(f)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))?;
        let sc = Scope {
            unit,
            tparams: Vec::new(),
            self_ty: None,
        };
        let t = self.lower(&sc, n);
        // `Test` outside a test file is the scope walk's.
        let reported = matches!(t, Ty::Named(Def::Prelude(TEST), _)) && !self.pkg.is_test(unit);
        (!has_unknown(&t, 0) && !Env::is_part(&t) && !reported).then_some((n, t))
    }

    /// Every field of a capability type of `unit` that [`Env::bad_part`]
    /// picks: what a pass over written types leaves alone.
    pub(crate) fn bad_parts(&self, unit: usize) -> Vec<u32> {
        let Some(ast) = self.ast(unit) else {
            return Vec::new();
        };
        let root = ast.tree().root();
        root.into_iter()
            .flat_map(|r| ast.nodes(r))
            .filter(|&n| ast.capability_type(n))
            .flat_map(|n| ast.parts(n))
            .filter(|&f| self.bad_part(unit, f).is_some())
            .collect()
    }
}
