//! The type model (spec section 4) and the inference table of one body.
//!
//! Every function that walks a type is bounded by [`MAX_DEPTH`]: types
//! built by inference can nest as deep as the program has statements, so
//! a walk past the bound gives up with the permissive answer.

use std::fmt::Write as _;
use std::rc::Rc;

/// How deep a walk over one type goes before it gives up.
/// A chain of refinement bases has its own cap,
/// [`agl_ir::MAX_REFINEMENT_LEVELS`] (DOC-SPEC 12).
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
    Char,
    String,
    Bytes,
}

/// The first and the last code point of a `Char`.
pub(crate) const CODE_POINTS: (i128, i128) = (0, char::MAX as i128);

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
            "Char" => Prim::Char,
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
            Prim::Char => "Char",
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

    /// Whether every value of `self` is a value of the other type `to`, a
    /// different one: `to(value)` is then a conversion that cannot fail
    /// (DOC-SPEC 4, "Lossless conversions"). Between integers that is range
    /// containment; between floats, `Float32` to `Float`. No integer type
    /// converts losslessly to a float one. A `Char` converts to the integer
    /// types that hold every code point, and nothing converts to it.
    pub(crate) fn lossless_to(self, to: Prim) -> bool {
        if self == to {
            return false;
        }
        match (self.int_range(), to.int_range()) {
            (Some((lo, hi)), Some((tlo, thi))) => tlo <= lo && hi <= thi,
            (None, Some((_, max))) => self == Prim::Char && CODE_POINTS.1 <= max,
            _ => self == Prim::Float32 && to == Prim::Float,
        }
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

/// A bound on a type parameter: an interface and its type arguments, as
/// `Into<String>` (spec section 6). The arguments may name the owner's
/// type parameters until a use substitutes them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Bound {
    pub(crate) iface: Def,
    pub(crate) args: Vec<Ty>,
}

impl Bound {
    /// A bound on an interface that takes no type arguments.
    pub(crate) fn bare(iface: Def) -> Bound {
        Bound {
            iface,
            args: Vec::new(),
        }
    }

    /// The bound as a type, for display: `Into<String>`.
    pub(crate) fn as_ty(&self) -> Ty {
        Ty::Named(self.iface.clone(), self.args.clone())
    }

    /// The bound with its arguments' type parameters substituted.
    pub(crate) fn subst(&self, map: &dyn Fn(&ParamId) -> Option<Ty>) -> Bound {
        Bound {
            iface: self.iface.clone(),
            args: self.args.iter().map(|a| subst(a, map, 0)).collect(),
        }
    }
}

/// Whether the type arguments `have` of an implementation or a bound are
/// the arguments `want` a bound asks for: equal, with no subtyping
/// (decision GN-21). `Unknown` only where an undecided part could still
/// make them equal: `Option<_>` is never `String`.
pub(crate) fn args_match(want: &[Ty], have: &[Ty]) -> Tri {
    if want.len() != have.len() {
        return Tri::No;
    }
    all_match(want.iter().zip(have), 0)
}

fn all_match<'t>(pairs: impl Iterator<Item = (&'t Ty, &'t Ty)>, depth: usize) -> Tri {
    let mut acc = Tri::Yes;
    for (a, b) in pairs {
        match ty_match(a, b, depth + 1) {
            Tri::No => return Tri::No,
            Tri::Unknown => acc = Tri::Unknown,
            Tri::Yes => {}
        }
    }
    acc
}

fn ty_match(a: &Ty, b: &Ty, depth: usize) -> Tri {
    if a == b {
        return Tri::Yes;
    }
    if depth > MAX_DEPTH {
        return Tri::Unknown;
    }
    match (a, b) {
        (Ty::Unknown | Ty::Var(_), _) | (_, Ty::Unknown | Ty::Var(_)) => Tri::Unknown,
        (Ty::Named(d, x), Ty::Named(e, y)) if d == e && x.len() == y.len() => {
            all_match(x.iter().zip(y), depth)
        }
        (Ty::Tuple(x), Ty::Tuple(y)) if x.len() == y.len() => all_match(x.iter().zip(y), depth),
        (Ty::Fn(xp, xr), Ty::Fn(yp, yr)) if xp.len() == yp.len() => {
            if xp.iter().zip(yp).any(|((m, _), (n, _))| m != n) {
                return Tri::No;
            }
            let params = xp.iter().map(|(_, t)| t).zip(yp.iter().map(|(_, t)| t));
            all_match(params.chain(std::iter::once((&**xr, &**yr))), depth)
        }
        // A union's members are a set: undecided members may still match.
        (Ty::Union(_), _) | (_, Ty::Union(_)) if undecided(a, 0) || undecided(b, 0) => Tri::Unknown,
        _ => Tri::No,
    }
}

/// Whether `t` holds `Unknown` or an inference variable.
fn undecided(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Unknown | Ty::Var(_) => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| undecided(x, depth + 1)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, x)| undecided(x, depth + 1)) || undecided(r, depth + 1),
        _ => false,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Origin {
    /// `[]`: reported by E0210 when left unbound at a `let`.
    EmptyList,
    /// `None`: reported by E0210 when left unbound at a `let`.
    NoneValue,
    /// Integer literals that must share one type ([`Table::lits`]).
    IntLit,
    /// Float literals that must share one type ([`Table::lits`]).
    FloatLit,
    /// A type parameter of a constructor or a generic function.
    Param,
}

impl Origin {
    pub(crate) fn is_literal(self) -> bool {
        matches!(self, Origin::IntLit | Origin::FloatLit)
    }
}

/// A literal's value.
#[derive(Clone, Copy, Debug)]
pub(crate) enum LitValue {
    /// An integer's magnitude, `None` above u64.
    Int(Option<u64>),
    /// A float's value, and its text read once as a `Float32` (SR-20).
    Float(f64, f32),
}

/// One number literal governed by a literal variable.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Lit {
    pub(crate) value: LitValue,
    /// A `-` is written directly on it.
    pub(crate) negative: bool,
    pub(crate) span: agl_syntax::Span,
}

impl Lit {
    /// An integer literal's value with its sign.
    pub(crate) fn signed(&self) -> Option<i128> {
        let LitValue::Int(Some(v)) = self.value else {
            return None;
        };
        let v = i128::from(v);
        Some(if self.negative { -v } else { v })
    }
}

/// One undoable change to the table.
enum Undo {
    Bind(u32),
    /// The last `count` literals of `into` came from `from`.
    Merge {
        from: u32,
        into: u32,
        count: usize,
    },
}

/// The inference variables of one file, as a union-find table. Each
/// variable's literals live beside it, so binding a literal variable
/// checks every literal it governs.
#[derive(Default)]
pub(crate) struct Table {
    vars: Vec<(Option<Ty>, Origin)>,
    lits: Vec<Vec<Lit>>,
    /// Changes since the last [`Table::mark`], for rollback.
    log: Vec<Undo>,
}

impl Table {
    pub(crate) fn fresh(&mut self, origin: Origin) -> Ty {
        let v = u32::try_from(self.vars.len()).unwrap_or(u32::MAX);
        self.vars.push((None, origin));
        self.lits.push(Vec::new());
        Ty::Var(v)
    }

    /// A literal variable governing one literal.
    pub(crate) fn literal(&mut self, lit: Lit) -> u32 {
        let origin = match lit.value {
            LitValue::Int(_) => Origin::IntLit,
            LitValue::Float(..) => Origin::FloatLit,
        };
        let v = u32::try_from(self.vars.len()).unwrap_or(u32::MAX);
        self.vars.push((None, origin));
        self.lits.push(vec![lit]);
        v
    }

    pub(crate) fn origin(&self, v: u32) -> Option<Origin> {
        self.vars.get(v as usize).map(|(_, o)| *o)
    }

    pub(crate) fn is_literal(&self, v: u32) -> bool {
        self.origin(v).is_some_and(Origin::is_literal)
    }

    /// The literals a literal variable governs.
    pub(crate) fn lits(&self, v: u32) -> &[Lit] {
        self.lits
            .get(v as usize)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// The type an undecided literal variable defaults to (decision T-4).
    pub(crate) fn literal_default(&self, v: u32) -> Option<Ty> {
        match self.origin(v)? {
            Origin::IntLit => Some(Ty::Prim(Prim::Int)),
            Origin::FloatLit => Some(Ty::Prim(Prim::Float)),
            _ => None,
        }
    }

    pub(crate) fn binding(&self, v: u32) -> Option<Ty> {
        self.vars.get(v as usize).and_then(|(b, _)| b.clone())
    }

    pub(crate) fn bind(&mut self, v: u32, t: Ty) {
        if let Some(slot) = self.vars.get_mut(v as usize) {
            slot.0 = Some(t);
            self.log.push(Undo::Bind(v));
        }
    }

    /// Joins two unbound literal variables of one kind: the smaller one's
    /// literals move to the larger, and the smaller is bound to it, so
    /// joining n literals one by one costs O(n log n).
    pub(crate) fn merge_literals(&mut self, a: u32, b: u32) {
        let (la, lb) = (self.lits(a).len(), self.lits(b).len());
        let (from, into) = if la <= lb { (a, b) } else { (b, a) };
        let moved = self
            .lits
            .get_mut(from as usize)
            .map(std::mem::take)
            .unwrap_or_default();
        let count = moved.len();
        if let Some(l) = self.lits.get_mut(into as usize) {
            l.extend(moved);
        }
        self.log.push(Undo::Merge { from, into, count });
        self.bind(from, Ty::Var(into));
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

    /// Whether `t`, its bound variables followed, holds `Unknown`, and if
    /// not, whether it holds an unbound variable, without copying it. Past
    /// [`MAX_DEPTH`] it counts as holding `Unknown`, as [`has_unknown`]
    /// does.
    pub(crate) fn unknown_or_open(&self, t: &Ty) -> (bool, bool) {
        let mut open = false;
        let mut work: Vec<(&Ty, usize)> = vec![(t, 0)];
        while let Some((t, depth)) = work.pop() {
            if depth > MAX_DEPTH {
                return (true, open);
            }
            match self.walk(t) {
                Ty::Unknown => return (true, open),
                Ty::Var(_) => open = true,
                Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                    work.extend(a.iter().map(|x| (x, depth + 1)));
                }
                Ty::Fn(ps, r) => {
                    work.extend(ps.iter().map(|(_, x)| (x, depth + 1)));
                    work.push((r, depth + 1));
                }
                _ => {}
            }
        }
        (false, open)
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
                Box::new(r(ret)),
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

    /// Undoes every binding and literal merge made since `mark`.
    pub(crate) fn rollback(&mut self, mark: usize) {
        while self.log.len() > mark {
            match self.log.pop() {
                Some(Undo::Bind(v)) => {
                    if let Some(slot) = self.vars.get_mut(v as usize) {
                        slot.0 = None;
                    }
                }
                Some(Undo::Merge { from, into, count }) => {
                    let back = match self.lits.get_mut(into as usize) {
                        Some(l) => l.split_off(l.len().saturating_sub(count)),
                        None => Vec::new(),
                    };
                    if let Some(l) = self.lits.get_mut(from as usize) {
                        *l = back;
                    }
                }
                None => {}
            }
        }
    }

    pub(crate) fn display(&self, t: &Ty, name: &dyn Fn(&Def) -> String) -> String {
        let mut s = String::new();
        let var = |v: u32| self.binding(v).or_else(|| self.literal_default(v));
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

/// The first type parameter inside `t` that `want` accepts.
pub(crate) fn find_param(t: &Ty, depth: usize, want: &dyn Fn(&ParamId) -> bool) -> Option<ParamId> {
    if depth > MAX_DEPTH {
        return None;
    }
    match t {
        Ty::Param(p) => want(p).then(|| p.clone()),
        Ty::Named(_, args) | Ty::Tuple(args) | Ty::Union(args) => {
            args.iter().find_map(|a| find_param(a, depth + 1, want))
        }
        Ty::Fn(ps, r) => ps
            .iter()
            .find_map(|(_, a)| find_param(a, depth + 1, want))
            .or_else(|| find_param(r, depth + 1, want)),
        _ => None,
    }
}

/// Whether `f` accepts a part of `t`, `t` itself included, given the part
/// and how deeply it nests in `t` (`t` is at `depth`).
pub(crate) fn any_sub(t: &Ty, depth: usize, f: &dyn Fn(&Ty, usize) -> bool) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    if f(t, depth) {
        return true;
    }
    match t {
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => a.iter().any(|x| any_sub(x, depth + 1, f)),
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| any_sub(x, depth + 1, f)) || any_sub(r, depth + 1, f)
        }
        _ => false,
    }
}

/// Whether `t` holds an `Unknown`: a part that did not resolve, which has
/// its own diagnostic.
pub(crate) fn has_unknown(t: &Ty, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Unknown => true,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| has_unknown(x, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| has_unknown(x, depth + 1)) || has_unknown(r, depth + 1)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agl_syntax::Span;

    fn int(v: u64) -> Lit {
        Lit {
            value: LitValue::Int(Some(v)),
            negative: false,
            span: Span::new(0, 1),
        }
    }

    /// `any_sub` sees every part, the function type's result included,
    /// at its nesting depth.
    #[test]
    fn test_any_sub_visits_parts_at_their_depth() {
        let list = |t: Ty| Ty::prelude("List", vec![t]);
        let t = Ty::Fn(
            vec![(Mode::Read, Ty::Unit)],
            Box::new(list(list(Ty::Prim(Prim::Bool)))),
        );
        let bool_at = |want: usize| any_sub(&t, 0, &|s, d| *s == Ty::Prim(Prim::Bool) && d == want);
        assert!(bool_at(3));
        assert!(!bool_at(2));
        assert!(any_sub(&t, 0, &|_, d| d > 2));
        assert!(!any_sub(&t, 0, &|_, d| d > 3));
    }

    /// The pairs of DOC-SPEC 4's "Lossless conversions" table, and no
    /// others.
    #[test]
    fn test_lossless_pairs_are_the_spec_table() {
        use Prim::*;
        let table = [
            (Int8, vec![Int16, Int32, Int]),
            (Int16, vec![Int32, Int]),
            (Int32, vec![Int]),
            (Int, vec![]),
            (UInt8, vec![UInt16, UInt32, UInt64, Int16, Int32, Int]),
            (UInt16, vec![UInt32, UInt64, Int32, Int]),
            (UInt32, vec![UInt64, Int]),
            (UInt64, vec![]),
            (Float32, vec![Float]),
            (Float, vec![]),
            (Char, vec![Int, UInt32, Int32, UInt64]),
        ];
        let all = [
            Int8, Int16, Int32, Int, UInt8, UInt16, UInt32, UInt64, Float32, Float, Char,
        ];
        for (from, tos) in &table {
            for to in all {
                assert_eq!(
                    from.lossless_to(to),
                    tos.contains(&to),
                    "{} to {}",
                    from.name(),
                    to.name()
                );
            }
        }
    }

    #[test]
    fn rollback_undoes_bindings_and_literal_merges() {
        let mut t = Table::default();
        let a = t.literal(int(1));
        let b = t.literal(int(2));
        let c = t.literal(int(3));
        t.merge_literals(a, b);
        let mark = t.mark();
        t.merge_literals(c, b);
        let v = t.fresh(Origin::Param);
        if let Ty::Var(v) = v {
            t.bind(v, Ty::Prim(Prim::Int));
        }
        assert_eq!(t.lits(b).len(), 3);
        t.rollback(mark);
        assert_eq!(t.lits(b).len(), 2);
        assert_eq!(t.lits(c).len(), 1);
        assert!(t.binding(c).is_none());
        assert_eq!(*t.walk(&Ty::Var(a)), Ty::Var(b));
    }

    #[test]
    fn merging_moves_the_smaller_list() {
        let mut t = Table::default();
        let big = t.literal(int(1));
        for i in 0..4 {
            let x = t.literal(int(i));
            t.merge_literals(x, big);
        }
        let small = t.literal(int(9));
        t.merge_literals(big, small);
        // `small` had fewer literals, so it moved into `big`.
        assert_eq!(t.lits(big).len(), 6);
        assert!(t.lits(small).is_empty());
    }

    #[test]
    fn deep_types_stop_at_the_bound() {
        let mut deep = Ty::Prim(Prim::Int);
        for _ in 0..(MAX_DEPTH * 2) {
            deep = Ty::prelude("Option", vec![deep]);
        }
        let t = Table::default();
        let mut free = Vec::new();
        t.free_vars(&deep, &mut free);
        assert!(free.is_empty());
        assert!(plain(&deep).contains('…'));
        let same = subst(&deep, &|_| None, 0);
        assert_ne!(same, deep, "subst gives up past the bound");
    }

    #[test]
    fn a_union_is_flat_sorted_and_unique() {
        let a = Ty::prelude("B", Vec::new());
        let b = Ty::prelude("A", Vec::new());
        let u = Ty::union(vec![a.clone(), Ty::union(vec![b.clone(), a.clone()])]);
        assert_eq!(u, Ty::Union(vec![b, a.clone()]));
        assert_eq!(Ty::union(vec![a.clone(), a.clone()]), a);
    }
}
