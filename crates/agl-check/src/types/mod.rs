//! The type pass (spec sections 4, 5 and 7; design note 008): the types of
//! expressions and patterns, and the signature rules E0310 and E0311.
//!
//! It runs on every file after the scope walk, whose resolutions it
//! reads. What the walk could not resolve, and what the checker does not
//! model yet (std signatures, dependencies), is `Unknown` here and is
//! never the subject of a diagnostic.

mod bounds;
mod capability;
pub(crate) mod consts;
pub(crate) mod deep_uses;
mod env;
mod exposed;
mod impls;
mod infer;
pub(crate) mod inst_cycle;
pub(crate) mod invariant;
mod kinds;
pub(crate) mod methods;
mod receivers;
pub(crate) mod refine_decl;
mod requires;
pub(crate) mod serve;
mod sig;
pub(crate) mod std_sigs;
mod test_impls;
mod ty;

pub(crate) use bounds::std_method_level;
pub(crate) use env::{ACCESSORS, is_io_member};
pub(crate) use env::{
    Env, IfaceMember, ImplEntry, PRELUDE_IFACE_METHODS, Param, STD_RESOURCES, Sig, TEST, Unusable,
    fit, prelude_ctor, result_type, trap_fields,
};
#[cfg(test)]
pub(crate) use env::{HOPS_CAPPED, LOOKUP_WORK};
pub(crate) use impls::{LawInfo, Laws, law_data};
pub(crate) use infer::{
    Dispatch, Facts, How, Reach, RefineOf, StdFact, noalloc_instances, notrap_unknowns,
    std_contract, std_may_overflow,
};
pub(crate) use kinds::{main_entry, unusable};
pub(crate) use serve::Served;
pub(crate) use std_sigs::{StdShape, StdSigs};
pub(crate) use ty::{Bound, Def, Mode, ParamId, Ty, def_name, plain, subst, write_ty};
pub(crate) use ty::{MAX_DEPTH, Prim, Tri, has_unknown};

/// Whether `iface` is one the compiler implements, never an `impl`:
/// `Data` or `Json` (DOC-SPEC 4, Generics).
pub(crate) fn is_marker(iface: &Def) -> bool {
    matches!(iface, Def::Prelude("Data" | "Json"))
}

/// The prelude interfaces' names (spec sections 6 and 13).
pub(crate) const PRELUDE_IFACES: &[&str] = &["Data", "Json", "Show", "Ord", "Add", "Sub", "Mul"];

use crate::scope::Resolved;
use agl_syntax::{Applicability, Diagnostic, Span};

/// What typing one file gives: its laws by interface, for [`law_data`],
/// what each body reaches (design 026), and what lowering reads.
pub(crate) type FileTypes = (Laws, Vec<(Span, Reach)>, Facts);

/// Types every refinement bound that neither is a literal nor folds
/// (decision SR-G2b), before any use is judged, in two phases over every
/// unit: first the types, whose errors other than E0010 make their
/// declarations bad (IV-19); then, against that final set, the refined
/// values inside the bounds, whose errors make theirs bad too. A bound
/// with an error from the first phase is not judged in the second.
pub(crate) fn type_bounds(
    env: &mut Env<'_>,
    resolved: &[Option<Resolved>],
    untyped: &[refine_decl::Untyped],
    extra: &mut [Vec<Diagnostic>],
) {
    let mut by_unit: Vec<Vec<refine_decl::Untyped>> = vec![Vec::new(); env.units.len()];
    for b in untyped {
        if let Some(v) = by_unit.get_mut(b.unit) {
            v.push(b.clone());
        }
    }
    for phase in [infer::Phase::Type, infer::Phase::Judge] {
        let mut bad = Vec::new();
        for (u, bounds) in by_unit.iter_mut().enumerate() {
            let (Some(Some(res)), Some(out)) = (resolved.get(u), extra.get_mut(u)) else {
                continue;
            };
            if bounds.is_empty() {
                continue;
            }
            // `Json` holds for an opaque type only in its home module.
            let outer = env.json_home.replace(env.module_of(u));
            let failed = infer::type_bounds(env, u, res, bounds, phase, out);
            env.json_home.set(outer);
            bad.extend(
                failed
                    .iter()
                    .filter_map(|&i| bounds.get(i).map(|b| (b.unit, b.decl))),
            );
            let mut i = 0;
            bounds.retain(|_| {
                i += 1;
                failed.binary_search(&(i - 1)).is_err()
            });
        }
        env.bad_bounds.extend(bad);
    }
}

/// Types one file, reporting into `out`, then settles the E0161 fixes on
/// whole `let`/`var` bindings the scope walk left for the types to decide
/// (decision N-15).
pub(crate) fn check_file(
    env: &Env<'_>,
    unit: usize,
    res: &Resolved,
    out: &mut Vec<Diagnostic>,
) -> FileTypes {
    // `Json` holds for an opaque type only in its home module.
    let outer = env.json_home.replace(env.module_of(unit));
    let r = check_unit(env, unit, res, out);
    env.json_home.set(outer);
    r
}

fn check_unit(env: &Env<'_>, unit: usize, res: &Resolved, out: &mut Vec<Diagnostic>) -> FileTypes {
    sig::check_file(env, unit, out);
    methods::check_file(env, unit, out);
    let types = out.len();
    kinds::check_file(env, unit, out);
    impls::check_file(env, unit, types, out);
    capability::check_file(env, unit, out);
    exposed::check_file(env, unit, out);
    receivers::check_file(env, unit, out);
    requires::check_file(env, unit, out);
    test_impls::check_file(env, unit, out);
    let typed = infer::check_file(env, unit, res, out);
    // A value that is surely a `Result`, resource or task keeps E0161 with
    // no fix: `let _ =` on it is E0331 (decision FX-5).
    for &(index, value, underscored) in &res.wholes {
        let ty = typed.values.get(&value);
        let risky = ty.map(|t| env.risky(t));
        let Some(d) = out.get_mut(index) else {
            continue;
        };
        match risky {
            Some(Tri::No) => {
                for f in &mut d.fixes {
                    f.applicability = Applicability::Safe;
                }
            }
            Some(Tri::Yes) => {
                d.fixes.clear();
                // `_r1` → `_` would be E0331 on a `Result`: name the form
                // that is accepted instead (#861).
                if underscored {
                    d.message.push_str(
                        if matches!(ty, Some(Ty::Named(Def::Prelude("Result"), _))) {
                            ", but `let _ =` cannot drop a `Result`: handle it with `?` or `match`"
                        } else {
                            ", but `let _ =` cannot drop this value: use it"
                        },
                    );
                }
            }
            _ => {}
        }
    }
    // Design 013: `Pct(3)` where no `Option` fits keeps its E0199 but not
    // the `.of` fix, which would only trade it for an E0200.
    for &(index, call) in &res.of_fixes {
        if typed.of_drops.contains(&call)
            && let Some(d) = out.get_mut(index)
        {
            d.fixes.clear();
        }
    }
    // Design 014: a literal typed `sql.Statement` keeps E0163 but not its
    // add-`f` fix, which would give E0910 (N-19).
    for &(index, lit) in &res.plain_fixes {
        if typed.statements.contains(&lit)
            && let Some(d) = out.get_mut(index)
        {
            d.fixes.retain(|f| f.title != crate::scope::EMBED_FIX);
        }
    }
    // PAT-1: a bare sub-pattern name that is no field has its E0200; the
    // scope walk's E0161 on it (fix `t: _`) would leave that standing.
    // Removed last, since `wholes`, `of_fixes` and `plain_fixes` hold
    // indices into `out`.
    if !typed.mode_misses.is_empty() {
        let missed = |d: &Diagnostic| {
            d.related.iter().any(|r| {
                typed
                    .mode_misses
                    .iter()
                    .any(|p| p.start <= r.span.start && r.span.end <= p.end)
            })
        };
        out.retain(|d| {
            !(matches!(
                d.code,
                "name-binding-immutable" | "name-temporary-immutable"
            ) && missed(d))
        });
    }
    if !typed.stray.is_empty() || !typed.dead.is_empty() {
        let dead = |s: &agl_syntax::Span| {
            typed
                .dead
                .iter()
                .any(|p| p.start <= s.start && s.end <= p.end)
        };
        out.retain(|d| {
            !(d.code == "name-binding-unused" && (typed.stray.contains(&d.span) || dead(&d.span)))
        });
    }
    (typed.laws, typed.reach, typed.facts)
}
