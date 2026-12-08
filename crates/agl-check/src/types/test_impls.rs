//! Interface impls in test files (spec section 12, decision TS-10). Test
//! files are left out of builds, so an `impl I for T` written in one must
//! not change what other code can do: it is E0801 unless `T` or `I` is
//! itself declared in a test file, which no other code can name. An
//! inherent `impl T { … }` is fine: its methods are reached by name, and
//! the member pass reports each such use.
//!
//! In the same way an `impl I for T` in an integration test file is E0821
//! unless `T` is declared in an integration test file: otherwise a plain
//! test could reach the real `Io` through it, by a method call, which names
//! neither `I` nor the impl, or by a bound (decision TS-17).

use super::env::Env;
use super::impls::is_misplaced;
use super::ty::{Def, Ty};
use agl_syntax::{Diagnostic, SyntaxKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    if !env.pkg.is_test(unit) {
        return;
    }
    let Some(ast) = env.ast(unit) else { return };
    for e in env.impls.iter().filter(|e| e.unit == unit) {
        let Some(iface) = &e.iface else { continue };
        // A misplaced impl or a bare-union target has its own report
        // (E0231, UN-1): one root cause, one diagnostic.
        if is_misplaced(e) || matches!(e.target, Ty::Union(_)) {
            continue;
        }
        let declared_in = |pred: &dyn Fn(usize) -> bool| {
            decl_unit(env, iface).is_some_and(pred)
                || matches!(&e.target, Ty::Named(d, _) if decl_unit(env, d).is_some_and(pred))
        };
        let code = if !declared_in(&|u| env.pkg.is_test(u)) {
            "test-shipped-impl-forbidden"
        } else if env.pkg.is_integration(unit)
            && !matches!(&e.target, Ty::Named(d, _)
                if decl_unit(env, d).is_some_and(|u| env.pkg.is_integration(u)))
        {
            "test-integration-item-forbidden"
        } else {
            continue;
        };
        // The target type: the last type child of the `ImplDecl`.
        let Some(target) = ast
            .nodes(e.node)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .last()
        else {
            continue;
        };
        let ty = env.show_ty(unit, &e.target);
        let message = if code == "test-shipped-impl-forbidden" {
            format!(
                "this `impl` is in a test file, which builds leave out, but `{ty}` and its interface are not: other code could come to rely on it; move the `impl` into an ordinary file of the module"
            )
        } else {
            format!(
                "this `impl` is in an integration test file, which may use the real `Io`, but `{ty}` is not: other tests could reach the real `Io` through it; declare the type in an integration test file"
            )
        };
        out.push(Diagnostic::error(code, ast.span(target), message));
    }
}

/// The unit that declares package type or interface `d`.
fn decl_unit(env: &Env<'_>, d: &Def) -> Option<usize> {
    let Def::Pkg { module, name } = d else {
        return None;
    };
    env.table(*module)
        .and_then(|tb| tb.types.get(&**name))
        .map(|it| it.unit)
}
