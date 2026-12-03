//! Interface impls in test files (spec section 12, decision TS-10). Test
//! files are left out of builds, so an `impl I for T` written in one must
//! not change what other code can do: it is E0801 unless `T` or `I` is
//! itself declared in a test file, which no other code can name. An
//! inherent `impl T { … }` is fine: its methods are reached by name, and
//! the member pass reports each such use.

use super::env::Env;
use super::impls::is_misplaced;
use super::ty::{Def, Ty};
use agl_syntax::{Diagnostic, SyntaxKind};

pub(crate) fn check_file(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    if !env.pkg.test_file.get(unit).copied().unwrap_or(false) {
        return;
    }
    let Some(ast) = env.ast(unit) else { return };
    for e in env.impls.iter().filter(|e| e.unit == unit) {
        let Some(iface) = &e.iface else { continue };
        // A misplaced impl or a bare-union target has its own report
        // (E0231, UN-1): one root cause, one diagnostic.
        if is_misplaced(e)
            || matches!(e.target, Ty::Union(_))
            || test_decl(env, iface)
            || matches!(&e.target, Ty::Named(d, _) if test_decl(env, d))
        {
            continue;
        }
        // The target type: the last type child of the `ImplDecl`.
        let Some(target) = ast
            .nodes(e.node)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .last()
        else {
            continue;
        };
        out.push(Diagnostic::error(
            "E0801",
            ast.span(target),
            format!(
                "this `impl` is in a test file, which builds leave out, but `{}` and its interface are not: other code could come to rely on it; move the `impl` into an ordinary file of the module",
                env.show_ty(unit, &e.target)
            ),
        ));
    }
}

/// Whether package type or interface `d` is declared in a test file.
fn test_decl(env: &Env<'_>, d: &Def) -> bool {
    let Def::Pkg { module, name } = d else {
        return false;
    };
    env.table(*module)
        .and_then(|tb| tb.types.get(&**name))
        .is_some_and(|it| env.pkg.test_file.get(it.unit).copied().unwrap_or(false))
}
