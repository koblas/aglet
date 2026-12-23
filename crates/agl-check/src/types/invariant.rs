//! Record invariants (DOC-SPEC 12, "Type invariants"; design 937): the
//! clause of a type, and what the checker found at each place where a value
//! of such a type is made or changed. Lowering and `@notrap` read the same
//! answers.

use super::ty::{Def, Ty, has_unknown};
use super::{Env, Facts};
use crate::Unit;
use crate::syntax::Ast;
use agl_syntax::diag::Severity;
use agl_syntax::{Diagnostic, Span, SyntaxKind};
use std::collections::HashSet;

/// The invariant of a record type: its declaration and the clause there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Invariant {
    pub(crate) unit: usize,
    /// The `TypeDecl`.
    pub(crate) decl: u32,
    /// The `Clause`.
    pub(crate) clause: u32,
}

/// What one site checks: a constructor call, a record update, an
/// assignment, or a call that takes a place as `mut`.
#[derive(Clone, Debug)]
pub(crate) struct Checks {
    /// The site's type, `()` for an assignment.
    pub(crate) result: Ty,
    /// Each record judged, in the order the checks run.
    pub(crate) records: Vec<Record>,
}

/// One record a site makes or changes.
#[derive(Clone, Debug)]
pub(crate) struct Record {
    /// The place expression that names it; `None` for the value made.
    pub(crate) place: Option<u32>,
    /// Its type, as the function writes it.
    pub(crate) ty: Ty,
    pub(crate) proof: Proof,
}

crate::cache::codec::record!(Checks { result, records });
crate::cache::codec::record!(Record { place, ty, proof });

/// What the interval rules say of a clause at a site.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Proof {
    /// It holds: nothing runs.
    Proved,
    /// It is false for every value, which has its own report.
    False,
    /// It is checked when the program runs.
    Checked,
}

/// The `ensures` clause of type declaration `decl`.
pub(crate) fn clause_of(ast: &Ast<'_>, decl: u32) -> Option<u32> {
    if ast.kind(decl) != Some(SyntaxKind::TypeDecl) {
        return None;
    }
    ast.node_of(decl, SyntaxKind::Clause)
}

impl Env<'_> {
    /// The invariant of type `t`, when it is a record type with one.
    pub(crate) fn invariant(&self, t: &Ty) -> Option<Invariant> {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return None;
        };
        let (unit, decl) = self.type_decl(*module, name)?;
        let clause = clause_of(&self.ast(unit)?, decl)?;
        Some(Invariant { unit, decl, clause })
    }
}

/// Where the checks of site `n` are reported: the name of what is called,
/// or the place assigned.
pub(crate) fn site_span(ast: &Ast<'_>, n: u32) -> Span {
    let Some(first) = ast.nodes(n).next() else {
        return ast.span(n);
    };
    if ast.kind(n) == Some(SyntaxKind::CallExpr)
        && ast.kind(first) == Some(SyntaxKind::FieldExpr)
        && let Some(t) = ast.tokens(first).last()
    {
        return ast.token_span(t);
    }
    ast.span(first)
}

/// Takes back what was reported at a site of a type whose clause has an
/// error, or whose declaration has one that leaves the type of a field
/// unknown: that error is the root cause. Runs once every file is typed,
/// since the site and the declaration may be in two files. `facts` and `out`
/// are by unit. Returns those declarations, for a pass that reports a site
/// later.
pub(crate) fn settle(
    env: &Env<'_>,
    facts: &[Facts],
    out: &mut [Vec<Diagnostic>],
) -> HashSet<(usize, u32)> {
    let mut bad: HashSet<(usize, u32)> = HashSet::new();
    for (u, unit) in env.units.iter().enumerate() {
        let found = out.get(u).map(Vec::as_slice).unwrap_or_default();
        bad.extend(bad_decls(env, u, unit, found).into_iter().map(|d| (u, d)));
    }
    if bad.is_empty() {
        return bad;
    }
    for (u, (f, o)) in facts.iter().zip(out).enumerate() {
        let Some(ast) = env.ast(u) else { continue };
        let mut gone: HashSet<Span> = HashSet::new();
        for (&n, checks) in &f.invariants {
            let wrong = (checks.records.iter())
                .filter_map(|r| env.invariant(&r.ty))
                .any(|i| bad.contains(&(i.unit, i.decl)));
            if wrong {
                gone.extend([ast.span(n), site_span(&ast, n)]);
            }
        }
        o.retain(|d| {
            !(matches!(
                d.code,
                "contract-invariant-violated" | "contract-trap-forbidden"
            ) && gone.contains(&d.span))
        });
    }
    bad
}

/// The type declarations of `unit`, the `u`th, whose invariant is not
/// judged: with an error in the clause, or one elsewhere in the declaration
/// and a field of unknown type.
fn bad_decls(env: &Env<'_>, u: usize, unit: &Unit, found: &[Diagnostic]) -> Vec<u32> {
    let Some(ast) = unit.ast() else {
        return Vec::new();
    };
    let errors: Vec<Span> = (unit.diagnostics.iter().chain(found))
        .filter(|d| d.severity == Severity::Error && !d.code.starts_with("format-"))
        .map(|d| d.span)
        .collect();
    let Some(root) = ast.tree().root().filter(|_| !errors.is_empty()) else {
        return Vec::new();
    };
    let error_in = |n: u32| {
        let s = ast.span(n);
        errors.iter().any(|e| s.start <= e.start && e.end <= s.end)
    };
    let unknown_field = |d: u32| {
        let Some(module) = env.module_of(u) else {
            return true;
        };
        let (ty, _) = env.decl_type(module, u, d);
        (env.fields(&ty)).is_none_or(|fs| fs.iter().any(|(_, t)| has_unknown(t, 0)))
    };
    (ast.nodes(root))
        .filter_map(|d| Some((d, clause_of(&ast, d)?)))
        .filter(|&(d, clause)| error_in(clause) || (error_in(d) && unknown_field(d)))
        .map(|(d, _)| d)
        .collect()
}
