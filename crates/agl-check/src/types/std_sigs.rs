//! The std and prelude signatures of DOC-SPEC 11 and 13 (designs 027 and
//! 036), read from the interface text under `crates/agl-check/std/` and
//! lowered once per check into a table keyed by owner and name. The text's
//! syntax tree is dropped after lowering, so no per-file pass sees it.

use super::env::{Param, Sig};
use super::ty::{Bound, Def, ParamId, Prim, Ty, find_param};
use crate::std_lib;
use crate::syntax::Ast;
use agl_syntax::{Child, Keyword, Punct, SyntaxKind, TokenKind};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The embedded files: the module each one fills (`None` for the prelude's
/// methods), its text, and whether the interpreter runs what it declares;
/// of a run file, all but [`NOT_BUILT`] runs (design 037).
const FILES: &[(Option<&str>, &str, bool)] = &[
    (None, include_str!("../../std/prelude.agli"), true),
    (Some("string"), include_str!("../../std/string.agli"), true),
    (Some("math"), include_str!("../../std/math.agli"), true),
    (Some("bytes"), include_str!("../../std/bytes.agli"), true),
    (Some("list"), include_str!("../../std/list.agli"), true),
    (None, include_str!("../../std/io.agli"), true),
    (Some("time"), include_str!("../../std/time.agli"), true),
    (Some("json"), include_str!("../../std/json.agli"), true),
    (Some("task"), include_str!("../../std/task.agli"), true),
    (Some("stream"), include_str!("../../std/stream.agli"), true),
    (Some("fs"), include_str!("../../std/fs.agli"), true),
    (Some("net"), include_str!("../../std/net.agli"), true),
    (Some("http"), include_str!("../../std/http.agli"), true),
    (Some("proc"), include_str!("../../std/proc.agli"), true),
    (Some("env"), include_str!("../../std/env.agli"), true),
    (
        Some("testing"),
        include_str!("../../std/testing.agli"),
        true,
    ),
    (Some("rand"), include_str!("../../std/rand.agli"), true),
    (
        Some("collections"),
        include_str!("../../std/collections.agli"),
        true,
    ),
    (Some("c"), include_str!("../../std/c.agli"), false),
];

/// The members of the run files the interpreter does not run yet, by
/// owner (design 037): the streaming HTTP calls, provisional in DOC-SPEC
/// 13 (#217).
/// The methods a std type has through an interface's impl line run only
/// where [`IFACE_BUILT`] lists them.
const NOT_BUILT: &[(&str, &[&str])] = &[
    ("http", &["fetch", "upload", "serve_streams"]),
    ("Responder", &["start"]),
];

/// The impl-line methods that run (design 044): those a program can reach.
/// `fs.File` and `stream.Boxed` are only ever held inside a reader or a
/// writer, so theirs never run.
const IFACE_BUILT: &[(&str, &str)] = &[("Reader", "fill"), ("Memory", "fill"), ("Writer", "drain")];

/// The fields of a std record or sum, typed (designs 038 and 064): the
/// checker's model of a std body, and its JSON codec's.
#[derive(Clone, Debug)]
pub(crate) enum StdShape {
    Record(Vec<(String, Ty)>),
    Newtype(Ty),
    /// Each variant's name and fields, in declaration order.
    Sum(Vec<(String, Vec<(String, Ty)>)>),
}

impl StdShape {
    /// The fields of a value built by constructor `ctor`: a record's, a
    /// newtype's one `value`, or the variant's of a sum. Std types with a
    /// body take no type parameters, so nothing is substituted.
    pub(crate) fn ctor_fields(&self, ctor: &str) -> Option<Vec<(String, Ty)>> {
        match self {
            StdShape::Record(fs) => Some(fs.clone()),
            StdShape::Newtype(inner) => Some(vec![("value".to_string(), inner.clone())]),
            StdShape::Sum(vs) => vs.iter().find(|(v, _)| v == ctor).map(|(_, fs)| fs.clone()),
        }
    }
}

/// The body of a std type with one: its module, name and fields
/// (`Record`), or variants (`Sum`), as the embedded text writes them
/// (design 037). Opaque and resource types, and refinements, have none.
#[derive(Clone, Debug)]
pub(crate) struct StdBody {
    pub module: &'static str,
    pub name: String,
    pub shape: agl_ir::Shape,
}

/// Every std type body in the embedded files, in file order.
pub(crate) fn std_bodies() -> Vec<StdBody> {
    let mut out = Vec::new();
    for (module, src, _) in FILES {
        let Some(m) = module else { continue };
        let parsed = agl_syntax::parse_interface(src);
        let ast = Ast {
            src,
            parsed: &parsed,
        };
        let Some(root) = ast.tree().root() else {
            continue;
        };
        let fields = |n: u32| -> Vec<String> {
            ast.nodes(n)
                .filter(|&c| ast.kind(c) == Some(SyntaxKind::Field))
                .filter_map(|c| ast.lower(c).map(|t| ast.text(t).to_string()))
                .collect()
        };
        for item in ast.nodes(root) {
            if ast.kind(item) != Some(SyntaxKind::TypeDecl) {
                continue;
            }
            let Some(name) = ast.upper(item).map(|t| ast.text(t).to_string()) else {
                continue;
            };
            for body in ast.nodes(item) {
                let shape = match ast.kind(body) {
                    Some(SyntaxKind::RecordDef) => agl_ir::Shape::Record(fields(body)),
                    Some(SyntaxKind::NewtypeDef) => agl_ir::Shape::Newtype,
                    Some(SyntaxKind::SumDef) => agl_ir::Shape::Sum(
                        ast.nodes(body)
                            .filter_map(|v| {
                                ast.upper(v).map(|t| agl_ir::Variant {
                                    name: ast.text(t).to_string(),
                                    fields: fields(v),
                                })
                            })
                            .collect(),
                    ),
                    _ => continue,
                };
                out.push(StdBody {
                    module: m,
                    name: name.clone(),
                    shape,
                });
            }
        }
    }
    out
}

/// The `unit` of the type parameters of the first std file; file `i` has
/// `STD_UNIT - i`. Below the prelude's `usize::MAX`, and far above any
/// package unit.
const STD_UNIT: usize = usize::MAX - 1;

/// Whether a type parameter is one of the std signatures'.
pub(crate) fn is_std_param(p: &ParamId) -> bool {
    p.unit <= STD_UNIT && p.unit > STD_UNIT - FILES.len()
}

/// The type whose members a std listing gives: `Int`, `List`, `Fs`,
/// `fs.File`, …
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Owner {
    Prim(Prim),
    Prelude(&'static str),
    /// A std module's type: module, then type.
    Std(&'static str, &'static str),
}

/// The prelude types whose members sections 11 and 13 list, besides the
/// primitives `Int`, `Float`, `String` and `Bytes`, and the capabilities:
/// the containers, and `Ordering`, `Trap` and `Task`.
const PRELUDE_OWNERS: &[&str] = &[
    "List", "Map", "Set", "Option", "Result", "Seq", "Ordering", "Task", "Sender", "Receiver",
    "Trap",
];

/// The prelude type named `name` whose members std lists.
fn prelude_owner(name: &str) -> Option<&'static str> {
    (PRELUDE_OWNERS.iter().chain(std_lib::CAPABILITIES))
        .find(|n| **n == name)
        .copied()
}

/// The type parameter a listing's `C` is, in the file of unit `unit`: the
/// type of the capability the caller passes (spec section 11). No call
/// writes it, so its owner is no node.
const CALLER_OWNER: u32 = u32::MAX;

/// A `C`, as [`is_caller`] tells one: what a fact about a capability
/// given through a group names.
pub(crate) fn caller_param() -> ParamId {
    ParamId {
        unit: STD_UNIT,
        owner: CALLER_OWNER,
        index: 0,
        name: Rc::from(std_lib::CALLER),
    }
}

/// Whether `p` is a std listing's `C`.
pub(crate) fn is_caller(p: &ParamId) -> bool {
    p.owner == CALLER_OWNER && is_std_param(p)
}

impl Owner {
    /// The owner of the members of `Io`, `TaskScope` and every capability
    /// type.
    pub(crate) const CALLER: Owner = Owner::Prelude(std_lib::CALLER);

    /// The owner of `t`'s std members: its head, when DOC-SPEC 4 or 13
    /// lists it (every number type, `String`, `Bytes`, the containers).
    /// A refinement is not an owner; its base is (`Env::method_of`).
    pub(crate) fn of(t: &Ty) -> Option<Owner> {
        match t {
            Ty::Prim(p) if *p != Prim::Bool => Some(Owner::Prim(*p)),
            Ty::Named(Def::Prelude(std_lib::CALLER), _) => Some(Owner::CALLER),
            Ty::Named(Def::Prelude(n), _) => prelude_owner(n).map(Owner::Prelude),
            Ty::Named(Def::Std(m, n), _) => Some(Owner::Std(m, n)),
            _ => None,
        }
    }

    /// The owner a type name in a path names: `Int` in `Int.parse`, and
    /// `Bool`, which has no members but is closed to them (decision SB-1).
    pub(crate) fn named(name: &str) -> Option<Owner> {
        match Prim::from_name(name) {
            Some(p) => Some(Owner::Prim(p)),
            None => prelude_owner(name).map(Owner::Prelude),
        }
    }

    /// The owner's name, as a member line writes it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Owner::Prim(p) => p.name(),
            Owner::Prelude(n) | Owner::Std(_, n) => n,
        }
    }

    /// The owner as a type, with fresh-able parameters: `List<T>` is
    /// `List` with no arguments; only its head matters to a lookup.
    pub(crate) fn ty(self) -> Ty {
        match self {
            Owner::Prim(p) => Ty::Prim(p),
            Owner::Prelude(n) => Ty::prelude(n, Vec::new()),
            Owner::Std(m, n) => Ty::Named(Def::Std(m, n), Vec::new()),
        }
    }
}

/// The std members that sort or search, each with the type parameter whose
/// `Ord` they use (design 034, decision DI-2): owner, member, parameter.
/// The listing cannot mark them: a method line names its owner without the
/// bound.
const ORDERS: &[(&str, &str, &str)] = &[
    ("List", "sort", "T"),
    ("List", "sort_by", "K"),
    ("Seq", "min", "T"),
    ("Seq", "max", "T"),
    ("Heap", "from", "T"),
    ("Heap", "push", "T"),
    ("SortedMap", "from", "K"),
    ("SortedMap", "get", "K"),
    ("SortedMap", "has", "K"),
    ("SortedMap", "insert", "K"),
    ("SortedMap", "update", "K"),
    ("SortedMap", "remove", "K"),
    ("SortedMap", "between", "K"),
    ("SortedSet", "from", "T"),
    ("SortedSet", "has", "T"),
    ("SortedSet", "insert", "T"),
    ("SortedSet", "remove", "T"),
    ("SortedSet", "between", "T"),
];

/// One function of a std interface: its name and signature.
pub(crate) type IfaceFn = (String, Rc<Sig>);

/// The lowered std signatures.
#[derive(Default)]
pub(crate) struct StdSigs {
    members: HashMap<Owner, HashMap<String, Rc<Sig>>>,
    functions: HashMap<&'static str, HashMap<String, Rc<Sig>>>,
    /// The constants of std modules (`math.pi`), by module and name.
    constants: HashMap<&'static str, HashMap<String, Ty>>,
    bounds: HashMap<ParamId, Vec<Bound>>,
    /// The type parameters the owner of a member line declares, as opposed to a
    /// member's own: an unmet bound on one is worded as its type's (MB-5).
    owner_params: HashSet<ParamId>,
    /// The base of each std refinement (`net.Port` is an `Int`).
    bases: HashMap<(&'static str, &'static str), Ty>,
    /// What each std refinement's values satisfy, when lowering builds it.
    refines: HashMap<(&'static str, &'static str), agl_ir::Refine>,
    /// The typed fields of each std record, newtype and sum (design 038).
    shapes: HashMap<(&'static str, &'static str), StdShape>,
    /// The types each std module's file declares, and whether each is a
    /// `resource type`; their bodies are [`Self::shapes`].
    types: HashMap<&'static str, Vec<(&'static str, bool)>>,
    /// The interfaces each std type implements, for the types whose
    /// listing names them (`impl Ord for Duration`, decision SL-21;
    /// `impl stream.Source for File`, SL-28): the list is closed for those.
    impls: HashMap<(&'static str, &'static str), Vec<Def>>,
    /// The functions of each std interface, in declaration order, each
    /// with `Self` last among its type parameters (decision SL-28).
    ifaces: HashMap<(&'static str, &'static str), Vec<IfaceFn>>,
    /// The type parameters each std type declares, as its methods through
    /// an impl line read them.
    type_params: HashMap<(&'static str, &'static str), Vec<ParamId>>,
    /// The std types that are not refinements. Their body's fields and
    /// their listing are all they have, so a member they lack is an error
    /// (decisions SL-24, STB-1).
    sealed: HashSet<(&'static str, &'static str)>,
    /// The `(owner, name)` keys of [`Self::listing`] whose file the
    /// interpreter does not run yet.
    unbuilt: HashMap<&'static str, HashSet<String>>,
    /// The members whose declaration carries `@noalloc`, by owner name
    /// (ruling #839, NA-14).
    noalloc: HashMap<&'static str, HashSet<String>>,
    /// Every declaration of the embedded files, in file and source order,
    /// as `agl query` lists them (design 632).
    pub(crate) decls: Vec<StdDecl>,
}

/// One declaration of an embedded file, in the notation of `api.agli`.
#[derive(Clone, Debug)]
pub(crate) struct StdDecl {
    /// The std module whose file holds it; `None` for the prelude's.
    pub(crate) module: Option<&'static str>,
    /// The type it is a member of, or the type it declares or heads.
    pub(crate) owner: Option<Owner>,
    pub(crate) kind: StdDeclKind,
    /// Its name; for a [`StdDeclKind::Head`], the owner with its
    /// parameters (`Option<T>`).
    pub(crate) name: String,
    /// Its text on one line, comments left out.
    pub(crate) text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StdDeclKind {
    /// The owner of the first member line that names it.
    Head,
    Method,
    AssocFn,
    Function,
    Constant,
    Type,
    Interface,
}

impl StdSigs {
    /// Parses and lowers every embedded file.
    pub(crate) fn load() -> StdSigs {
        let mut out = StdSigs::default();
        for (i, (module, src, built)) in FILES.iter().enumerate() {
            let parsed = agl_syntax::parse_interface(src);
            let ast = Ast {
                src,
                parsed: &parsed,
            };
            Lower {
                ast,
                unit: STD_UNIT - i,
                module: *module,
                built: *built,
                out: &mut out,
                unknown: false,
            }
            .file();
        }
        out.iface_methods();
        for (owner, names) in NOT_BUILT {
            let set = out.unbuilt.entry(owner).or_default();
            set.extend(names.iter().map(|n| (*n).to_string()));
        }
        out
    }

    /// Gives each std type the functions of every std interface its impl
    /// lines name, as members with `Self` read as the type (decision
    /// SL-28). A member of the type's own listing of the same name wins
    /// (`Writer.finish`). Only [`IFACE_BUILT`]'s run.
    fn iface_methods(&mut self) {
        let mut adds: Vec<(Owner, String, Sig)> = Vec::new();
        for (&(m, n), have) in &self.impls {
            let params = self.type_params.get(&(m, n)).cloned().unwrap_or_default();
            let owner = Owner::Std(m, n);
            let ty = Ty::Named(
                Def::Std(m, n),
                params.iter().cloned().map(Ty::Param).collect(),
            );
            for iface in have {
                let Def::Std(im, iname) = iface else { continue };
                for (name, sig) in self.ifaces.get(&(*im, *iname)).into_iter().flatten() {
                    let own = self
                        .members
                        .get(&owner)
                        .is_some_and(|ms| ms.contains_key(name));
                    if own || adds.iter().any(|(o, x, _)| *o == owner && x == name) {
                        continue;
                    }
                    let self_id = sig.tparams.last().cloned();
                    let map = |p: &ParamId| (Some(p) == self_id.as_ref()).then(|| ty.clone());
                    let sub = |t: &Ty| super::ty::subst(t, &map, 0);
                    let mut tparams = params.clone();
                    tparams.extend(
                        sig.tparams
                            .iter()
                            .filter(|p| Some(*p) != self_id.as_ref())
                            .cloned(),
                    );
                    adds.push((
                        owner,
                        name.clone(),
                        Sig {
                            params: sig
                                .params
                                .iter()
                                .map(|p| Param {
                                    ty: sub(&p.ty),
                                    ..p.clone()
                                })
                                .collect(),
                            result: sub(&sig.result),
                            tparams,
                            receiver: sig.receiver.as_ref().map(|(mode, t)| (*mode, sub(t))),
                        },
                    ));
                }
            }
            self.owner_params.extend(params);
        }
        for (owner, name, sig) in adds {
            if !IFACE_BUILT.contains(&(owner.name(), name.as_str())) {
                self.unbuilt
                    .entry(owner.name())
                    .or_default()
                    .insert(name.clone());
            }
            self.members
                .entry(owner)
                .or_default()
                .insert(name, Rc::new(sig));
        }
    }

    /// The type parameter whose `Ord` std member `owner.name` sorts or
    /// searches by; `None` for a member that does neither.
    pub(crate) fn orders_by(owner: &str, name: &str) -> Option<&'static str> {
        ORDERS
            .iter()
            .find(|(o, n, _)| *o == owner && *n == name)
            .map(|(_, _, p)| *p)
    }

    /// Whether std member `owner.name` is declared `@noalloc` (ruling
    /// #839).
    pub(crate) fn noalloc(&self, owner: &str, name: &str) -> bool {
        self.noalloc.get(owner).is_some_and(|ns| ns.contains(name))
    }

    /// Member `name` of `t`'s owner: a method or an associated function.
    pub(crate) fn member(&self, t: &Ty, name: &str) -> Option<&Rc<Sig>> {
        self.members.get(&Owner::of(t)?)?.get(name)
    }

    /// Every member of `t`'s owner, by name.
    pub(crate) fn members_of(&self, t: &Ty) -> impl Iterator<Item = (&String, &Rc<Sig>)> {
        Owner::of(t)
            .and_then(|o| self.members.get(&o))
            .into_iter()
            .flatten()
    }

    /// The member or function `name` of `owner`, a listing's owner or a std
    /// module, as [`Owner::name`] and a use's fact give it.
    pub(crate) fn listed(&self, owner: &str, name: &str) -> Option<&Rc<Sig>> {
        self.function(owner, name).or_else(|| {
            let mut all = self.members.iter().filter(|(o, _)| o.name() == owner);
            all.find_map(|(_, ms)| ms.get(name))
        })
    }

    /// Function `name` of std module `module`.
    pub(crate) fn function(&self, module: &str, name: &str) -> Option<&Rc<Sig>> {
        self.functions.get(module)?.get(name)
    }

    /// The names, by std module, of each std function that leaves a type
    /// parameter unfixed (`json.decode`; see [`unfixed`]): a call without
    /// type arguments takes it from the expected type (AT-11b).
    pub(crate) fn unfixed_fns(&self) -> HashMap<&'static str, HashSet<String>> {
        let mut out: HashMap<&'static str, HashSet<String>> = HashMap::new();
        for (&m, fs) in &self.functions {
            for (name, sig) in fs {
                if unfixed(sig) {
                    out.entry(m).or_default().insert(name.clone());
                }
            }
        }
        out
    }

    /// The names, by type name, of each associated function (no receiver)
    /// of a prelude or std type that leaves a type parameter of its `impl`
    /// or its own unfixed (`Seq.empty`; see [`unfixed`]), as
    /// [`Self::unfixed_fns`] (AT-11b).
    pub(crate) fn unfixed_assoc(&self) -> HashMap<&'static str, HashSet<String>> {
        let mut out: HashMap<&'static str, HashSet<String>> = HashMap::new();
        for (&owner, ms) in &self.members {
            for (name, sig) in ms {
                if sig.receiver.is_none() && unfixed(sig) {
                    out.entry(owner.name()).or_default().insert(name.clone());
                }
            }
        }
        out
    }

    /// Constant `name` of std module `module`.
    pub(crate) fn constant(&self, module: &str, name: &str) -> Option<&Ty> {
        self.constants.get(module)?.get(name)
    }

    /// The names a std module's embedded file declares, functions and
    /// constants alike.
    #[cfg(test)]
    fn names(&self, module: &str) -> Vec<&str> {
        let fs = self
            .functions
            .get(module)
            .into_iter()
            .flat_map(|m| m.keys());
        let cs = self
            .constants
            .get(module)
            .into_iter()
            .flat_map(|m| m.keys());
        let mut out: Vec<&str> = fs.chain(cs).map(String::as_str).collect();
        out.sort_unstable();
        out
    }

    /// Whether std type `module.name` implements prelude interface `iface`,
    /// when its listing names its impls; `None` when it does not.
    /// Whether std type `module.name` has no fields, so its listing is
    /// closed.
    pub(crate) fn sealed(&self, module: &str, name: &str) -> bool {
        std_type(module, name).is_some_and(|k| self.sealed.contains(&k))
    }

    pub(crate) fn implements(&self, module: &str, name: &str, iface: &Def) -> Option<bool> {
        let have = self.impls.get(&std_type(module, name)?)?;
        Some(have.contains(iface))
    }

    /// The functions of std interface `module.name`, in declaration order,
    /// each with `Self` last among its type parameters.
    pub(crate) fn iface(&self, module: &str, name: &str) -> Option<&[IfaceFn]> {
        self.ifaces.get(&std_type(module, name)?).map(Vec::as_slice)
    }

    /// The type parameters std type `module.name` declares, with their
    /// bounds in [`Self::bounds`].
    pub(crate) fn type_params(&self, module: &str, name: &str) -> Option<&[ParamId]> {
        self.type_params
            .get(&std_type(module, name)?)
            .map(Vec::as_slice)
    }

    /// How many type parameters std type `module.name` declares.
    pub(crate) fn arity(&self, module: &str, name: &str) -> Option<usize> {
        self.type_params.get(&std_type(module, name)?).map(Vec::len)
    }

    /// Whether the interpreter runs member or function `name` of `owner`
    /// (a type's or a module's name, as [`Self::listing`] keys them).
    pub(crate) fn built(&self, owner: &'static str, name: &str) -> bool {
        !self.unbuilt.get(owner).is_some_and(|ns| ns.contains(name))
    }

    /// Every `(owner, name)` the embedded files declare that the
    /// interpreter runs: a type's members under the type's name, a module's
    /// functions and constants under the module's name. A narrower
    /// capability's members are its wide one's. Sorted.
    pub(crate) fn listing(&self) -> Vec<(String, String)> {
        let members = self
            .members
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (o.name(), n)));
        let functions = self
            .functions
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (*o, n)));
        let constants = self
            .constants
            .iter()
            .flat_map(|(o, m)| m.keys().map(move |n| (*o, n)));
        let mut out: Vec<_> = members
            .chain(functions)
            .chain(constants)
            .filter(|(o, n)| self.built(o, n))
            .map(|(o, n)| (std_lib::wide_owner(o).to_string(), n.clone()))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The written bounds of a std type parameter.
    pub(crate) fn bounds(&self, p: &ParamId) -> Vec<Bound> {
        self.bounds.get(p).cloned().unwrap_or_default()
    }

    /// The base of std refinement `module.name`.
    pub(crate) fn refinement_base(&self, module: &str, name: &str) -> Option<&Ty> {
        self.bases.get(&std_type(module, name)?)
    }

    /// The check of std refinement `module.name`, when it is built.
    pub(crate) fn refinement_check(&self, module: &str, name: &str) -> Option<agl_ir::Refine> {
        self.refines.get(&std_type(module, name)?).cloned()
    }

    /// The typed fields of std type `module.name`, when it has a body.
    pub(crate) fn shape(&self, module: &str, name: &str) -> Option<&StdShape> {
        self.shapes.get(&std_type(module, name)?)
    }

    /// The type std constructor `module.name` builds: a sum whose variant
    /// it is, or the record or newtype of that name.
    pub(crate) fn ctor_owner(
        &self,
        module: &str,
        name: &str,
    ) -> Option<(&'static str, &'static str)> {
        let sm = std_lib::module(module)?;
        sm.types.iter().find_map(|&(t, _)| {
            let found = match self.shapes.get(&(sm.name, t))? {
                StdShape::Sum(vs) => vs.iter().any(|(v, _)| v == name),
                StdShape::Record(_) | StdShape::Newtype(_) => t == name,
            };
            found.then_some((sm.name, t))
        })
    }

    /// Whether `p` is declared by the owner of a member line.
    pub(crate) fn is_owner_param(&self, p: &ParamId) -> bool {
        self.owner_params.contains(p)
    }
}

/// The lowering of one file.
struct Lower<'a, 'o> {
    ast: Ast<'a>,
    unit: usize,
    /// The module the file fills; `None` for the prelude's members.
    module: Option<&'static str>,
    /// Whether the interpreter runs what the file declares.
    built: bool,
    out: &'o mut StdSigs,
    /// A name the lowering could not resolve, or a member listed twice:
    /// a defect in the embedded text, which a unit test rules out.
    unknown: bool,
}

/// The owner of a member line, that owner as a type with the line's
/// parameters, and those parameters.
struct Header {
    owner: Owner,
    ty: Ty,
    params: Vec<ParamId>,
}

impl Lower<'_, '_> {
    /// Lowers the file's items. A `pub fn` is a function of the module; any
    /// other line that names an owner, `fn List<T>.len(self)` or
    /// `List<T: Ord>.of(…)`, is a member of it (decision SL-16).
    fn file(&mut self) {
        let ast = self.ast;
        let module = self.module;
        let Some(root) = ast.tree().root() else {
            return;
        };
        for item in ast.nodes(root) {
            match ast.kind(item) {
                Some(SyntaxKind::ImplDecl) => self.impl_line(item),
                Some(SyntaxKind::FnDecl) if ast.has_keyword(item, Keyword::Pub) => {
                    let Some(m) = module else {
                        self.unknown = true;
                        continue;
                    };
                    if let Some((name, sig)) = self.function(item, None) {
                        self.decl(None, StdDeclKind::Function, name.clone(), item);
                        if !self.built {
                            self.out.unbuilt.entry(m).or_default().insert(name.clone());
                        }
                        let fs = self.out.functions.entry(m).or_default();
                        self.unknown |= fs.insert(name, Rc::new(sig)).is_some();
                    }
                }
                Some(SyntaxKind::FnDecl | SyntaxKind::AssocSig) => self.member(item),
                Some(SyntaxKind::TypeDecl) => {
                    self.type_decl(item);
                    let key = module
                        .zip(ast.upper(item))
                        .and_then(|(m, t)| std_type(m, ast.text(t)));
                    if let Some((m, n)) = key {
                        let owner = Some(Owner::Std(m, n));
                        self.decl(owner, StdDeclKind::Type, n.to_string(), item);
                    }
                }
                Some(SyntaxKind::InterfaceDecl) => {
                    self.interface(item);
                    let key = module
                        .zip(ast.upper(item))
                        .and_then(|(m, t)| std_type(m, ast.text(t)));
                    if let Some((m, n)) = key {
                        let owner = Some(Owner::Std(m, n));
                        self.decl(owner, StdDeclKind::Interface, n.to_string(), item);
                    }
                }
                Some(SyntaxKind::ConstDecl) => match self.module {
                    Some(m) => {
                        self.constant(m, item);
                        let name = ast.lower(item).map(|t| ast.text(t).to_string());
                        if let Some(name) = name {
                            self.decl(None, StdDeclKind::Constant, name, item);
                        }
                    }
                    None => self.unknown = true,
                },
                Some(SyntaxKind::ModuleDecl) => {}
                _ => self.unknown = true,
            }
        }
    }

    /// A line that names its owner: a method when it takes `self`.
    fn member(&mut self, item: u32) {
        let owner = self.ast.owner(item).and_then(|o| self.header(o));
        let Some(h) = owner else {
            self.unknown = true;
            return;
        };
        if !self.out.members.contains_key(&h.owner) {
            let params: Vec<&str> = h.params.iter().map(|p| &*p.name).collect();
            let head = match params.as_slice() {
                [] => h.owner.name().to_string(),
                ps => format!("{}<{}>", h.owner.name(), ps.join(", ")),
            };
            self.decl(Some(h.owner), StdDeclKind::Head, head, item);
        }
        if let Some((name, sig)) = self.function(item, Some(&h)) {
            self.member_decl(h.owner, &name, &sig, item);
            self.mark_noalloc(h.owner.name(), &name, item);
            self.add_member(h.owner, name, sig);
        }
    }

    /// Records `owner.name` as `@noalloc` when declaration `item` says so.
    fn mark_noalloc(&mut self, owner: &'static str, name: &str, item: u32) {
        if self.ast.attribute(item, "noalloc").is_some() {
            let set = self.out.noalloc.entry(owner).or_default();
            set.insert(name.to_string());
        }
    }

    /// Records declaration `item` for `agl query`.
    fn decl(&mut self, owner: Option<Owner>, kind: StdDeclKind, name: String, item: u32) {
        let text = crate::query::member_text(self.ast, item, self.ast.span(item).end);
        self.out.decls.push(StdDecl {
            module: self.module,
            owner,
            kind,
            name,
            text,
        });
    }

    /// Records member `name` of `owner`, a method when `sig` takes a
    /// receiver.
    fn member_decl(&mut self, owner: Owner, name: &str, sig: &Sig, item: u32) {
        let kind = if sig.receiver.is_some() {
            StdDeclKind::Method
        } else {
            StdDeclKind::AssocFn
        };
        self.decl(Some(owner), kind, name.to_string(), item);
    }

    /// A bodiless `pub let name: Type` of module `m`.
    fn constant(&mut self, m: &'static str, item: u32) {
        let ast = self.ast;
        let Some(name) = ast.lower(item).map(|t| ast.text(t).to_string()) else {
            self.unknown = true;
            return;
        };
        let ty = match ast
            .nodes(item)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        {
            Some(t) => self.lower(&[], t, 0),
            None => {
                self.unknown = true;
                Ty::Unknown
            }
        };
        let cs = self.out.constants.entry(m).or_default();
        self.unknown |= cs.insert(name, ty).is_some();
    }

    /// The owner a type name in this file names: a prelude owner, or one of
    /// the module's own types.
    fn owner_named(&self, name: &str) -> Option<Owner> {
        Owner::named(name).or_else(|| {
            let m = self.module?;
            let (_, n) = std_type(m, name)?;
            Some(Owner::Std(m, n))
        })
    }

    /// A type declaration of the module: its name and whether it is a
    /// resource are recorded, and a refinement's base is kept for
    /// `Env::refinement_base`. The body is not lowered (decision SL-19).
    fn type_decl(&mut self, item: u32) {
        let ast = self.ast;
        let (Some(m), Some(t)) = (self.module, ast.upper(item)) else {
            self.unknown = true;
            return;
        };
        let Some((m, name)) = std_type(m, ast.text(t)) else {
            self.unknown = true;
            return;
        };
        let resource = ast.has_keyword(item, Keyword::Resource);
        self.out.types.entry(m).or_default().push((name, resource));
        let params = self.params(item, item);
        self.out.type_params.insert((m, name), params);
        // Every member of a std type is listed: its body's fields and its
        // listing (decisions SL-24, STB-1). A refinement has its base's too.
        if ast.node_of(item, SyntaxKind::RefineDef).is_none() {
            self.out.sealed.insert((m, name));
        }
        if let Some(shape) = self.shape_of(item) {
            self.out.shapes.insert((m, name), shape);
        }
        if let Some(r) = crate::lower::std_refinement(&ast, item) {
            self.out.refines.insert((m, name), r);
        }
        if let Some(rd) = ast.node_of(item, SyntaxKind::RefineDef) {
            let base = ast
                .nodes(rd)
                .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type));
            match base.map(|b| self.lower(&[], b, 0)) {
                Some(b) => {
                    self.out.bases.insert((m, name), b);
                }
                None => self.unknown = true,
            }
        }
    }

    /// The typed fields of type declaration `item`, when it has a record,
    /// newtype or sum body. Std types with a body take no type parameters.
    fn shape_of(&mut self, item: u32) -> Option<StdShape> {
        let ast = self.ast;
        let ty_of = |this: &mut Self, n: u32| match ast
            .nodes(n)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        {
            Some(t) => this.lower(&[], t, 0),
            None => {
                this.unknown = true;
                Ty::Unknown
            }
        };
        let fields = |this: &mut Self, n: u32| -> Vec<(String, Ty)> {
            ast.nodes(n)
                .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
                .map(|f| {
                    let label = ast.lower(f).map(|t| ast.text(t).to_string());
                    (label.unwrap_or_default(), ty_of(this, f))
                })
                .collect()
        };
        if let Some(rec) = ast.node_of(item, SyntaxKind::RecordDef) {
            return Some(StdShape::Record(fields(self, rec)));
        }
        if let Some(nt) = ast.node_of(item, SyntaxKind::NewtypeDef) {
            return Some(StdShape::Newtype(ty_of(self, nt)));
        }
        let sum = ast.node_of(item, SyntaxKind::SumDef)?;
        let variants = ast
            .nodes(sum)
            .filter_map(|v| Some((ast.text(ast.upper(v)?).to_string(), v)))
            .collect::<Vec<_>>();
        Some(StdShape::Sum(
            variants
                .into_iter()
                .map(|(name, v)| (name, fields(self, v)))
                .collect(),
        ))
    }

    /// An `impl Iface for Type` line: std type `Type` of this module
    /// implements prelude interface `Iface`.
    fn impl_line(&mut self, item: u32) {
        let ast = self.ast;
        let mut types = ast
            .nodes(item)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type));
        let (Some(i), Some(t), Some(m)) = (types.next(), types.next(), self.module) else {
            self.unknown = true;
            return;
        };
        let iface = ast
            .upper(i)
            .and_then(|x| self.iface_named(ast.qualifier(i), x));
        let target = ast.upper(t).and_then(|x| std_type(m, ast.text(x)));
        match (iface, target) {
            (Some(i), Some(key)) => self.out.impls.entry(key).or_default().push(i),
            _ => self.unknown = true,
        }
    }

    /// The interface a bound or an impl line names, written `q.Name` or
    /// `Name`: a std interface (`stream.Source`, or `Source` in its own
    /// module's file) or a prelude one.
    fn iface_named(&self, qual: Option<u32>, name: u32) -> Option<Def> {
        let ast = self.ast;
        let text = ast.text(name);
        let module = match qual {
            Some(q) => Some(ast.text(q)),
            None => {
                if let Some(i) = std_lib::PRELUDE_INTERFACES.iter().find(|p| **p == text) {
                    return Some(Def::Prelude(i));
                }
                self.module
            }
        }?;
        let (m, n) = std_type(module, text)?;
        std_lib::STD_INTERFACES
            .contains(&(m, n))
            .then_some(Def::Std(m, n))
    }

    /// A `pub interface` of the module: each function, lowered with a
    /// fresh `Self` as its receiver's type and last of its type parameters
    /// (decision SL-28), as `Env::iface_member` gives a package one's.
    fn interface(&mut self, item: u32) {
        let ast = self.ast;
        let key = self
            .module
            .zip(ast.upper(item))
            .and_then(|(m, t)| std_type(m, ast.text(t)))
            .filter(|k| std_lib::STD_INTERFACES.contains(k));
        let Some(key) = key else {
            self.unknown = true;
            return;
        };
        self.out
            .types
            .entry(key.0)
            .or_default()
            .push((key.1, false));
        let self_id = ParamId {
            unit: self.unit,
            owner: item,
            index: usize::MAX,
            name: Rc::from("Self"),
        };
        let header = Header {
            owner: Owner::Std(key.0, key.1),
            ty: Ty::Param(self_id.clone()),
            params: Vec::new(),
        };
        let mut fns = Vec::new();
        for f in ast.nodes(item) {
            if ast.kind(f) != Some(SyntaxKind::FnSig) {
                continue;
            }
            if let Some((name, mut sig)) = self.function(f, Some(&header)) {
                sig.tparams.push(self_id.clone());
                fns.push((name, Rc::new(sig)));
            }
        }
        self.unknown |= self.out.ifaces.insert(key, fns).is_some();
    }

    fn add_member(&mut self, owner: Owner, name: String, sig: Sig) {
        if !self.built {
            self.out
                .unbuilt
                .entry(owner.name())
                .or_default()
                .insert(name.clone());
        }
        let ms = self.out.members.entry(owner).or_default();
        self.unknown |= ms.insert(name, Rc::new(sig)).is_some();
    }

    /// The `Owner` of a member line, `List<T>` or `Heap<T: Ord>`.
    fn header(&mut self, owner: u32) -> Option<Header> {
        let name = self.ast.text(self.ast.upper(owner)?);
        if name == std_lib::CALLER {
            let c = self.caller();
            return Some(Header {
                owner: Owner::CALLER,
                ty: Ty::Param(c.clone()),
                params: vec![c],
            });
        }
        let params = self.params(owner, owner);
        self.out.owner_params.extend(params.iter().cloned());
        let named = self.owner_named(name)?;
        let args = params.iter().cloned().map(Ty::Param).collect();
        let ty = match named.ty() {
            Ty::Named(d, _) => Ty::Named(d, args),
            t => t,
        };
        Some(Header {
            owner: named,
            ty,
            params,
        })
    }

    /// The type parameter `C` stands for in this file ([`is_caller`]).
    fn caller(&self) -> ParamId {
        ParamId {
            unit: self.unit,
            owner: CALLER_OWNER,
            index: 0,
            name: Rc::from(std_lib::CALLER),
        }
    }

    /// The type parameters `TypeParams` of node `n` declare, owned by
    /// `owner`, with their bounds recorded.
    fn params(&mut self, n: u32, owner: u32) -> Vec<ParamId> {
        let ast = self.ast;
        let Some(tp) = ast.node_of(n, SyntaxKind::TypeParams) else {
            return Vec::new();
        };
        let mut ids = Vec::new();
        for (index, p) in ast.nodes(tp).enumerate() {
            let Some(t) = ast.upper(p) else {
                self.unknown = true;
                continue;
            };
            // `Group<C>.spawn`: the group's type, which no call writes.
            if ast.text(t) == std_lib::CALLER {
                ids.push(self.caller());
                continue;
            }
            let id = ParamId {
                unit: self.unit,
                owner,
                index,
                name: Rc::from(ast.text(t)),
            };
            let mut bounds = Vec::new();
            for b in ast.bounds(p) {
                match self.iface_named(b.qual, b.name) {
                    Some(i) => bounds.push(Bound::bare(i)),
                    None => self.unknown = true,
                }
            }
            if !bounds.is_empty() {
                self.out.bounds.insert(id.clone(), bounds);
            }
            ids.push(id);
        }
        ids
    }

    /// A `FnDecl` or `AssocSig` as a signature: the owner's parameters
    /// first, the function's own last (so explicit type arguments bind
    /// them, decision SL-8), `C` before both. Reads a parameter list as `Env::sig` does
    /// (modes, labels after `;`, the receiver); keep the two in step.
    fn function(&mut self, f: u32, header: Option<&Header>) -> Option<(String, Sig)> {
        let ast = self.ast;
        let name = ast.lower(f).map(|t| ast.text(t).to_string())?;
        let own = self.params(f, f);
        let mut scope: Vec<Vec<ParamId>> = Vec::new();
        let mut tparams: Vec<ParamId> = Vec::new();
        if let Some(h) = header {
            scope.push(h.params.clone());
            tparams.extend(h.params.iter().cloned());
        }
        scope.push(own.clone());
        tparams.extend(own);
        let mut params = Vec::new();
        let mut receiver = None;
        if let Some(list) = ast.node_of(f, SyntaxKind::ParamList) {
            let mut labeled = false;
            for c in ast.tree().children(list) {
                match c {
                    Child::Token(t) => {
                        if ast.token(*t).map(|k| k.kind) == Some(TokenKind::Punct(Punct::Semi)) {
                            labeled = true;
                        }
                    }
                    Child::Node(p) => {
                        let mode = super::env::param_mode(&ast, *p);
                        if ast.has_keyword(*p, Keyword::SelfValue) {
                            match header {
                                Some(h) => receiver = Some((mode, h.ty.clone())),
                                None => self.unknown = true,
                            }
                            continue;
                        }
                        let ty = match ast
                            .nodes(*p)
                            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                        {
                            Some(t) => self.lower(&scope, t, 0),
                            None => {
                                self.unknown = true;
                                Ty::Unknown
                            }
                        };
                        let pname = ast.lower(*p).map(|t| ast.text(t)).unwrap_or_default();
                        params.push(Param {
                            node: 0,
                            name: pname.to_string(),
                            labeled,
                            mode,
                            ty,
                        });
                    }
                }
            }
        }
        let result = match super::env::result_type(&ast, f) {
            Some(r) => self.lower(&scope, r, 0),
            None => Ty::Unit,
        };
        // `C` in the parameters, as in `task.channel<T>(io: C; …)`: first,
        // as no call writes it.
        let caller = self.caller();
        let takes = |p: &Param| super::ty::find_param(&p.ty, 0, &|q| *q == caller).is_some();
        if !tparams.contains(&caller) && params.iter().any(takes) {
            tparams.insert(0, caller);
        }
        Some((
            name,
            Sig {
                params,
                result,
                tparams,
                receiver,
            },
        ))
    }

    /// A written type: a primitive, a prelude type, `()`, a tuple, a
    /// function type, or a type parameter in `scope`.
    fn lower(&mut self, scope: &[Vec<ParamId>], n: u32, depth: usize) -> Ty {
        let ast = self.ast;
        if depth > super::ty::MAX_DEPTH {
            self.unknown = true;
            return Ty::Unknown;
        }
        let kids = |this: &mut Self, n: u32| -> Vec<Ty> {
            ast.nodes(n)
                .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .map(|c| this.lower(scope, c, depth + 1))
                .collect()
        };
        match ast.kind(n) {
            Some(SyntaxKind::UnitType) => Ty::Unit,
            Some(SyntaxKind::ParenType) => kids(self, n).into_iter().next().unwrap_or(Ty::Unknown),
            Some(SyntaxKind::TupleType) => Ty::Tuple(kids(self, n)),
            Some(SyntaxKind::UnionType) => Ty::union(kids(self, n)),
            Some(SyntaxKind::FnType) => {
                let (ps, r) = super::env::fn_type_shape(&ast, n);
                let params = ps
                    .into_iter()
                    .map(|(mode, m)| (mode, self.lower(scope, m, depth + 1)))
                    .collect();
                let result = r.map_or(Ty::Unit, |r| self.lower(scope, r, depth + 1));
                Ty::Fn(params, Box::new(result))
            }
            Some(SyntaxKind::PathType) => {
                let Some(t) = ast.upper(n) else {
                    self.unknown = true;
                    return Ty::Unknown;
                };
                let name = ast.text(t);
                let args = ast
                    .node_of(n, SyntaxKind::TypeArgs)
                    .map(|a| kids(self, a))
                    .unwrap_or_default();
                // `time.Instant`: a std module's type, with no import in
                // std text.
                if let Some(q) = ast.qualifier(n) {
                    return match std_type(ast.text(q), name) {
                        Some((m, x)) => Ty::Named(Def::Std(m, x), args),
                        None => {
                            self.unknown = true;
                            Ty::Unknown
                        }
                    };
                }
                for ids in scope.iter().rev() {
                    if let Some(p) = ids.iter().find(|p| &*p.name == name) {
                        return Ty::Param(p.clone());
                    }
                }
                if name == std_lib::CALLER {
                    return Ty::Param(self.caller());
                }
                if let Some(p) = Prim::from_name(name) {
                    return Ty::Prim(p);
                }
                if name == "Never" {
                    return Ty::Never;
                }
                if let Some(x) = std_lib::prelude_type(name) {
                    return Ty::prelude(x, args);
                }
                // The module's own types are unqualified in its listing.
                match self.module.and_then(|m| std_type(m, name)) {
                    Some((m, x)) => Ty::Named(Def::Std(m, x), args),
                    None => {
                        self.unknown = true;
                        Ty::Unknown
                    }
                }
            }
            _ => {
                self.unknown = true;
                Ty::Unknown
            }
        }
    }
}

/// Whether std type `module.name` is an error type: each module's `Error`,
/// and `task.Closed` (decision SM-6). Each implements
/// `Show` (DOC-SPEC 3) without an `impl` line.
pub(crate) fn std_error(module: &str, name: &str) -> bool {
    std_type(module, name).is_some() && (name == "Error" || (module == "task" && name == "Closed"))
}

/// Type `name` of std module `module`, as `std_lib::MODULES` lists it.
pub(crate) fn std_type(module: &str, name: &str) -> Option<(&'static str, &'static str)> {
    let sm = std_lib::module(module)?;
    let (x, _) = sm.types.iter().find(|(x, _)| *x == name)?;
    Some((sm.name, x))
}

/// Whether `sig` declares a type parameter (its `impl`'s or its own) that
/// no parameter's type names. The package side decides the same from the
/// syntax, in `inline::unfixed_type_param`; keep the two in step (the
/// test `std_and_package_agree_on_unfixed` there pairs them).
pub(crate) fn unfixed(sig: &Sig) -> bool {
    sig.tparams.iter().any(|tp| {
        !sig.params
            .iter()
            .any(|p| find_param(&p.ty, 0, &|q| q == tp).is_some())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A std function or associated function counts as leaving a type
    /// parameter unfixed only when no parameter names it (AT-11b).
    #[test]
    fn unfixed_functions_are_those_whose_parameters_miss_a_type_parameter() {
        let std = StdSigs::load();
        let fns = std.unfixed_fns();
        let has = |m: &str, f: &str| fns.get(m).is_some_and(|s| s.contains(f));
        assert!(has("json", "decode"));
        assert!(!has("json", "encode"));
        assert!(!has("string", "concat"));
        let assoc = std.unfixed_assoc();
        let has = |t: &str, f: &str| assoc.get(t).is_some_and(|s| s.contains(f));
        assert!(has("Seq", "empty"));
        assert!(!has("Seq", "repeat"));
        // A method's type parameter is fixed by its receiver.
        assert!(!has("Seq", "map"));
    }

    /// Every embedded file parses clean and lowers with no unresolved name.
    #[test]
    fn std_text_parses_and_lowers() {
        for (i, (module, src, built)) in FILES.iter().enumerate() {
            let parsed = agl_syntax::parse_interface(src);
            let codes: Vec<&str> = parsed.diagnostics.iter().map(|d| d.code).collect();
            assert!(codes.is_empty(), "{module:?}: {codes:?}");
            let mut out = StdSigs::default();
            let mut l = Lower {
                ast: Ast {
                    src,
                    parsed: &parsed,
                },
                unit: STD_UNIT - i,
                module: *module,
                built: *built,
                out: &mut out,
                unknown: false,
            };
            l.file();
            assert!(
                !l.unknown,
                "{module:?} has a name the lowering cannot resolve"
            );
        }
    }

    /// The members that carry a bound are exactly decision SL-4's, so a
    /// header's bound cannot leak onto the next member.
    #[test]
    fn bounded_members_are_sl4s() {
        let std = StdSigs::load();
        let mut bounded: Vec<String> = Vec::new();
        for (owner, ms) in &std.members {
            let o = owner.name();
            for (name, sig) in ms {
                if sig.tparams.iter().any(|p| !std.bounds(p).is_empty()) {
                    bounded.push(format!("{o}.{name}"));
                }
            }
        }
        for (m, fs) in &std.functions {
            for (name, sig) in fs {
                if sig.tparams.iter().any(|p| !std.bounds(p).is_empty()) {
                    bounded.push(format!("{m}.{name}"));
                }
            }
        }
        bounded.sort();
        // The stream types' members carry their header's `S: Source` or
        // `K: Sink`, and `lines`, `chunks` and `upload` their own.
        let streams = [
            "Group.chunks",
            "Group.lines",
            "Reader.boxed",
            "Reader.close",
            "Reader.copy_to",
            "Reader.fill",
            "Reader.over",
            "Reader.peek",
            "Reader.read",
            "Reader.read_all",
            "Reader.read_exact",
            "Reader.read_into",
            "Reader.read_line",
            "Reader.read_until",
            "Reader.sized",
            "Writer.boxed",
            "Writer.drain",
            "Writer.finish",
            "Writer.flush",
            "Writer.over",
            "Writer.write",
            "Writer.write_string",
            "http.upload",
        ];
        let mut want: Vec<&str> = [
            "Heap.empty",
            "Heap.from",
            "List.contains",
            "List.sort",
            "List.sort_by",
            "Lru.sized",
            "Map.from",
            "Seq.max",
            "Seq.min",
            "Seq.to_set",
            "Set.from",
            "SortedMap.empty",
            "SortedMap.from",
            "SortedSet.empty",
            "SortedSet.from",
            "http.json",
            "json.decode",
            "json.encode",
            "string.debug",
        ]
        .into_iter()
        .chain(streams)
        .collect();
        want.sort_unstable();
        assert_eq!(bounded, want);
    }

    /// A module's functions are its own: `std.list` has `concat`, not
    /// `join` (#97).
    #[test]
    fn functions_belong_to_their_module() {
        let std = StdSigs::load();
        assert!(std.function("string", "join").is_some());
        assert!(std.function("list", "join").is_none());
        assert!(std.function("list", "concat").is_some());
        assert_eq!(std.constant("math", "pi"), Some(&Ty::Prim(Prim::Float)));
        assert!(std.constant("math", "sin").is_none());
    }

    #[test]
    fn std_signatures_keep_the_parameter_rules() {
        // E0310 and E0311 hold in std too (#110): no two positional
        // parameters share a type, and no positional parameter is a
        // `Bool`. The std text never goes through the per-file pass.
        let std = StdSigs::load();
        let sigs = std
            .members
            .iter()
            .flat_map(|(o, m)| m.iter().map(move |(n, s)| (format!("{o:?}.{n}"), s)))
            .chain(
                std.functions
                    .iter()
                    .flat_map(|(o, m)| m.iter().map(move |(n, s)| (format!("{o}.{n}"), s))),
            );
        let mut bad: Vec<String> = Vec::new();
        for (name, sig) in sigs {
            let positional: Vec<&Ty> = sig
                .params
                .iter()
                .filter(|p| !p.labeled)
                .map(|p| &p.ty)
                .collect();
            for (i, t) in positional.iter().enumerate() {
                if **t == Ty::Prim(Prim::Bool) || positional[..i].contains(t) {
                    bad.push(name.clone());
                }
            }
        }
        bad.sort();
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// The types each module's file declares are exactly the ones
    /// `std_lib::MODULES` lists, and the resources among them are the ones
    /// `Env` treats as resources, so the lists cannot drift.
    #[test]
    fn declared_types_match_the_module_lists() {
        let std = StdSigs::load();
        let mut resources: Vec<(&str, &str)> = Vec::new();
        for (module, _, _) in FILES {
            let Some(m) = module else { continue };
            let sm = std_lib::module(m).expect("an embedded file's module is listed");
            let mut declared: Vec<&str> = std
                .types
                .get(m)
                .into_iter()
                .flatten()
                .map(|(n, _)| *n)
                .collect();
            declared.sort_unstable();
            let mut listed: Vec<&str> = sm.types.iter().map(|(n, _)| *n).collect();
            listed.sort_unstable();
            assert_eq!(declared, listed, "{m}");
            resources.extend(
                std.types
                    .get(m)
                    .into_iter()
                    .flatten()
                    .filter(|(_, r)| *r)
                    .map(|(n, _)| (*m, *n)),
            );
        }
        resources.sort_unstable();
        let mut env = super::super::env::STD_RESOURCES.to_vec();
        env.sort_unstable();
        assert_eq!(resources, env);
        let mut ifaces: Vec<_> = std.ifaces.keys().copied().collect();
        ifaces.sort_unstable();
        let mut listed = std_lib::STD_INTERFACES.to_vec();
        listed.sort_unstable();
        assert_eq!(ifaces, listed);
        assert_eq!(
            std.refinement_base("http", "Status"),
            Some(&Ty::Prim(Prim::Int))
        );
    }

    /// Each name a std resource type `requires` is a `take self` method of
    /// that type (DOC-SPEC 10, rule 4), and the types that declare one are
    /// `env::STD_REQUIRED`.
    #[test]
    fn required_names_are_take_self_methods() {
        let std = StdSigs::load();
        let mut seen = 0;
        let mut required = Vec::new();
        for (module, src, _) in FILES {
            let Some(m) = module else { continue };
            let parsed = agl_syntax::parse_interface(src);
            let ast = Ast {
                src,
                parsed: &parsed,
            };
            let Some(root) = ast.tree().root() else {
                continue;
            };
            for item in ast.nodes(root) {
                let Some(req) = ast.node_of(item, SyntaxKind::Requires) else {
                    continue;
                };
                let name = ast.upper(item).map(|t| ast.text(t)).expect("a type name");
                let (m, n) = std_type(m, name).expect("a declared type");
                required.push((m, n));
                let ty = Ty::Named(Def::Std(m, n), Vec::new());
                for t in ast.tokens(req) {
                    if ast.token(t).map(|k| k.kind) != Some(TokenKind::Lower) {
                        continue;
                    }
                    let f = ast.text(t);
                    let sig = std.member(&ty, f).unwrap_or_else(|| panic!("{m}.{n}.{f}"));
                    assert!(
                        matches!(sig.receiver, Some((super::super::ty::Mode::Take, _))),
                        "{m}.{n}.{f} takes self"
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen > 0, "no std type requires anything");
        required.sort_unstable();
        let mut listed: Vec<_> = super::super::env::STD_REQUIRED
            .iter()
            .map(|&(m, n, _)| (m, n))
            .collect();
        listed.sort_unstable();
        assert_eq!(required, listed);
    }

    /// The constructors `std_lib::MODULES` lists for a module are exactly
    /// the ones [`std_bodies`] reads from its file: a record's or newtype's
    /// name, and each variant, with their field counts.
    #[test]
    fn listed_constructors_match_the_type_bodies() {
        let bodies = std_bodies();
        for (module, _, _) in FILES {
            let Some(m) = module else { continue };
            let mut declared: Vec<(String, usize)> = Vec::new();
            for b in bodies.iter().filter(|b| b.module == *m) {
                match &b.shape {
                    agl_ir::Shape::Record(f) => declared.push((b.name.clone(), f.len())),
                    agl_ir::Shape::Newtype => declared.push((b.name.clone(), 1)),
                    agl_ir::Shape::Foreign { .. } => {}
                    agl_ir::Shape::Sum(vs) => {
                        declared.extend(vs.iter().map(|v| (v.name.clone(), v.fields.len())));
                    }
                }
            }
            declared.sort();
            let sm = std_lib::module(m).expect("an embedded file's module is listed");
            let mut listed: Vec<(String, usize)> =
                sm.ctors.iter().map(|(n, k)| (n.to_string(), *k)).collect();
            listed.sort();
            assert_eq!(declared, listed, "{m}");
        }
    }

    /// Every listed std constructor finds its owner in the typed shapes,
    /// with as many fields as the listing says (design 064).
    #[test]
    fn constructors_resolve_to_their_shapes() {
        let sigs = StdSigs::load();
        for sm in std_lib::MODULES {
            for (c, k) in sm.ctors {
                let (m, t) = sigs
                    .ctor_owner(sm.name, c)
                    .unwrap_or_else(|| panic!("{}.{c} has no owner", sm.name));
                let n = match sigs.shape(m, t) {
                    Some(StdShape::Record(fs)) => fs.len(),
                    Some(StdShape::Newtype(_)) => 1,
                    Some(StdShape::Sum(vs)) => vs
                        .iter()
                        .find(|(v, _)| v == c)
                        .map_or(usize::MAX, |(_, fs)| fs.len()),
                    None => usize::MAX,
                };
                assert_eq!(n, *k, "{}.{c}", sm.name);
            }
        }
    }

    /// Each std module's `Error` is an error type, as is `task.Closed`,
    /// and nothing else is (decision SM-6).
    #[test]
    fn error_types_are_each_modules_error() {
        for sm in std_lib::MODULES {
            for (t, _) in sm.types {
                let want = *t == "Error" || (sm.name == "task" && *t == "Closed");
                assert_eq!(std_error(sm.name, t), want, "{}.{t}", sm.name);
            }
        }
    }

    /// Every constructor a shape declares is listed in `std_lib` and owned
    /// by the type that declares it, and a type with a body takes no type
    /// parameters (design 064).
    #[test]
    fn shapes_declare_only_listed_constructors() {
        let sigs = StdSigs::load();
        for ((m, t), shape) in &sigs.shapes {
            assert!(
                sigs.type_params.get(&(*m, *t)).is_none_or(Vec::is_empty),
                "{m}.{t} has a body and type parameters"
            );
            let names: Vec<&str> = match shape {
                StdShape::Sum(vs) => vs.iter().map(|(v, _)| v.as_str()).collect(),
                _ => vec![*t],
            };
            let sm = std_lib::module(m).expect("a shape's module is listed");
            for c in names {
                assert!(
                    sm.ctors.iter().any(|(n, _)| *n == c),
                    "{m}.{c} is not listed"
                );
                assert_eq!(sigs.ctor_owner(m, c), Some((*m, *t)), "{m}.{c}");
            }
        }
    }

    /// Every accessor and every narrowing call goes from a capability to a
    /// capability, and together they reach each one but `Group`, whose `io`
    /// and `scope` [`Env::accessors`] gives, and `TaskScope`.
    #[test]
    fn every_capability_is_reached() {
        let mut given = vec!["Io", "Group", "TaskScope"];
        for (from, _, to) in super::super::env::ACCESSORS.iter().chain(std_lib::NARROWER) {
            assert!(std_lib::CAPABILITIES.contains(from), "{from}");
            given.push(to);
        }
        given.sort_unstable();
        given.dedup();
        let mut all = std_lib::CAPABILITIES.to_vec();
        all.sort_unstable();
        assert_eq!(given, all);
    }

    /// A narrower capability lists only members of its wide one, with the
    /// same parameters, so one implementation runs both; and the wide one
    /// lists the call that gives it.
    #[test]
    fn a_narrower_type_lists_members_of_its_wide_one() {
        let std = StdSigs::load();
        for (wide, call, narrow) in std_lib::NARROWER {
            let of = |o: &'static str| std.members.get(&Owner::Prelude(o)).expect("listed");
            assert!(of(wide).contains_key(*call), "{wide}.{call}");
            for (name, sig) in of(narrow) {
                let whole = of(wide).get(name).expect("a member of the wide type");
                let params = |s: &Sig| {
                    let of =
                        |p: &super::super::env::Param| (p.name.clone(), p.labeled, p.ty.clone());
                    s.params.iter().map(of).collect::<Vec<_>>()
                };
                assert_eq!(params(sig), params(whole), "{narrow}.{name}");
            }
        }
    }

    /// Each call that limits the values of a capability is a member of it
    /// that returns the same type, and so for each narrower type that lists
    /// it: renamed in std, `agl oracle-diff` would no longer see it.
    #[test]
    fn a_limiting_call_returns_its_own_type() {
        let std = StdSigs::load();
        for (wide, call) in std_lib::LIMITING {
            let whole = std.members.get(&Owner::Prelude(wide)).expect("listed");
            assert!(whole.contains_key(*call), "{wide}.{call}");
            let narrower = |o: &&&str| std_lib::wide_owner(o) == *wide;
            for owner in std_lib::CAPABILITIES.iter().filter(narrower) {
                let members = std.members.get(&Owner::Prelude(owner));
                let Some(sig) = members.and_then(|m| m.get(*call)) else {
                    continue;
                };
                let own = matches!(&sig.result, Ty::Named(Def::Prelude(n), _) if *n == *owner);
                assert!(own, "{owner}.{call}");
            }
        }
    }

    /// Every module with an embedded file is closed, and the scope walk's
    /// member list (`std_lib::MODULES`) names exactly what the file
    /// declares, so the two cannot drift.
    #[test]
    fn closed_members_match_the_embedded_files() {
        let std = StdSigs::load();
        for (module, _, _) in FILES {
            let Some(m) = module else { continue };
            let sm = std_lib::module(m).expect("an embedded file's module is listed");
            assert!(sm.closed, "{m}");
            let mut values: Vec<&str> = sm.values.to_vec();
            values.sort_unstable();
            assert_eq!(values, std.names(m), "{m}");
        }
    }

    /// Each member that orders exists, and its signature names the type
    /// parameter whose `Ord` it uses.
    #[test]
    fn ordering_members_name_their_parameter() {
        let std = StdSigs::load();
        for (owner, name, param) in ORDERS {
            let sig = std
                .members
                .iter()
                .find(|(o, ms)| o.name() == *owner && ms.contains_key(*name))
                .and_then(|(_, ms)| ms.get(*name))
                .unwrap_or_else(|| panic!("{owner}.{name} is not a std member"));
            let named = |p: &ParamId| &*p.name == *param;
            let tys = sig
                .params
                .iter()
                .map(|p| &p.ty)
                .chain(sig.receiver.as_ref().map(|(_, t)| t))
                .chain(std::iter::once(&sig.result));
            let found = sig.tparams.iter().any(named)
                || tys
                    .into_iter()
                    .any(|t| super::super::ty::find_param(t, 0, &named).is_some());
            assert!(found, "{owner}.{name} has no type parameter `{param}`");
        }
    }

    /// The natives the interpreter tags as ordering are exactly the
    /// members `ORDERS` gives an order (decision DI-F1, #365).
    #[test]
    fn ordering_natives_are_listed() {
        use std::collections::BTreeSet;
        let tagged: BTreeSet<(&str, &str)> = agl_interp::ordering_members().into_iter().collect();
        let listed: BTreeSet<(&str, &str)> = ORDERS.iter().map(|(o, n, _)| (*o, *n)).collect();
        assert_eq!(tagged, listed);
    }

    /// `agl_interp::makes_unordered` knows each std member that returns a
    /// `Map`, a `Set` or a `json.Value`, which holds one (design 1092): a
    /// contract that a walk of one backs is never `every input`.
    #[test]
    fn what_returns_a_map_or_a_set_is_known() {
        let sigs = StdSigs::load();
        let members = (sigs.members.iter())
            .flat_map(|(o, m)| m.iter().map(move |(n, sig)| (o.name(), n, sig)));
        let functions =
            (sigs.functions.iter()).flat_map(|(o, m)| m.iter().map(move |(n, sig)| (*o, n, sig)));
        let mut found = 0;
        for (owner, name, sig) in members.chain(functions) {
            let shown = crate::types::plain(&sig.result);
            let holds = (shown.split(|c: char| !(c.is_alphanumeric() || c == '.')))
                .any(|w| matches!(w, "Map" | "Set" | "json.Value"));
            if holds {
                found += 1;
                assert!(
                    agl_interp::makes_unordered(owner, name),
                    "{owner}.{name} returns {shown}"
                );
            }
        }
        assert!(found > 5, "{found} members");
    }
}
