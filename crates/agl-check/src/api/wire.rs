//! The types a package writes or reads as JSON (spec section 3, the
//! `wire` block; DOC-SPEC 4 `Json`, JS-13; design 167): every package type
//! a JSON codec of shipped code reaches, from lowering's codec roots.
//!
//! The walk is over types, not over built codecs, so a part whose codec
//! is not built (a refinement whose check does not run, past a codec
//! limit) is still reached.

use crate::types::{Def, Env, Ty};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Each package type the codecs at `roots` write or read, its parts'
/// included, by module index and then name in byte order: fields at the
/// type's arguments, variant payloads, type arguments, tuple members,
/// newtype values and refinement bases. A type parameter is a leaf.
///
/// A declaration's parts name the same package types whatever its
/// arguments, and the arguments are walked apart, so each declaration is
/// expanded once, at the first arguments reached. Each step is to a
/// smaller type or to an unexpanded declaration, so the walk ends with no
/// limit, whatever the order of `roots` (a type that grows as it nests is
/// rejected, E0251, before a package is clean).
pub(crate) fn reached(env: &Env<'_>, roots: &[Ty]) -> BTreeMap<usize, BTreeSet<String>> {
    let mut out: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    let mut seen: HashSet<Ty> = HashSet::new();
    let mut expanded: HashSet<(usize, String)> = HashSet::new();
    let mut work: Vec<Ty> = roots.iter().rev().cloned().collect();
    while let Some(t) = work.pop() {
        if !seen.insert(t.clone()) {
            continue;
        }
        match &t {
            Ty::Tuple(ts) | Ty::Union(ts) => work.extend(ts.iter().cloned()),
            Ty::Named(def, args) => {
                work.extend(args.iter().cloned());
                if let Def::Pkg { module, name } = def {
                    out.entry(*module).or_default().insert(name.to_string());
                    let key = (*module, name.to_string());
                    if !expanded.contains(&key) {
                        let ps = parts(env, &t);
                        // A refinement base too large at these arguments
                        // is `Unknown`: expand at the next ones instead.
                        if !ps.contains(&Ty::Unknown) {
                            expanded.insert(key);
                        }
                        work.extend(ps);
                    }
                }
            }
            Ty::Unknown
            | Ty::Never
            | Ty::Unit
            | Ty::Prim(_)
            | Ty::Fn(..)
            | Ty::Param(_)
            | Ty::Var(_) => {}
        }
    }
    out
}

/// The types package type `t`'s codec writes besides its arguments: its
/// refinement base, its record or newtype fields, or its variants'
/// fields, at `t`'s arguments.
fn parts(env: &Env<'_>, t: &Ty) -> Vec<Ty> {
    if let Some(base) = env.refinement_base(t) {
        return vec![base];
    }
    if let Some(fields) = env.fields(t) {
        return fields.into_iter().map(|(_, ft)| ft).collect();
    }
    env.payloads(t).unwrap_or_default()
}
