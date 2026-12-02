//! The type model (spec section 4) and the inference table of one body.
//!
//! Every function that walks a type is bounded by [`MAX_DEPTH`]: types
//! built by inference can nest as deep as the program has statements, so
//! a walk past the bound gives up with the permissive answer.

use std::fmt::Write as _;
use std::rc::Rc;

/// How deep a walk over one type goes before it gives up.
pub(crate) const MAX_DEPTH: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Prim {
    Int,
    Int8,
    Int16,
    Int32,
    UInt8,
    UInt16,
    UInt32,
    UInt64,
    Float,
    Float32,
    Bool,
    String,
    Bytes,
}

impl Prim {
    pub(crate) fn from_name(name: &str) -> Option<Prim> {
        Some(match name {
            "Int" => Prim::Int,
            "Int8" => Prim::Int8,
            "Int16" => Prim::Int16,
            "Int32" => Prim::Int32,
            "UInt8" => Prim::UInt8,
            "UInt16" => Prim::UInt16,
            "UInt32" => Prim::UInt32,
            "UInt64" => Prim::UInt64,
            "Float" => Prim::Float,
            "Float32" => Prim::Float32,
            "Bool" => Prim::Bool,
            "String" => Prim::String,
            "Bytes" => Prim::Bytes,
            _ => return None,
        })
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Prim::Int => "Int",
            Prim::Int8 => "Int8",
            Prim::Int16 => "Int16",
            Prim::Int32 => "Int32",
            Prim::UInt8 => "UInt8",
            Prim::UInt16 => "UInt16",
            Prim::UInt32 => "UInt32",
            Prim::UInt64 => "UInt64",
            Prim::Float => "Float",
            Prim::Float32 => "Float32",
            Prim::Bool => "Bool",
            Prim::String => "String",
            Prim::Bytes => "Bytes",
        }
    }

    /// The inclusive range of an integer type.
    pub(crate) fn int_range(self) -> Option<(i128, i128)> {
        Some(match self {
            Prim::Int => (i64::MIN as i128, i64::MAX as i128),
            Prim::Int8 => (i8::MIN as i128, i8::MAX as i128),
            Prim::Int16 => (i16::MIN as i128, i16::MAX as i128),
            Prim::Int32 => (i32::MIN as i128, i32::MAX as i128),
            Prim::UInt8 => (0, u8::MAX as i128),
            Prim::UInt16 => (0, u16::MAX as i128),
            Prim::UInt32 => (0, u32::MAX as i128),
            Prim::UInt64 => (0, u64::MAX as i128),
            _ => return None,
        })
    }

    pub(crate) fn is_int(self) -> bool {
        self.int_range().is_some()
    }

    pub(crate) fn is_float(self) -> bool {
        matches!(self, Prim::Float | Prim::Float32)
    }
}

/// Where a nominal type is declared.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Def {
    /// A prelude type that is not a [`Prim`]: `Option`, `List`, `Io`, …
    Prelude(&'static str),
    /// A type of a package module.
    Pkg { module: usize, name: Rc<str> },
    /// A std type named in an annotation, as `json.Value`.
    Std(&'static str, &'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Mode {
    Read,
    Mut,
    Take,
}

impl Mode {
    pub(crate) fn marker(self) -> &'static str {
        match self {
            Mode::Read => "",
            Mode::Mut => "mut ",
            Mode::Take => "take ",
        }
    }
}

/// A type parameter: the item that declares it and its position.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ParamId {
    pub(crate) unit: usize,
    pub(crate) owner: u32,
    pub(crate) index: usize,
    pub(crate) name: Rc<str>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Ty {
    /// Not modelled, or not resolved: compatible with everything, and
    /// never the subject of a diagnostic.
    Unknown,
    Never,
    Unit,
    Prim(Prim),
    Named(Def, Vec<Ty>),
    Tuple(Vec<Ty>),
    Fn(Vec<(Mode, Ty)>, Box<Ty>),
    /// An error union: flattened, deduplicated and sorted by name.
    Union(Vec<Ty>),
    Param(ParamId),
    Var(u32),
}

impl Ty {
    pub(crate) fn prelude(name: &'static str, args: Vec<Ty>) -> Ty {
        Ty::Named(Def::Prelude(name), args)
    }

    /// The members of an error type: a union's, or the type itself.
    pub(crate) fn members(&self) -> Vec<Ty> {
        match self {
            Ty::Union(m) => m.clone(),
            t => vec![t.clone()],
        }
    }

    /// Builds a union from members: flattened, deduplicated, sorted by
    /// their display (IMP-10). One member is that member.
    pub(crate) fn union(members: Vec<Ty>) -> Ty {
        let mut flat: Vec<Ty> = Vec::new();
        for m in members {
            for x in m.members() {
                if !flat.contains(&x) {
                    flat.push(x);
                }
            }
        }
        flat.sort_by_key(plain);
        if flat.len() == 1 {
            flat.pop().unwrap_or(Ty::Unknown)
        } else {
            Ty::Union(flat)
        }
    }
}

/// A type's display with no inference table: variables print as `_`.
pub(crate) fn plain(t: &Ty) -> String {
    let mut s = String::new();
    write_ty(&mut s, t, &|_| None, &|d| def_name(d), 0);
    s
}

pub(crate) fn def_name(d: &Def) -> String {
    match d {
        Def::Prelude(n) => (*n).to_string(),
        Def::Pkg { name, .. } => name.to_string(),
        Def::Std(m, n) => format!("{m}.{n}"),
    }
}

/// Writes `t`, resolving variables through `var` and naming definitions
/// through `name`.
pub(crate) fn write_ty(
    out: &mut String,
    t: &Ty,
    var: &dyn Fn(u32) -> Option<Ty>,
    name: &dyn Fn(&Def) -> String,
    depth: usize,
) {
    if depth > MAX_DEPTH {
        out.push('…');
        return;
    }
    let list = |out: &mut String, ts: &[Ty], sep: &str| {
        for (i, x) in ts.iter().enumerate() {
            if i > 0 {
                out.push_str(sep);
            }
            write_ty(out, x, var, name, depth + 1);
        }
    };
    match t {
        Ty::Unknown => out.push('_'),
        Ty::Never => out.push_str("Never"),
        Ty::Unit => out.push_str("()"),
        Ty::Prim(p) => out.push_str(p.name()),
        Ty::Named(d, args) => {
            out.push_str(&name(d));
            if !args.is_empty() {
                out.push('<');
                list(out, args, ", ");
                out.push('>');
            }
        }
        Ty::Tuple(ts) => {
            out.push('(');
            list(out, ts, ", ");
            out.push(')');
        }
        Ty::Fn(ps, r) => {
            out.push_str("fn(");
            for (i, (m, p)) in ps.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(m.marker());
                write_ty(out, p, var, name, depth + 1);
            }
            out.push_str(") -> ");
            write_ty(out, r, var, name, depth + 1);
        }
        Ty::Union(ms) => list(out, ms, " | "),
        Ty::Param(p) => out.push_str(&p.name),
        Ty::Var(v) => match var(*v) {
            Some(x) => write_ty(out, &x, var, name, depth + 1),
            None => out.push('_'),
        },
    }
}

/// What an inference variable stands for until it is bound.
#[derive(Clone, Debug)]
pub(crate) enum Origin {
    /// `[]`: reported by E0210 when left unbound at a `let`.
    EmptyList,
    /// `None`: reported by E0210 when left unbound at a `let`.
    NoneValue,
    /// Integer literals that must share one type: each one's magnitude
    /// (`None` above u64), whether a `-` is written on it, and its span.
    IntLit(Vec<Lit>),
    /// Float literals that must share one type: each one's value and span.
    FloatLit(Vec<(f64, agl_syntax::Span)>),
    /// A type parameter of a constructor or a generic function.
    Param,
}

/// One integer literal.
#[derive(Clone, Debug)]
pub(crate) struct Lit {
    pub(crate) value: Option<u64>,
    pub(crate) negative: bool,
    pub(crate) span: agl_syntax::Span,
}

impl Lit {
    /// The literal's value with its sign, if it fits an `i128`.
    pub(crate) fn signed(&self) -> Option<i128> {
        let v = i128::from(self.value?);
        Some(if self.negative { -v } else { v })
    }
}

impl Origin {
    pub(crate) fn is_literal(&self) -> bool {
        matches!(self, Origin::IntLit(_) | Origin::FloatLit(_))
    }
}

/// One body's inference variables, as a union-find table.
#[derive(Default)]
pub(crate) struct Table {
    vars: Vec<(Option<Ty>, Origin)>,
    /// Bindings made since the last [`Table::mark`], for rollback.
    log: Vec<u32>,
}

impl Table {
    pub(crate) fn fresh(&mut self, origin: Origin) -> Ty {
        let v = u32::try_from(self.vars.len()).unwrap_or(u32::MAX);
        self.vars.push((None, origin));
        Ty::Var(v)
    }

    pub(crate) fn origin(&self, v: u32) -> Option<&Origin> {
        self.vars.get(v as usize).map(|(_, o)| o)
    }

    pub(crate) fn origin_mut(&mut self, v: u32) -> Option<&mut Origin> {
        self.vars.get_mut(v as usize).map(|(_, o)| o)
    }

    pub(crate) fn binding(&self, v: u32) -> Option<Ty> {
        self.vars.get(v as usize).and_then(|(b, _)| b.clone())
    }

    pub(crate) fn bind(&mut self, v: u32, t: Ty) {
        if let Some(slot) = self.vars.get_mut(v as usize) {
            slot.0 = Some(t);
            self.log.push(v);
        }
    }

    /// Follows bound variables at the top of `t`, without copying.
    pub(crate) fn walk<'t>(&'t self, t: &'t Ty) -> &'t Ty {
        let mut t = t;
        for _ in 0..=self.vars.len() {
            match t {
                Ty::Var(v) => match self.vars.get(*v as usize).and_then(|(b, _)| b.as_ref()) {
                    Some(b) => t = b,
                    None => return t,
                },
                other => return other,
            }
        }
        &Ty::Unknown
    }

    /// Follows bound variables at the top of `t`.
    pub(crate) fn shallow(&self, t: &Ty) -> Ty {
        self.walk(t).clone()
    }

    /// Resolves every bound variable in `t`. Unbound ones stay.
    pub(crate) fn resolve(&self, t: &Ty) -> Ty {
        self.resolve_at(t, 0)
    }

    fn resolve_at(&self, t: &Ty, depth: usize) -> Ty {
        if depth > MAX_DEPTH {
            return Ty::Unknown;
        }
        let r = |x: &Ty| self.resolve_at(x, depth + 1);
        match self.walk(t) {
            Ty::Named(d, args) => Ty::Named(d.clone(), args.iter().map(r).collect()),
            Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(r).collect()),
            Ty::Fn(ps, ret) => Ty::Fn(
                ps.iter().map(|(m, p)| (*m, r(p))).collect(),
                Box::new(r(&ret)),
            ),
            Ty::Union(ms) => Ty::union(ms.iter().map(r).collect()),
            other => other.clone(),
        }
    }

    /// The unbound variables of `t`.
    pub(crate) fn free_vars(&self, t: &Ty, out: &mut Vec<u32>) {
        self.free_at(t, out, 0);
    }

    fn free_at(&self, t: &Ty, out: &mut Vec<u32>, depth: usize) {
        if depth > MAX_DEPTH {
            return;
        }
        match self.walk(t) {
            Ty::Var(v) => {
                if !out.contains(v) {
                    out.push(*v);
                }
            }
            Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => {
                for x in ts {
                    self.free_at(x, out, depth + 1);
                }
            }
            Ty::Fn(ps, r) => {
                for (_, p) in ps {
                    self.free_at(p, out, depth + 1);
                }
                self.free_at(r, out, depth + 1);
            }
            _ => {}
        }
    }

    /// Resolves `t`, turning every unbound variable into `Unknown`.
    pub(crate) fn settle(&self, t: &Ty) -> Ty {
        settle_vars(&self.resolve(t), 0)
    }

    pub(crate) fn mark(&mut self) -> usize {
        self.log.len()
    }

    /// Unbinds everything bound since `mark`.
    pub(crate) fn rollback(&mut self, mark: usize) {
        while self.log.len() > mark {
            if let Some(v) = self.log.pop()
                && let Some(slot) = self.vars.get_mut(v as usize)
            {
                slot.0 = None;
            }
        }
    }

    pub(crate) fn display(&self, t: &Ty, name: &dyn Fn(&Def) -> String) -> String {
        let mut s = String::new();
        let var = |v: u32| match self.binding(v) {
            Some(b) => Some(b),
            None => match self.origin(v) {
                Some(Origin::IntLit(_)) => Some(Ty::Prim(Prim::Int)),
                Some(Origin::FloatLit(_)) => Some(Ty::Prim(Prim::Float)),
                _ => None,
            },
        };
        write_ty(&mut s, t, &var, name, 0);
        s
    }
}

fn settle_vars(t: &Ty, depth: usize) -> Ty {
    if depth > MAX_DEPTH {
        return Ty::Unknown;
    }
    let s = |x: &Ty| settle_vars(x, depth + 1);
    match t {
        Ty::Var(_) => Ty::Unknown,
        Ty::Named(d, args) => Ty::Named(d.clone(), args.iter().map(s).collect()),
        Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(s).collect()),
        Ty::Fn(ps, r) => Ty::Fn(ps.iter().map(|(m, p)| (*m, s(p))).collect(), Box::new(s(r))),
        Ty::Union(ms) => Ty::Union(ms.iter().map(s).collect()),
        other => other.clone(),
    }
}

/// Replaces type parameters by the types `map` gives for them.
pub(crate) fn subst(t: &Ty, map: &dyn Fn(&ParamId) -> Option<Ty>, depth: usize) -> Ty {
    if depth > MAX_DEPTH {
        return Ty::Unknown;
    }
    let s = |x: &Ty| subst(x, map, depth + 1);
    match t {
        Ty::Param(p) => map(p).unwrap_or_else(|| t.clone()),
        Ty::Named(d, args) => Ty::Named(d.clone(), args.iter().map(s).collect()),
        Ty::Tuple(ts) => Ty::Tuple(ts.iter().map(s).collect()),
        Ty::Fn(ps, r) => Ty::Fn(ps.iter().map(|(m, p)| (*m, s(p))).collect(), Box::new(s(r))),
        Ty::Union(ms) => Ty::union(ms.iter().map(s).collect()),
        other => other.clone(),
    }
}

/// The answer of a three-way question about a type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tri {
    Yes,
    No,
    Unknown,
}

/// Joins names for a message: "`A`", "`A` and `B`", "`A`, `B` and `C`".
pub(crate) fn join_names(names: &[String]) -> String {
    let mut s = String::new();
    for (i, n) in names.iter().enumerate() {
        if i > 0 {
            s.push_str(if i + 1 == names.len() { " and " } else { ", " });
        }
        let _ = write!(s, "`{n}`");
    }
    s
}
