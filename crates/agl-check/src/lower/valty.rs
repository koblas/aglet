//! The checker's types as the compiled backend reads them (design 707):
//! [`ir::ValTy`], recorded beside the untyped IR. Whatever has no form
//! there is [`ir::ValTy::Other`], which the backend refuses.

use super::Ids;
use crate::types::{Def, Env, Mode, ParamId, Prim, Ty};
use agl_ir::{self as ir, FloatTy, IntTy, ValTy};

/// The deepest type converted; deeper is [`ValTy::Other`].
const MAX_DEPTH: usize = 256;

/// Type `t` as a [`ValTy`]; a type parameter in `params` is
/// [`ValTy::Param`] of its position, any other is [`ValTy::Other`]. A
/// refinement is its base type (DOC-SPEC 4).
pub(super) fn val_ty(ids: &Ids, env: &Env<'_>, t: &Ty, params: &[ParamId]) -> ValTy {
    walk(&Cx { ids, env }, t, params, 0)
}

struct Cx<'a, 'e> {
    ids: &'a Ids,
    env: &'a Env<'e>,
}

/// The [`ValTy::Other`] of a value lowering does not type.
pub(super) fn untyped() -> ValTy {
    ValTy::Other("a value lowering does not type".into())
}

fn walk(ids: &Cx<'_, '_>, t: &Ty, params: &[ParamId], depth: usize) -> ValTy {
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
            .map_or_else(|| other(t), ValTy::Param),
        // A capability member is the scope it came from, as `io.console`
        // is: BK-31's `Io` token, its members told apart by name (#730).
        Ty::Named(Def::Prelude(n), _) if crate::types::is_io_member(n) => ValTy::Io,
        // A `rand.Secure` is the `Rand` it was built from (design 736).
        Ty::Named(Def::Std("rand", "Secure"), _) => ValTy::Io,
        // A group opened through a capability type is that type's record,
        // its scope the group's.
        Ty::Named(Def::Prelude("Group"), args) => match args.as_slice() {
            [x] if ids.env.capability_type(x) => walk(ids, x, params, depth + 1),
            _ => ValTy::Group,
        },
        Ty::Named(Def::Prelude("Test"), _) => ValTy::Test,
        Ty::Named(
            d @ (Def::Prelude("Task" | "Sender" | "Receiver") | Def::Std("task", "Locked")),
            args,
        ) => match (d, args.as_slice()) {
            (Def::Prelude("Task"), [x]) => ValTy::Task(Box::new(walk(ids, x, params, depth + 1))),
            (Def::Prelude("Sender"), [x]) => {
                ValTy::Sender(Box::new(walk(ids, x, params, depth + 1)))
            }
            (Def::Prelude("Receiver"), [x]) => {
                ValTy::Receiver(Box::new(walk(ids, x, params, depth + 1)))
            }
            (Def::Std(..), [x]) => ValTy::Locked(Box::new(walk(ids, x, params, depth + 1))),
            _ => other(t),
        },
        Ty::Named(Def::Std("time", "Instant"), _) => ValTy::Instant,
        Ty::Named(Def::Std("time", "Duration"), _) => ValTy::Duration,
        Ty::Named(Def::Std("rand", "Seeded"), _) => ValTy::Seeded,
        Ty::Named(Def::Std("stream", "Reader"), _) => ValTy::Reader,
        Ty::Named(Def::Std("stream", "Writer"), _) => ValTy::Writer,
        Ty::Named(Def::Std("stream", "Memory"), _) => ValTy::Memory,
        Ty::Named(Def::Std("net", "Listener"), _) => ValTy::Listener,
        Ty::Named(Def::Std("net", "Conn"), _) => ValTy::Conn,
        // `Natural`, `Positive` and `Byte` refine `Int`.
        Ty::Named(Def::Prelude(n), _) if crate::std_lib::PRELUDE_REFINEMENTS.contains(n) => {
            ValTy::Int(IntTy::Int)
        }
        Ty::Named(Def::Prelude(c @ ("List" | "Set" | "Seq" | "Map")), args) => {
            let one = |x: &Ty| Box::new(walk(ids, x, params, depth + 1));
            match (*c, args.as_slice()) {
                ("List", [item]) => ValTy::List(one(item)),
                ("Set", [item]) => ValTy::Set(one(item)),
                ("Seq", [item]) => ValTy::Seq(one(item)),
                ("Map", [k, v]) => ValTy::Map(one(k), one(v)),
                _ => other(t),
            }
        }
        Ty::Fn(ps, ret) => ValTy::Fn(
            ps.iter()
                .map(|(m, p)| (ir_mode(*m), walk(ids, p, params, depth + 1)))
                .collect(),
            Box::new(walk(ids, ret, params, depth + 1)),
        ),
        // A package refinement, `net.Port` (design 736) or `http.Status`
        // (design 799).
        Ty::Named(Def::Pkg { .. } | Def::Std("net", "Port") | Def::Std("http", "Status"), _)
            if ids.env.refinement_base(t).is_some() =>
        {
            match ids.env.refinement_base(t) {
                Some(base) => walk(ids, &base, params, depth + 1),
                None => other(t),
            }
        }
        Ty::Named(def, args) => match named(ids.ids, def) {
            Some(ty) => ValTy::Named {
                ty,
                args: all(args),
            },
            None => other(t),
        },
        Ty::Unknown | Ty::Var(_) => other(t),
    }
}

/// The IR's form of parameter mode `m`.
pub(super) fn ir_mode(m: Mode) -> ir::Mode {
    match m {
        Mode::Read => ir::Mode::Read,
        Mode::Mut => ir::Mode::Mut,
        Mode::Take => ir::Mode::Take,
    }
}

/// The [`ValTy::Other`] of `t`, which a refusal names as a program
/// writes it, never in the compiler's debug form (#730).
fn other(t: &Ty) -> ValTy {
    ValTy::Other(crate::types::plain(t))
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
        Prim::Char => ValTy::Char,
        Prim::String => ValTy::Str,
        Prim::Bytes => ValTy::Bytes,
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
