//! The type pass (spec sections 4, 5 and 7; design note 008): the types of
//! expressions and patterns, and the signature rules E0310 and E0311.
//!
//! It runs on every file after the scope walk, whose resolutions it
//! reads. What the walk could not resolve, and what the checker does not
//! model yet (std signatures, dependencies), is `Unknown` here and is
//! never the subject of a diagnostic.

mod env;
mod infer;
mod sig;
mod ty;

pub(crate) use env::Env;
pub(crate) use ty::Tri;

use crate::scope::Resolved;
use agl_syntax::{Applicability, Diagnostic};

/// Types one file, reporting into `out`, then settles the E0161 fixes on
/// whole `let`/`var` bindings the scope walk left for the types to decide
/// (decision N-15).
pub(crate) fn check_file(env: &Env<'_>, unit: usize, res: &Resolved, out: &mut Vec<Diagnostic>) {
    sig::check_file(env, unit, out);
    let (values, stray) = infer::check_file(env, unit, res, out);
    for &(index, value) in &res.wholes {
        let safe = values.get(&value).is_some_and(|t| env.risky(t) == Tri::No);
        if safe && let Some(d) = out.get_mut(index) {
            for f in &mut d.fixes {
                f.applicability = Applicability::Safe;
            }
        }
    }
    // PAT-1: a bare sub-pattern name that is no field has its E0200; the
    // scope walk's E0161 on it (fix `t: _`) would leave that standing.
    // Removed last, since `wholes` holds indices into `out`.
    if !stray.is_empty() {
        out.retain(|d| !(d.code == "E0161" && stray.contains(&d.span)));
    }
}
