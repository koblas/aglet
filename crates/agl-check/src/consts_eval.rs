//! E0261 and E0262, E0263 for a foreign call through a function value,
//! and E0260 for a cycle the static check does not
//! follow: what evaluating each constant's initializer finds (spec
//! section 5, "Constants"; design 035).
//!
//! The checker's own E0260 pass (`types::consts`) follows names, calls,
//! methods and functions named as values. Evaluation also meets a cycle
//! through an operator's or an `f` literal's impl, and reports it as
//! E0260 too (decision TL-6).

use crate::Unit;
use crate::lower::{ConstDecl, const_value};
use agl_interp::{FaultKind, Limits, eval_constants};
use agl_ir::{Loc, Program};
use agl_syntax::{Diagnostic, Span};

/// Evaluates every constant of `prog` and pushes a diagnostic per fault
/// into `out[unit]`; an internal fault goes to `internal`.
pub(crate) fn check(
    prog: &Program,
    decls: &[ConstDecl],
    units: &[Unit],
    limits: Limits,
    out: &mut [Vec<Diagnostic>],
    internal: &mut Vec<String>,
) {
    for fault in eval_constants(prog, limits) {
        if let FaultKind::Internal(what) = fault.kind {
            internal.push(what);
            continue;
        }
        let Some(decl) = decls.get(fault.id as usize) else {
            internal.push(format!(
                "internal error: no declaration for constant {}",
                fault.id
            ));
            continue;
        };
        let Some(diag) = diagnostic(prog, decls, decl, units, fault.kind) else {
            continue;
        };
        if let Some(v) = out.get_mut(decl.unit) {
            v.push(diag);
        }
    }
}

fn diagnostic(
    prog: &Program,
    decls: &[ConstDecl],
    decl: &ConstDecl,
    units: &[Unit],
    kind: FaultKind,
) -> Option<Diagnostic> {
    let unit = units.get(decl.unit)?;
    let ast = unit.ast()?;
    let name = &decl.shown;
    match kind {
        FaultKind::Trap { kind, message, at } => {
            let span = ast.span(const_value(&ast, decl.node)?);
            let mut text = format!("the initializer of `{name}` traps with {kind}: {message}");
            // A trap inside a function the initializer calls: say where.
            if let Some(at) = at.filter(|&at| !within(unit, decl.unit, span, at)) {
                let file = prog.files.get(at.file as usize).map_or("?", String::as_str);
                text.push_str(&format!(", at {file}:{}:{}", at.line, at.col));
            }
            Some(Diagnostic::error("type-constant-traps", span, text))
        }
        FaultKind::Cycle { reads } => {
            let at = ast.token_span(ast.lower(decl.node)?);
            let text = match decls.get(reads as usize) {
                Some(r) if r.node == decl.node && r.unit == decl.unit => format!(
                    "the constant `{name}` needs its own value: evaluating its initializer reads `{name}` again"
                ),
                Some(r) => format!(
                    "the constant `{name}` needs its own value: evaluating its initializer reads `{}`, whose initializer needs `{name}`",
                    r.shown
                ),
                None => return None,
            };
            Some(Diagnostic::error("type-constant-cycle-forbidden", at, text))
        }
        FaultKind::Unfinished { budget } => {
            let span = ast.span(const_value(&ast, decl.node)?);
            Some(Diagnostic::error(
                "type-constant-unfinished",
                span,
                format!(
                    "the initializer of `{name}` does not finish within the compile-time evaluation budget of {} steps",
                    group_digits(budget)
                ),
            ))
        }
        FaultKind::Foreign { name: callee, at } => {
            let span = ast.span(const_value(&ast, decl.node)?);
            let mut text = format!(
                "the constant `{name}` is evaluated at compile time, where no foreign code runs: evaluating its initializer calls the foreign function `{callee}` through a function value"
            );
            if let Some(at) = at {
                let file = prog.files.get(at.file as usize).map_or("?", String::as_str);
                text.push_str(&format!(", at {file}:{}:{}", at.line, at.col));
            }
            Some(Diagnostic::error(
                "type-constant-foreign-forbidden",
                span,
                text,
            ))
        }
        FaultKind::Internal(_) => None,
    }
}

/// Whether `at` lies inside `span` of unit `index`.
fn within(unit: &Unit, index: usize, span: Span, at: Loc) -> bool {
    if at.file as usize != index {
        return false;
    }
    let (a, b) = (unit.file.line_col(span.start), unit.file.line_col(span.end));
    let at = (at.line, at.col);
    (a.line, a.col) <= at && at <= (b.line, b.col)
}

/// `n` with commas between groups of three digits: `100,000,000`.
fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::group_digits;

    #[test]
    fn digits_group_in_threes() {
        assert_eq!(group_digits(100_000_000), "100,000,000");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1000), "1,000");
    }

    #[test]
    fn the_explain_text_states_the_budget() {
        let info = agl_syntax::codes::lookup("type-constant-unfinished").map(|c| c.explain);
        let budget = group_digits(agl_interp::COMPILE_TIME_STEPS);
        assert!(info.is_some_and(|t| t.contains(&budget)), "{info:?}");
    }
}
