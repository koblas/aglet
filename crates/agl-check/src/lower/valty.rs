//! The checker's types as the compiled backend reads them (design 707):
//! [`ir::ValTy`], recorded beside the untyped IR. Whatever has no form
//! there is [`ir::ValTy::Other`], which the backend refuses.

use super::Ids;
use crate::types::{Def, ParamId, Prim, Ty};
use agl_ir::{self as ir, FloatTy, IntTy, ValTy};

/// The deepest type converted; deeper is [`ValTy::Other`].
const MAX_DEPTH: usize = 256;

/// Type `t` as a [`ValTy`]; a type parameter in `params` is
/// [`ValTy::Param`] of its position, any other is [`ValTy::Other`].
pub(super) fn val_ty(ids: &Ids, t: &Ty, params: &[ParamId]) -> ValTy {
    walk(ids, t, params, 0)
}

/// The [`ValTy::Other`] of a value lowering does not type.
pub(super) fn untyped() -> ValTy {
    ValTy::Other("a value lowering does not type".into())
}

fn walk(ids: &Ids, t: &Ty, params: &[ParamId], depth: usize) -> ValTy {
    if depth > MAX_DEPTH {
        return ValTy::Other("a type nested too deep".into());
    }
    let all =
        |ts: &[Ty]| -> Vec<ValTy> { ts.iter().map(|x| walk(ids, x, params, depth + 1)).collect() };
    match t {
        Ty::Unit => ValTy::Unit,
        Ty::Never => ValTy::Never,
        Ty::Prim(p) => prim(*p),
        Ty::Tuple(ts) => ValTy::Tuple(all(ts)),
        Ty::Union(ts) => ValTy::Union(all(ts)),
        Ty::Param(p) => params
            .iter()
            .position(|q| q == p)
            .and_then(|i| u32::try_from(i).ok())
            .map_or_else(|| ValTy::Other(format!("{t:?}")), ValTy::Param),
        Ty::Named(Def::Prelude("Io"), _) => ValTy::Io,
        Ty::Named(Def::Prelude("List"), args) => match args.as_slice() {
            [item] => ValTy::List(Box::new(walk(ids, item, params, depth + 1))),
            _ => ValTy::Other(format!("{t:?}")),
        },
        Ty::Named(def, args) => match named(ids, def) {
            Some(ty) => ValTy::Named {
                ty,
                args: all(args),
            },
            None => ValTy::Other(format!("{t:?}")),
        },
        Ty::Unknown | Ty::Fn(..) | Ty::Var(_) => ValTy::Other(format!("{t:?}")),
    }
}

fn prim(p: Prim) -> ValTy {
    match p {
        Prim::Int => ValTy::Int(IntTy::Int),
        Prim::Int8 => ValTy::Int(IntTy::Int8),
        Prim::Int16 => ValTy::Int(IntTy::Int16),
        Prim::Int32 => ValTy::Int(IntTy::Int32),
        Prim::UInt8 => ValTy::Int(IntTy::UInt8),
        Prim::UInt16 => ValTy::Int(IntTy::UInt16),
        Prim::UInt32 => ValTy::Int(IntTy::UInt32),
        Prim::UInt64 => ValTy::Int(IntTy::UInt64),
        Prim::Float => ValTy::Float(FloatTy::Float),
        Prim::Float32 => ValTy::Float(FloatTy::Float32),
        Prim::Bool => ValTy::Bool,
        Prim::String => ValTy::Str,
        Prim::Bytes => ValTy::Other("Bytes".into()),
    }
}

/// The program type `def` names, when it has a body.
fn named(ids: &Ids, def: &Def) -> Option<ir::TypeId> {
    match def {
        Def::Pkg { module, name } => ids.types.get(&(*module, name.to_string())).copied(),
        Def::Prelude(n) => ids.prelude.get(n).copied(),
        Def::Std(m, n) => ids.std.get(&(*m, (*n).to_string())).copied(),
    }
}
