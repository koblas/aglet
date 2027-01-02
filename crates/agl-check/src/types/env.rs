//! Declared types across the package: type syntax lowered to [`Ty`],
//! function signatures, constructors, record fields and refinements
//! (spec sections 4 and 5).
//!
//! Type syntax nests only inside `< >` and `( )` regions and function-type
//! return links, which the parser bounds (decision P-16), so lowering may
//! recurse; it also stops at [`MAX_WRITTEN_DEPTH`].

use super::serve::Served;
use super::std_sigs::{Owner, StdShape};
use super::ty::{Bound, Def, MAX_DEPTH, Mode, ParamId, Prim, Tri, Ty};
use crate::Unit;
use crate::imports::{FileImports, Target};
use crate::items::{Item, ItemKind, ItemTable};
use crate::modules::Package;
use crate::std_lib;
use crate::syntax::{Ast, BoundRef};
use agl_ir::MAX_REFINEMENT_LEVELS;
use agl_syntax::{Keyword, SyntaxKind, TokenKind};
use std::rc::Rc;

#[cfg(test)]
thread_local! {
    /// The impl-lookup work done on this thread: each entry
    /// [`Env::impl_ids_for`] returns, each entry [`Env::live_impls`] and
    /// [`Env::impls_for`] yield, and each [`Env::iface_member`] call
    /// counts one (#313).
    pub(crate) static LOOKUP_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Whether [`Env::holds`] ran out of refinement hops on this thread
    /// (#511).
    pub(crate) static HOPS_CAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Adds `n` to [`LOOKUP_WORK`] in a test build; nothing otherwise.
#[inline]
fn lookup_work(n: usize) {
    #[cfg(test)]
    LOOKUP_WORK.with(|w| w.set(w.get() + n));
    #[cfg(not(test))]
    let _ = n;
}

/// The most nodes a refinement's substituted base may have
/// in its declaration's own parameters ([`Env::chain`]).
pub(crate) const MAX_BASE_NODES: usize = 1024;

/// How deep [`Env::lower`] follows type syntax: the parser's nesting
/// limit, so a written type lowers whole however its depth compares with
/// [`MAX_DEPTH`].
const MAX_WRITTEN_DEPTH: usize = agl_syntax::MAX_DEPTH as usize;

/// How many nodes larger than the sum a part [`Env::recursive_sum`]
/// follows may be.
const RECURSIVE_SUM_NODES: usize = 64;

/// How many parts [`Env::recursive_sum`] looks at.
const RECURSIVE_SUM_STEPS: usize = 4096;

/// How a refinement declaration's chain of bases ends ([`Env::chain`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChainEnd {
    /// At a type that is not a refinement, a rigid parameter included.
    Rooted,
    /// At a base of more than [`MAX_BASE_NODES`] nodes.
    Large,
    /// At the declaration itself, at any arguments.
    Itself,
    /// At a declaration the walk was told to stop at.
    Stopped,
    /// Still a refinement past [`MAX_REFINEMENT_LEVELS`] levels.
    TooDeep,
}

/// How many nodes `t` has.
pub(crate) fn nodes(t: &Ty) -> usize {
    1 + match t {
        Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => ts.iter().map(nodes).sum(),
        Ty::Fn(ps, r) => ps.iter().map(|(_, p)| nodes(p)).sum::<usize>() + nodes(r),
        _ => 0,
    }
}

/// Whether `t` has more nodes than `left`, which it counts down.
fn over_nodes(t: &Ty, left: &mut usize) -> bool {
    let Some(rest) = left.checked_sub(1) else {
        return true;
    };
    *left = rest;
    match t {
        Ty::Named(_, ts) | Ty::Tuple(ts) | Ty::Union(ts) => ts.iter().any(|x| over_nodes(x, left)),
        Ty::Fn(ps, r) => ps.iter().any(|(_, p)| over_nodes(p, left)) || over_nodes(r, left),
        _ => false,
    }
}

/// The package-wide facts the type pass reads.
pub(crate) struct Env<'a> {
    pub(crate) pkg: &'a Package,
    pub(crate) tables: &'a [ItemTable],
    pub(crate) units: &'a [Unit],
    pub(crate) imports: &'a [FileImports],
    /// The package's deprecated functions.
    pub(crate) deps: &'a crate::deprecate::Deprecations,
    /// The package's items that `impl` lines rely on.
    pub(crate) relied: &'a crate::relied::Relied,
    /// Every `impl I for T` of the package, built by [`Env::index_impls`].
    pub(crate) impls: Vec<ImplEntry>,
    /// The live entries of [`Env::impls`] by key, in package order: only
    /// the blanket ones and those keyed by a type's head can apply to it,
    /// so a lookup need not scan every impl (#47).
    pub(crate) impls_by_key: std::collections::HashMap<ImplKey, Vec<usize>>,
    /// The names written on each type by a module that does not define it,
    /// each with its own report: [`Env::stray`].
    pub(crate) strays: std::collections::HashMap<ImplKey, std::collections::HashSet<String>>,
    /// The refinements and operator interfaces of the [`ImplEntry::inert_op`]
    /// entries, by the refinement's definition: [`Env::poisoned`].
    pub(crate) inert_ops: std::collections::HashSet<(Def, Def)>,
    /// Each type parameter's bounds as written, lowered once: the file's
    /// syntax and the package's items are fixed by the time they are read.
    pub(crate) bound_memo:
        std::cell::RefCell<std::collections::HashMap<ParamId, Rc<[Option<Bound>]>>>,
    /// The module whose file is being checked, where a `Json` bound is
    /// checked unless a caller names one; `None` (lowering) lets every
    /// opaque type count.
    pub(crate) json_home: std::cell::Cell<Option<usize>>,
    /// Whether `agl api` asked for the run: the type pass records the
    /// reach sites only the interface files read (design 069).
    pub(crate) api: bool,
    /// Whether canonical form is judged: only `agl check` reports the
    /// `format` spellings the type pass finds (spec section 14). A run
    /// that does not judge them never produces them, so no other pass
    /// reads one as an earlier report.
    pub(crate) format: bool,
    /// [`Env::wraps_resources`] per package type, by module and name.
    pub(crate) wraps_memo: std::cell::RefCell<std::collections::HashMap<(usize, Rc<str>), bool>>,
    /// [`Env::holds`]'s answer per question and type: a type that grows
    /// its own arguments costs its whole walk budget each time it is asked
    /// about, so each answer is found once per package (#170).
    pub(crate) holds_memo: std::cell::RefCell<std::collections::HashMap<(Leaf, Ty), Tri>>,
    /// [`Env::refinement_lacks`]'s answers.
    pub(crate) lacks_memo:
        std::cell::RefCell<std::collections::HashMap<Def, Option<(String, &'static str)>>>,
    /// [`Env::iface_value`]'s answers; `None` while one is being found.
    pub(crate) value_memo:
        std::cell::RefCell<std::collections::HashMap<Def, Option<Result<(), Unusable>>>>,
    /// [`crate::lower::refinement`]'s answers by unit and `TypeDecl`, so
    /// a `matching` pattern is parsed and compiled once per package.
    pub(crate) refine_memo:
        std::cell::RefCell<std::collections::HashMap<(usize, u32), Option<agl_ir::Refine>>>,
    /// The pure std and prelude signatures (design 027).
    pub(crate) std: super::std_sigs::StdSigs,
    /// Each refinement `TypeDecl`, by unit and node, whose range holds an
    /// error found before the type pass ([`super::refine_decl::check`]):
    /// that error is the root cause, so the level proves and reports
    /// nothing (decision IV-19).
    pub(crate) bad_bounds: std::collections::HashSet<(usize, u32)>,
    /// Each refinement `TypeDecl` on a cycle of bases (E0254): its chain
    /// has no root.
    pub(crate) cyclic: std::collections::HashSet<(usize, u32)>,
    /// Each refinement `TypeDecl` whose own chain, each level's type
    /// arguments put in, never ends (design 498): its base is not a field,
    /// so it has no instantiation cycle of its own.
    pub(crate) endless: std::collections::HashSet<(usize, u32)>,
    /// Each refinement `TypeDecl` whose chain of bases, its own
    /// parameters put in, passes [`MAX_BASE_NODES`] nodes (E0254), or is
    /// built on one: its base is `Unknown`.
    pub(crate) too_large: std::collections::HashSet<(usize, u32)>,
    /// Each `PathType` node, by unit and node, whose chain of refinement
    /// bases is too deep and has its E0254 at its use
    /// ([`super::deep_uses::check`]): it lowers to `Unknown`.
    pub(crate) deep_uses: std::cell::RefCell<std::collections::HashSet<(usize, u32)>>,
    /// The member mistakes already reported in each unit's refinement
    /// bounds, so its body does not report one again (N-17).
    pub(crate) bound_members: std::cell::RefCell<std::collections::HashMap<usize, MemberSeen>>,
    /// The unit and byte offset `agl query interval` asks about.
    pub(crate) interval_at: Option<(usize, u32)>,
    /// Whether `agl query copies` asks for [`super::Facts::item_changes`].
    pub(crate) copies: bool,
    /// Whether the summary asks for [`super::Facts::req_calls`].
    pub(crate) safeguards: bool,
}

/// Why an interface is not the type of a value (decision IF-1).
#[derive(Clone, Debug)]
pub(crate) enum Unusable {
    /// It belongs to the library named, not to a package.
    Library(&'static str),
    /// It declares no function.
    Empty,
    /// The first of its functions that a value of it could not call, and
    /// why, worded to follow "its `f`".
    Function(String, &'static str),
}

/// Member diagnostics already reported in one file: (type, member,
/// message).
pub(crate) type MemberSeen = std::collections::HashSet<(String, String, String)>;

/// What an `impl I for T` applies to.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ImplKey {
    /// A named type, whatever its arguments.
    Named(Def),
    /// A primitive type.
    Prim(Prim),
    /// A tuple of this many elements, whatever their types.
    Tuple(usize),
    /// `()`.
    Unit,
    /// A parameter of the `impl` itself: every type.
    Blanket,
    /// A function type or a union: checked for conformance and placement,
    /// never found by member lookup.
    Other,
}

/// One `impl I for T`, ready for member lookup.
pub(crate) struct ImplEntry {
    pub(crate) key: ImplKey,
    /// The lowered target, with the `impl`'s own parameters free.
    pub(crate) target: Ty,
    /// The `ImplDecl`, which owns those parameters, and its unit.
    pub(crate) node: u32,
    pub(crate) unit: usize,
    /// The interface: its definition, when it lowers to one.
    pub(crate) iface: Option<Def>,
    /// The interface's type arguments, with the `impl`'s parameters free.
    pub(crate) iface_args: Vec<Ty>,
    /// The module the `impl` is in.
    pub(crate) module: usize,
    /// The base, when the target is a refinement whose base already
    /// implements the interface, or the root when the interface is an
    /// operator's (E0231): the entry takes no part in lookup, so the
    /// refinement is judged by its base everywhere.
    pub(crate) over_base: Option<Ty>,
    /// An operator's interface on a refinement whose root lacks it: the
    /// impl would never run (DOC-SPEC 12), and its uses add nothing
    /// ([`Env::poisoned`]).
    pub(crate) inert_op: bool,
}

/// Whether `iface` is the interface of an operator: `Add`, `Sub`, `Mul`
/// or `Ord` (DOC-SPEC 6).
pub(crate) fn is_operator_iface(iface: &Def) -> bool {
    matches!(iface, Def::Prelude("Add" | "Sub" | "Mul" | "Ord"))
}

/// The methods of the prelude interfaces (spec sections 6 and 13).
pub(crate) const PRELUDE_IFACE_METHODS: &[(&str, &[&str])] = &[
    ("Ord", &["cmp"]),
    ("Show", &["show"]),
    ("Add", &["add"]),
    ("Sub", &["sub"]),
    ("Mul", &["mul"]),
    ("Data", &[]),
    ("Json", &[]),
];

/// Where a type is written: its file, the type parameters in scope
/// (owning node and names, outermost first), and what `Self` means.
#[derive(Clone, Default)]
pub(crate) struct Scope {
    pub(crate) unit: usize,
    pub(crate) tparams: Vec<(u32, Vec<String>)>,
    pub(crate) self_ty: Option<Ty>,
}

/// One parameter of a signature.
#[derive(Clone, Debug)]
pub(crate) struct Param {
    /// The `Param` node, or 0 for a parameter with no declaration.
    pub(crate) node: u32,
    pub(crate) name: String,
    /// Written after `;`.
    pub(crate) labeled: bool,
    pub(crate) mode: Mode,
    pub(crate) ty: Ty,
}

/// A callable's signature, with its type parameters still free.
#[derive(Clone, Debug)]
pub(crate) struct Sig {
    pub(crate) params: Vec<Param>,
    pub(crate) result: Ty,
    pub(crate) tparams: Vec<ParamId>,
    /// The receiver's mode and type, for a method.
    pub(crate) receiver: Option<(Mode, Ty)>,
}

/// What [`Env::holds`] looks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Leaf {
    /// What `let _ =` must not discard: a `Result`, a task or a resource.
    Discard,
    /// A resource or a task.
    Resource,
    /// A resource, not counting tasks: what is linear (spec section 10,
    /// rule 1).
    Linear,
    /// A resource whose type declares `requires`, or a value that holds
    /// one: what must be finished on every normal exit (spec section 10,
    /// rule 4; decision RS-11).
    Required,
    /// What `Data` excludes: a function, a handle or capability, a
    /// resource or task, a `Seq`, a type parameter without `Data`
    /// (DOC-SPEC 6, IMP-23).
    NotData,
    /// What `Json` excludes: what `Data` does, an error union, and an
    /// opaque type of a module other than `home`, when there is one
    /// (DOC-SPEC 4, Generics).
    NotJson { home: Option<usize> },
    /// What the contents of a `Locked` must not hold: a function, a handle
    /// (`Sender`, `Receiver`, `Locked`, `Reply`), a `Seq`, or a type
    /// parameter without `Data` (spec section 10, "No cycles"; E0610).
    Unlockable,
    /// What a channel's message must not hold: a function, a `Receiver`,
    /// a `Seq`, or a type parameter without `Data` (E0611).
    Unsendable,
}

/// The opaque std types with no JSON codec: every other opaque std type
/// is a handle, or `time.Instant` or `time.Duration`, which have one.
/// `rand.Seeded` is Data, but an opaque std type has no codec outside its
/// module (DOC-SPEC 4, design 040), and nor have the types of
/// `collections`: a decoded id would be a forged one (design 939).
const STD_NO_CODEC: &[(&str, &str)] = &[
    ("c", "Str"),
    ("rand", "Seeded"),
    ("collections", "Slots"),
    ("collections", "Id"),
    ("collections", "Deque"),
    ("collections", "Heap"),
    ("collections", "Lru"),
    ("collections", "SortedMap"),
    ("collections", "SortedSet"),
];

/// Whether prelude type `name` is a capability or a handle, never `Data`
/// (decision GN-6).
fn not_data_prelude(name: &str) -> bool {
    std_lib::CAPABILITIES.contains(&name)
        || matches!(name, "Seq" | "Task" | "Sender" | "Receiver" | TEST)
}

/// The std handle types, never `Data` (DOC-SPEC 8, Handles). `Sender`
/// and `Receiver` are the prelude's (decision SL-31).
const STD_HANDLES: &[&str] = &["Locked", "Reply"];

/// The state of one [`Env::holds`] walk: the package types on the path,
/// the answers already found, so a type graph is walked once, and how
/// many instances of each generic package type the walk has opened.
#[derive(Default)]
struct Walked {
    path: Vec<Ty>,
    done: std::collections::HashMap<Ty, Tri>,
    opened: std::collections::HashMap<(usize, Rc<str>), usize>,
}

/// The most instances of one package type one [`Env::holds`] walk opens
/// inside another instance of the same type.
/// Answers are kept per type, so only a generic type that grows its own
/// arguments in more than one way meets this many: each level of
/// `type P<T> = { a: Option<P<List<T>>>, b: Option<P<Set<T>>> }` doubles
/// the instances, and the depth cap alone lets them reach 2^16 (#170).
/// Only an instance with one of its own type on the path counts, so a
/// type that does not hold itself is always judged in full.
const INSTANCE_BUDGET: usize = 256;

/// The std resource types that declare `requires`, with the names they
/// list (spec section 13); a unit test holds this list to the std text.
pub(crate) const STD_REQUIRED: &[(&str, &str, &[&str])] = &[("stream", "Writer", &["finish"])];

/// The std resource types whose own finishing method runs a named method
/// of their argument, with those names: `Writer.finish` flushes, then
/// finishes the sink (DOC-SPEC 10, std.stream), so a sink that requires
/// `finish` is finished through it (decision RS-11, #303).
const STD_RUNS_ARG: &[(&str, &str, &[&str])] = &[("stream", "Writer", &["finish"])];

pub(crate) const STD_RESOURCES: &[(&str, &str)] = &[
    ("stream", "Reader"),
    ("stream", "Writer"),
    ("stream", "Boxed"),
    ("stream", "Memory"),
    ("fs", "File"),
    ("net", "Conn"),
    ("net", "Listener"),
    ("net", "Incoming"),
    ("net", "Outgoing"),
    ("http", "Body"),
    ("http", "Responder"),
];

/// The prelude's generic types and how many type arguments each takes;
/// every other prelude type takes none.
const PRELUDE_ARITY: &[(&str, usize)] = &[
    ("List", 1),
    ("Map", 2),
    ("Set", 1),
    ("Option", 1),
    ("Result", 2),
    ("Task", 1),
    ("Sender", 1),
    ("Receiver", 1),
    ("Seq", 1),
    ("Timed", 1),
    ("Group", 1),
];

impl<'a> Env<'a> {
    /// Fills [`Env::impls`] from the item tables.
    pub(crate) fn index_impls(&mut self) {
        let tables: &'a [ItemTable] = self.tables;
        let mut out = Vec::new();
        for (module, tb) in tables.iter().enumerate() {
            for imp in &tb.impls {
                if let Some(e) = self.impl_entry(module, imp) {
                    out.push(e);
                }
            }
        }
        self.impls = out;
        for tb in tables {
            for (name, it) in &tb.strays {
                if let Some(k) = impl_key(&self.owner_head(it.unit, it.owner)) {
                    self.strays.entry(k).or_default().insert(name.clone());
                }
            }
        }
        // Judging the flags below looks impls up through the index.
        self.key_impls();
        // A refinement's impl never applies to its base, so judging every
        // entry with no flag set yet is exact.
        let flags: Vec<(Option<Ty>, bool)> =
            self.impls.iter().map(|e| self.judge_base(e)).collect();
        for (e, (f, inert)) in self.impls.iter_mut().zip(flags) {
            e.over_base = f;
            e.inert_op = inert;
        }
        self.inert_ops = self
            .impls
            .iter()
            .filter(|e| e.inert_op)
            .filter_map(|e| match (&e.target, &e.iface) {
                (Ty::Named(d, _), Some(i)) => Some((d.clone(), i.clone())),
                _ => None,
            })
            .collect();
        self.key_impls();
    }

    /// Fills [`Env::impls_by_key`] from the live entries of [`Env::impls`].
    fn key_impls(&mut self) {
        let mut by_key: std::collections::HashMap<ImplKey, Vec<usize>> = Default::default();
        for (i, e) in self.impls.iter().enumerate() {
            if e.over_base.is_none() {
                by_key.entry(e.key.clone()).or_default().push(i);
            }
        }
        self.impls_by_key = by_key;
    }

    /// [`ImplEntry::over_base`] and [`ImplEntry::inert_op`] for `e`. An
    /// operand of an operator is always read at its base type (DOC-SPEC
    /// 12), so an `impl` of `Add`, `Sub`, `Mul` or `Ord` on a refinement
    /// whose root lacks it would never run: it is set aside at the root.
    fn judge_base(&self, e: &ImplEntry) -> (Option<Ty>, bool) {
        if let Some(b) = self.refined_base_of(e) {
            return (Some(b), false);
        }
        let Some(iface) = e.iface.as_ref().filter(|i| is_operator_iface(i)) else {
            return (None, false);
        };
        if super::impls::is_misplaced(e)
            || self
                .refinement_base(&e.target)
                .is_none_or(|b| b == e.target)
        {
            return (None, false);
        }
        let root = self.root(&e.target);
        // A base that did not resolve has its own diagnostic.
        if super::ty::has_unknown(&root, 0)
            || self.implements(&root, &Bound::bare(iface.clone())) != Tri::No
        {
            return (None, false);
        }
        (Some(root), true)
    }

    /// Whether interface `iface` at `t` has a set-aside operator `impl`
    /// as its root cause (decision OP-R2): `t`, or a refinement between
    /// `t` and its root, is the target of an [`ImplEntry::inert_op`]
    /// entry of `iface`. Its uses then report nothing more.
    pub(crate) fn poisoned(&self, t: &Ty, iface: &Def) -> bool {
        !self.inert_ops.is_empty()
            && self.levels(t).any(|l| {
                matches!(&l, Ty::Named(d, _) if self.inert_ops.contains(&(d.clone(), iface.clone())))
            })
    }

    /// Whether method `member` of `t` belongs to an operator interface
    /// that is [`Env::poisoned`] at `t`.
    pub(crate) fn poisoned_member(&self, t: &Ty, member: &str) -> bool {
        !self.inert_ops.is_empty()
            && PRELUDE_IFACE_METHODS.iter().any(|(i, ms)| {
                ms.contains(&member)
                    && is_operator_iface(&Def::Prelude(i))
                    && self.poisoned(t, &Def::Prelude(i))
            })
    }

    /// The base of `e`'s target when `e` implements, for a refinement, an
    /// interface its base already implements, built in or by an `impl`
    /// (spec section 6, Coherence): a refinement is its base with a
    /// constraint, and there is no specialization.
    fn refined_base_of(&self, e: &ImplEntry) -> Option<Ty> {
        let iface = e.iface.as_ref()?;
        if super::is_marker(iface) || super::impls::is_misplaced(e) {
            return None;
        }
        let base = self.refinement_base(&e.target).filter(|b| *b != e.target)?;
        // A chain on a cycle, or too deep, has its own E0254, and no base
        // to judge.
        if self.meets_cycle(&e.target) {
            return None;
        }
        // Only the root implements `Add`, `Sub` and `Mul` (DOC-SPEC 12).
        if super::bounds::is_arithmetic(iface) {
            let root = self.root(&base);
            let b = Bound::bare(iface.clone());
            return (self.implements(&root, &b) == Tri::Yes).then_some(root);
        }
        // A refinement does not take another interface that hands back
        // `Self` from its base, so any refinement up the chain, or the
        // root, may hold the first `impl` (IV-14).
        if self.refinement_lacks(iface) {
            return self.levels(&base).find(|t| {
                if self.iface_arity(iface) == 0 {
                    self.implements(t, &Bound::bare(iface.clone())) == Tri::Yes
                } else {
                    self.implemented_as(t, iface).is_some()
                }
            });
        }
        if self.iface_arity(iface) == 0 {
            let b = Bound {
                iface: iface.clone(),
                args: Vec::new(),
            };
            return (self.implements(&base, &b) == Tri::Yes).then_some(base);
        }
        // A type implements an interface once, whatever its arguments
        // (decision IM-1): any arguments the base has count.
        let any = self
            .levels(&base)
            .any(|t| self.implemented_as(&t, iface).is_some());
        any.then_some(base)
    }

    /// The entries that take part in lookup: all but those [`ImplEntry::over_base`].
    pub(crate) fn live_impls(&self) -> impl Iterator<Item = &ImplEntry> {
        self.impls
            .iter()
            .filter(|e| e.over_base.is_none())
            .inspect(|_| lookup_work(1))
    }

    /// The indices of the live entries that may apply to one of `ts`, in
    /// package order: the blanket ones, and those keyed by a type's head.
    /// Every other entry's key rules it out (`fit_impl`, `target_fits`).
    pub(crate) fn impl_ids_for(&self, ts: &[Ty]) -> Vec<usize> {
        let mut ids: Vec<usize> = std::iter::once(Some(ImplKey::Blanket))
            .chain(ts.iter().map(impl_key))
            .flatten()
            .filter_map(|k| self.impls_by_key.get(&k))
            .flatten()
            .copied()
            .collect();
        ids.sort_unstable();
        ids.dedup();
        lookup_work(ids.len());
        ids
    }

    /// The live entries that may apply to `t`, in package order: see
    /// [`Env::impl_ids_for`].
    pub(crate) fn impls_for(&self, t: &Ty) -> impl Iterator<Item = &ImplEntry> {
        let bucket = |k: Option<ImplKey>| {
            k.and_then(|k| self.impls_by_key.get(&k))
                .map_or(&[][..], Vec::as_slice)
        };
        // Two sorted buckets, merged without allocating: this runs for
        // every member lookup and bound check.
        let (mut a, mut b) = (bucket(Some(ImplKey::Blanket)), bucket(impl_key(t)));
        std::iter::from_fn(move || {
            let next = match (a.first(), b.first()) {
                (Some(&x), Some(&y)) if x <= y => {
                    a = a.get(1..).unwrap_or_default();
                    x
                }
                (_, Some(&y)) => {
                    b = b.get(1..).unwrap_or_default();
                    y
                }
                (Some(&x), None) => {
                    a = a.get(1..).unwrap_or_default();
                    x
                }
                (None, None) => return None,
            };
            Some(next)
        })
        .filter_map(|i| self.impls.get(i))
        .inspect(|_| lookup_work(1))
    }

    fn impl_entry(&self, module: usize, imp: &crate::items::ImplFor) -> Option<ImplEntry> {
        let ast = self.ast(imp.unit)?;
        let sc = self.impl_scope(imp.unit, imp.node);
        let target = sc.self_ty.clone()?;
        let key = match &target {
            Ty::Named(d, _) => ImplKey::Named(d.clone()),
            Ty::Prim(p) => ImplKey::Prim(*p),
            Ty::Tuple(ts) => ImplKey::Tuple(ts.len()),
            Ty::Unit => ImplKey::Unit,
            Ty::Param(p) if p.owner == imp.node => ImplKey::Blanket,
            Ty::Fn(..) | Ty::Union(_) => ImplKey::Other,
            _ => return None,
        };
        let iface_node = ast
            .nodes(imp.node)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))?;
        // A name that is not an interface has its E0199 (decision IM-8).
        let (iface, iface_args) = match self.lower_iface(&sc, iface_node) {
            Ty::Named(d, args) if self.is_iface(&d) => (Some(d), args),
            _ => (None, Vec::new()),
        };
        Some(ImplEntry {
            key,
            target,
            node: imp.node,
            unit: imp.unit,
            iface,
            iface_args,
            module,
            over_base: None,
            inert_op: false,
        })
    }

    /// The bounds of type parameter `p`: its declared bounds, or for an
    /// interface's `Self` that interface over its own parameters. A bound
    /// that does not resolve to an interface, or gives the wrong number of
    /// type arguments, drops out (it has its E0199 or E0200); of one
    /// interface named twice the first stays (it has its E0196).
    pub(crate) fn bounds(&self, p: &ParamId) -> Vec<Bound> {
        let mut out: Vec<Bound> = Vec::new();
        for b in self.written_bounds(p).iter().flatten() {
            if !out.iter().any(|x| x.iface == b.iface) {
                out.push(b.clone());
            }
        }
        out
    }

    /// Each bound of `p` as written, `None` where it drops out; memoised.
    fn written_bounds(&self, p: &ParamId) -> Rc<[Option<Bound>]> {
        if super::std_sigs::is_std_param(p) {
            return self.std.bounds(p).into_iter().map(Some).collect();
        }
        if p.unit == usize::MAX && p.owner == TEST_OWNER {
            // Every type parameter of a `Test` method is `T: Data`.
            return Rc::from(vec![Some(Bound {
                iface: Def::Prelude("Data"),
                args: Vec::new(),
            })]);
        }
        if let Some(r) = self.bound_memo.borrow().get(p) {
            return Rc::clone(r);
        }
        let r: Rc<[Option<Bound>]> = self.lower_written_bounds(p).into();
        self.bound_memo
            .borrow_mut()
            .insert(p.clone(), Rc::clone(&r));
        r
    }

    fn lower_written_bounds(&self, p: &ParamId) -> Vec<Option<Bound>> {
        let Some(ast) = self.ast(p.unit) else {
            return Vec::new();
        };
        if p.index == usize::MAX {
            let own = ast
                .upper(p.owner)
                .zip(self.module_of(p.unit))
                .map(|(t, m)| {
                    let names = Self::tparam_names(&ast, p.owner);
                    Bound {
                        iface: Def::Pkg {
                            module: m,
                            name: Rc::from(ast.text(t)),
                        },
                        args: self
                            .param_ids(p.unit, p.owner, &names)
                            .into_iter()
                            .map(Ty::Param)
                            .collect(),
                    }
                });
            return vec![own];
        }
        let Some(param) = ast
            .node_of(p.owner, SyntaxKind::TypeParams)
            .and_then(|tp| ast.nodes(tp).nth(p.index))
        else {
            return Vec::new();
        };
        let sc = self.param_scope(p.unit, p.owner);
        ast.bounds(param)
            .into_iter()
            .map(|b| self.lower_bound(&sc, &ast, b))
            .collect()
    }

    /// A written bound: its interface, and its type arguments lowered in
    /// `sc`. `None` when it names no interface or gives the wrong number of
    /// arguments (decision GN-22).
    pub(crate) fn lower_bound(&self, sc: &Scope, ast: &Ast<'_>, b: BoundRef) -> Option<Bound> {
        let iface = self
            .bound_def(sc.unit, b.qual, b.name)
            .filter(|d| self.is_iface(d))?;
        let args: Vec<Ty> = ast
            .type_args(b.node)
            .into_iter()
            .map(|c| self.lower_at(sc, c, 1))
            .collect();
        (args.len() == self.iface_arity(&iface)).then_some(Bound { iface, args })
    }

    /// The number of type parameters interface `d` declares.
    pub(crate) fn iface_arity(&self, d: &Def) -> usize {
        match d {
            Def::Pkg { module, name } => self
                .table(*module)
                .and_then(|tb| tb.types.get(&**name))
                .and_then(|it| Some(Self::tparam_names(&self.ast(it.unit)?, it.node).len()))
                .unwrap_or(0),
            _ => 0,
        }
    }

    /// A bound on `iface` with every argument undecided, as an interface
    /// path `Conv.conv(x)` asks. For an interface with parameters,
    /// `implements` answers it `No` or `Unknown`, never `Yes`: test it
    /// with `== No` or `!= No` only.
    pub(crate) fn any_args(&self, iface: &Def) -> Bound {
        Bound {
            iface: iface.clone(),
            args: vec![Ty::Unknown; self.iface_arity(iface)],
        }
    }

    /// The scope a declaration's type parameters and their bounds are
    /// read in: the enclosing `impl` line's, interface's or method's
    /// `Owner`'s (the top-level item whose preorder range holds `owner`),
    /// then `owner`'s own.
    pub(crate) fn param_scope(&self, unit: usize, owner: u32) -> Scope {
        let mut sc = Scope {
            unit,
            ..Scope::default()
        };
        let Some(ast) = self.ast(unit) else {
            return sc;
        };
        let iface_scope = |o: u32| Scope {
            unit,
            tparams: vec![(o, Self::tparam_names(&ast, o))],
            self_ty: Some(Ty::Param(ParamId {
                unit,
                owner: o,
                index: usize::MAX,
                name: Rc::from("Self"),
            })),
        };
        let outer = ast
            .tree()
            .root()
            .and_then(|r| ast.nodes(r).take_while(|&i| i <= owner).last());
        if let Some(own) = outer.and_then(|o| self.item_scope(unit, o)) {
            sc = own;
        }
        for o in outer
            .into_iter()
            .chain((outer != Some(owner)).then_some(owner))
            .filter(|&o| ast.kind(o) != Some(SyntaxKind::Owner))
        {
            match ast.kind(o) {
                Some(SyntaxKind::ImplDecl) => sc = self.impl_scope(unit, o),
                Some(SyntaxKind::InterfaceDecl) => sc = iface_scope(o),
                _ if o == owner => sc.tparams.push((o, Self::tparam_names(&ast, o))),
                _ => {}
            }
        }
        sc
    }

    /// What a bound written `q.t` or `t` in `unit` names: an imported
    /// module's item, this module's type or interface, or a prelude
    /// interface. Whether it is an interface is the caller's question.
    pub(crate) fn bound_def(&self, unit: usize, q: Option<u32>, t: u32) -> Option<Def> {
        let ast = self.ast(unit)?;
        let name = ast.text(t);
        match q {
            Some(q) => match self.import(unit, ast.text(q)) {
                Some(Target::Module(m)) => Some(Def::Pkg {
                    module: m,
                    name: Rc::from(name),
                }),
                // `stream.Source` (decision SL-28).
                Some(Target::Std(sm)) => crate::std_lib::STD_INTERFACES
                    .iter()
                    .find(|(m, n)| *m == sm.name && *n == name)
                    .map(|(m, n)| Def::Std(m, n)),
                _ => None,
            },
            None => match self.module_of(unit) {
                Some(m) if self.table(m).is_some_and(|tb| tb.types.contains_key(name)) => {
                    Some(Def::Pkg {
                        module: m,
                        name: Rc::from(name),
                    })
                }
                _ => PRELUDE_IFACE_METHODS
                    .iter()
                    .find(|(i, _)| *i == name)
                    .map(|(i, _)| Def::Prelude(i)),
            },
        }
    }

    /// Whether `d` names an interface.
    pub(crate) fn is_iface(&self, d: &Def) -> bool {
        match d {
            Def::Prelude(n) => PRELUDE_IFACE_METHODS.iter().any(|(i, _)| i == n),
            Def::Pkg { module, name } => self
                .table(*module)
                .and_then(|tb| tb.types.get(&**name))
                .is_some_and(|it| it.kind == crate::items::ItemKind::Interface),
            Def::Std(m, n) => self.std.iface(m, n).is_some(),
        }
    }

    /// Whether interface `d` is the type of a value (decision IF-1): a
    /// package's own, with at least one function, each of which takes
    /// `self`, names `Self` nowhere else, and gives back no second-class
    /// value, which no function value may return.
    pub(crate) fn iface_value(&self, d: &Def) -> Result<(), Unusable> {
        let known = self.value_memo.borrow().get(d).cloned();
        match known {
            Some(Some(r)) => return r,
            // Asked for by its own signatures, whose use of `Self` does not
            // rest on the answer.
            Some(None) => return Ok(()),
            None => {}
        }
        self.value_memo.borrow_mut().insert(d.clone(), None);
        let r = self.judge_iface_value(d);
        let kept = Some(r.clone());
        self.value_memo.borrow_mut().insert(d.clone(), kept);
        r
    }

    fn judge_iface_value(&self, d: &Def) -> Result<(), Unusable> {
        let (module, name) = match d {
            Def::Pkg { module, name } => (module, name),
            Def::Prelude(_) => return Err(Unusable::Library("the prelude")),
            Def::Std(..) => return Err(Unusable::Library("the standard library")),
        };
        let names = self.iface_methods(*module, name).unwrap_or_default();
        if names.is_empty() {
            return Err(Unusable::Empty);
        }
        for m in names {
            let IfaceMember::Fn(sig) = self.iface_member(d, &m) else {
                continue;
            };
            let me = sig.tparams.last();
            let holds = |t: &Ty| super::ty::find_param(t, 0, &|p| Some(p) == me).is_some();
            let why = match sig.receiver {
                None => "takes no `self`",
                Some((Mode::Mut, _)) => "takes `mut self`",
                Some((Mode::Take, _)) => "takes `take self`",
                Some(_) if holds(&sig.result) => "returns `Self`",
                Some(_) if sig.params.iter().any(|p| holds(&p.ty)) => "takes another `Self`",
                Some(_) if self.second_class(&sig.result) => {
                    "returns a second-class value, which no function value may return"
                }
                Some(_) => continue,
            };
            return Err(Unusable::Function(m, why));
        }
        Ok(())
    }

    /// Whether `t` is the type of an interface's values. Only a usable
    /// interface is lowered to a type ([`Env::iface_value`]).
    pub(crate) fn is_iface_type(&self, t: &Ty) -> bool {
        matches!(t, Ty::Named(d @ Def::Pkg { .. }, _) if self.is_iface(d))
    }

    /// What to do where a value of `t`, when that is an interface's type,
    /// needs prelude interface `needed`, which it cannot implement (decision
    /// IF-3).
    pub(crate) fn iface_lacks(&self, unit: usize, t: &Ty, needed: &'static str) -> Option<String> {
        let Ty::Named(d, _) = t else { return None };
        if !self.is_iface_type(t) {
            return None;
        }
        let why = "an interface value implements no interface";
        let methods = self.iface_fn_names(&Def::Prelude(needed));
        Some(match methods.first() {
            None => why.to_string(),
            Some(m) if self.iface_fn_names(d).contains(m) => format!("{why}; call its `{m}`"),
            Some(m) => {
                let name = self.def_name(unit, d);
                format!("{why}; declare `{m}` in `{name}` and call it")
            }
        })
    }

    /// Whether `t` is a type declared with `type`, so it may be a union
    /// member (DOC-SPEC 4, decisions UN-10, IF-10): a package or std type,
    /// or a prelude sum. Refinements are judged by their base.
    pub(crate) fn nominal(&self, t: &Ty) -> bool {
        match t {
            Ty::Named(Def::Pkg { .. }, _) => !self.is_iface_type(t),
            Ty::Named(Def::Std(..), _) => true,
            Ty::Named(Def::Prelude(n), _) => {
                ["Cancelled", "Trap", "Ordering", "TrapKind"].contains(n)
            }
            _ => false,
        }
    }

    /// The functions of interface type `t` in declaration order, each as
    /// the function value `t` holds: `t`'s arguments put in, the receiver
    /// left out.
    pub(crate) fn iface_fields(&self, t: &Ty) -> Option<Vec<(String, Ty)>> {
        let Ty::Named(iface @ Def::Pkg { module, name }, args) = t else {
            return None;
        };
        let b = Bound {
            iface: iface.clone(),
            args: args.clone(),
        };
        let one = |m: String| {
            let sig = self.bound_member(&b, &m, t)?;
            let params = sig.params.into_iter().map(|p| (p.mode, p.ty)).collect();
            Some((m, Ty::Fn(params, Box::new(sig.result))))
        };
        let names = self.iface_methods(*module, name)?;
        Some(names.into_iter().filter_map(one).collect())
    }

    /// Whether a refinement does not implement `iface`, though its base
    /// may: `iface` has a member that returns `Self` (in its result, as in
    /// `-> Option<Self>` too) or takes `mut self`, a `mut` parameter
    /// holding `Self`, or a function holding `Self`, so a call through it could hand back or write back a
    /// value of the refinement that nothing proved (DOC-SPEC 12, rev 478;
    /// decision IV-14). `Add`, `Sub` and `Mul` are such interfaces; `Data`,
    /// `Json`, `Show` and `Ord` are not.
    pub(crate) fn refinement_lacks(&self, iface: &Def) -> bool {
        self.refinement_lack(iface).is_some()
    }

    /// Why a refinement does not implement `iface` ([`Env::refinement_lacks`]):
    /// the first member that disqualifies it, and how, worded to follow "its
    /// member `m`" (decision IV-22m).
    pub(crate) fn refinement_lack(&self, iface: &Def) -> Option<(String, &'static str)> {
        if let Some(r) = self.lacks_memo.borrow().get(iface) {
            return r.clone();
        }
        let r = self.yields_self(iface);
        self.lacks_memo
            .borrow_mut()
            .insert(iface.clone(), r.clone());
        r
    }

    fn yields_self(&self, iface: &Def) -> Option<(String, &'static str)> {
        let names: Vec<String> = match iface {
            Def::Prelude(n) => PRELUDE_IFACE_METHODS
                .iter()
                .find(|(i, _)| i == n)
                .map(|(_, ms)| ms.iter().map(|m| (*m).to_string()).collect())
                .unwrap_or_default(),
            Def::Pkg { module, name } => self.iface_methods(*module, name).unwrap_or_default(),
            Def::Std(m, n) => self.std_iface_methods(m, n),
        };
        names.into_iter().find_map(|m| {
            let IfaceMember::Fn(sig) = self.iface_member(iface, &m) else {
                return None;
            };
            let me = sig.tparams.last()?;
            let holds = |t: &Ty| super::ty::find_param(t, 0, &|p| p == me).is_some();
            let why = if holds(&sig.result) {
                "returns `Self`"
            } else if matches!(sig.receiver, Some((Mode::Mut, _))) {
                "takes `mut self`"
            } else if sig
                .params
                .iter()
                .any(|p| p.mode == Mode::Mut && holds(&p.ty))
            {
                "takes `Self` as `mut`"
            } else if sig.params.iter().any(|p| fn_holds(&p.ty, me, 0)) {
                "takes `Self` inside a function type"
            } else {
                return None;
            };
            Some((m, why))
        })
    }

    /// The function names std interface `module.name` declares.
    pub(crate) fn std_iface_methods(&self, module: &str, name: &str) -> Vec<String> {
        self.std
            .iface(module, name)
            .into_iter()
            .flatten()
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// The method names a package interface declares.
    pub(crate) fn iface_methods(&self, module: usize, name: &str) -> Option<Vec<String>> {
        let it = self.table(module)?.types.get(name)?;
        let ast = self.ast(it.unit)?;
        if ast.kind(it.node) != Some(SyntaxKind::InterfaceDecl) {
            return None;
        }
        Some(
            ast.nodes(it.node)
                .filter(|&f| ast.kind(f) == Some(SyntaxKind::FnSig))
                .filter_map(|f| ast.lower(f))
                .map(|t| ast.text(t).to_string())
                .collect(),
        )
    }

    /// What interface `iface` declares as `member` (design 015): a
    /// function's signature with the interface's parameters and `Self`
    /// free, `Self` last of its `tparams`; or a law.
    pub(crate) fn iface_member(&self, iface: &Def, member: &str) -> IfaceMember {
        lookup_work(1);
        match iface {
            Def::Prelude(name) => {
                prelude_iface_sig(name, member).map_or(IfaceMember::Nothing, IfaceMember::Fn)
            }
            Def::Pkg { module, name } => self.pkg_iface_member(*module, name, member),
            Def::Std(m, n) => self
                .std
                .iface(m, n)
                .into_iter()
                .flatten()
                .find(|(x, _)| x == member)
                .map_or(IfaceMember::Nothing, |(_, sig)| {
                    IfaceMember::Fn(Sig::clone(sig))
                }),
        }
    }

    fn pkg_iface_member(&self, module: usize, name: &str, member: &str) -> IfaceMember {
        let Some(it) = self.table(module).and_then(|tb| tb.types.get(name)) else {
            return IfaceMember::Nothing;
        };
        let Some(ast) = self.ast(it.unit) else {
            return IfaceMember::Nothing;
        };
        let named = |f: u32| ast.lower(f).is_some_and(|t| ast.text(t) == member);
        let mut decls = ast.nodes(it.node);
        let Some(f) = decls.find(|&f| {
            matches!(ast.kind(f), Some(SyntaxKind::FnSig | SyntaxKind::LawDecl)) && named(f)
        }) else {
            return IfaceMember::Nothing;
        };
        if ast.kind(f) == Some(SyntaxKind::LawDecl) {
            return IfaceMember::Law;
        }
        let self_id = ParamId {
            unit: it.unit,
            owner: it.node,
            index: usize::MAX,
            name: Rc::from("Self"),
        };
        let sc = Scope {
            unit: it.unit,
            tparams: vec![(it.node, Self::tparam_names(&ast, it.node))],
            self_ty: Some(Ty::Param(self_id.clone())),
        };
        let mut sig = self.sig(it.unit, f, Some(&sc));
        sig.tparams.push(self_id);
        IfaceMember::Fn(sig)
    }

    pub(crate) fn ast(&self, unit: usize) -> Option<Ast<'a>> {
        self.units.get(unit).and_then(Unit::ast)
    }

    pub(crate) fn module_of(&self, unit: usize) -> Option<usize> {
        self.pkg.module_of.get(unit).copied()
    }

    pub(crate) fn table(&self, module: usize) -> Option<&'a ItemTable> {
        self.tables.get(module)
    }

    /// The import of `unit` bound to `name`.
    pub(crate) fn import(&self, unit: usize, name: &str) -> Option<Target> {
        let imps = self.imports.get(unit)?;
        let i = *imps.by_name.get(name)?;
        imps.list.get(i).map(|imp| imp.target)
    }

    /// The qualifier `unit` binds to package module `module`: its alias or
    /// last segment, when the file imports it.
    pub(crate) fn qualifier_in(&self, unit: usize, module: usize) -> Option<&str> {
        self.imports
            .get(unit)?
            .list
            .iter()
            .find_map(|imp| match imp.target {
                Target::Module(m) if m == module && imp.binds => Some(imp.name.as_str()),
                _ => None,
            })
    }

    /// The qualifier `unit` binds to std module `module`, when the file
    /// imports it.
    pub(crate) fn std_qualifier_in(&self, unit: usize, module: &str) -> Option<&str> {
        self.imports
            .get(unit)?
            .list
            .iter()
            .find_map(|imp| match imp.target {
                Target::Std(sm) if sm.name == module && imp.binds => Some(imp.name.as_str()),
                _ => None,
            })
    }

    /// How a message in `unit` writes a type with no variables.
    pub(crate) fn show_ty(&self, unit: usize, t: &Ty) -> String {
        let mut s = String::new();
        super::ty::write_ty(&mut s, t, &|_| None, &|d| self.def_name(unit, d), 0);
        s
    }

    /// The display of a definition as `unit` would write it.
    pub(crate) fn def_name(&self, unit: usize, d: &Def) -> String {
        match d {
            Def::Prelude(n) => (*n).to_string(),
            Def::Std(m, n) => format!("{m}.{n}"),
            Def::Pkg { module, name } => {
                if self.module_of(unit) == Some(*module) {
                    return name.to_string();
                }
                let path = self.pkg.modules.get(*module).map(|m| m.path.as_str());
                let seg = self
                    .qualifier_in(unit, *module)
                    .or_else(|| path.and_then(|p| p.rsplit('.').next()))
                    .unwrap_or_default();
                format!("{seg}.{name}")
            }
        }
    }

    // ---- type syntax ----

    /// Lowers the type node `n` of `sc.unit`. An interface named as a type
    /// is `Unknown`: it has its E0199 (decision IM-8).
    pub(crate) fn lower(&self, sc: &Scope, n: u32) -> Ty {
        self.lower_at(sc, n, 0)
    }

    /// Lowers the interface slot `n` of an `impl` header, where an
    /// interface is what belongs.
    pub(crate) fn lower_iface(&self, sc: &Scope, n: u32) -> Ty {
        let Some(ast) = self.ast(sc.unit) else {
            return Ty::Unknown;
        };
        if ast.kind(n) != Some(SyntaxKind::PathType) {
            return self.lower(sc, n);
        }
        if self.arity(sc, n).is_some() {
            return Ty::Unknown;
        }
        let args = ast
            .node_of(n, SyntaxKind::TypeArgs)
            .map(|a| {
                ast.nodes(a)
                    .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                    .map(|c| self.lower_at(sc, c, 1))
                    .collect()
            })
            .unwrap_or_default();
        self.path_type(sc, &ast, n, args)
    }

    /// When `PathType` `n` gives a number of type arguments other than
    /// what its type takes: the name, the number taken and the number
    /// given (decision GN-7). A type parameter and a built-in type take
    /// none: there are no higher-kinded types (spec section 6).
    pub(crate) fn arity(&self, sc: &Scope, n: u32) -> Option<(String, usize, usize)> {
        let ast = self.ast(sc.unit)?;
        if ast.kind(n) != Some(SyntaxKind::PathType) || ast.has_keyword(n, Keyword::SelfType) {
            return None;
        }
        let given = ast.node_of(n, SyntaxKind::TypeArgs).map_or(0, |a| {
            ast.nodes(a)
                .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .count()
        });
        let taken = self.takes(&self.path_type(sc, &ast, n, Vec::new()))?;
        let name = ast.upper(n).map(|t| ast.text(t).to_string())?;
        (taken != given).then_some((name, taken, given))
    }

    /// How many type arguments the type or interface `t` is the head of
    /// takes; `None` when that is not known.
    pub(crate) fn takes(&self, t: &Ty) -> Option<usize> {
        Some(match t {
            Ty::Param(_) | Ty::Prim(_) => 0,
            Ty::Named(Def::Pkg { module, name }, _) => {
                let it = self.table(*module)?.types.get(&**name)?;
                let decl = self.ast(it.unit)?;
                Env::tparam_names(&decl, it.node).len()
            }
            Ty::Named(Def::Prelude(x), _) => PRELUDE_ARITY
                .iter()
                .find(|(p, _)| p == x)
                .map_or(0, |(_, k)| *k),
            Ty::Named(Def::Std(m, x), _) => self.std.arity(m, x)?,
            _ => return None,
        })
    }

    fn lower_at(&self, sc: &Scope, n: u32, depth: usize) -> Ty {
        if depth > MAX_WRITTEN_DEPTH {
            return Ty::Unknown;
        }
        let Some(ast) = self.ast(sc.unit) else {
            return Ty::Unknown;
        };
        let kids = |n: u32| -> Vec<Ty> {
            ast.nodes(n)
                .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .map(|c| self.lower_at(sc, c, depth + 1))
                .collect()
        };
        match ast.kind(n) {
            Some(SyntaxKind::UnitType) => Ty::Unit,
            Some(SyntaxKind::ParenType) => kids(n).into_iter().next().unwrap_or(Ty::Unknown),
            Some(SyntaxKind::TupleType) => Ty::Tuple(kids(n)),
            Some(SyntaxKind::UnionType) => {
                // A member not declared with `type` is reported where it is
                // written; the union is `Unknown` so nothing cascades.
                let ms = kids(n);
                let bad = |m: &Ty| !matches!(m, Ty::Unknown) && !self.nominal(&self.root(m));
                if ms.iter().any(bad) {
                    Ty::Unknown
                } else {
                    Ty::union(ms)
                }
            }
            Some(SyntaxKind::FnType) => {
                let (ps, r) = fn_type_shape(&ast, n);
                let params = ps
                    .into_iter()
                    .map(|(mode, m)| (mode, self.lower_at(sc, m, depth + 1)))
                    .collect();
                let result = r.map_or(Ty::Unit, |r| self.lower_at(sc, r, depth + 1));
                Ty::Fn(params, Box::new(result))
            }
            // A chain too deep has its E0254 where it is written.
            Some(SyntaxKind::PathType) if self.deep_uses.borrow().contains(&(sc.unit, n)) => {
                Ty::Unknown
            }
            // A wrong number of arguments has its E0200 (decision GN-7).
            Some(SyntaxKind::PathType) if self.arity(sc, n).is_some() => Ty::Unknown,
            Some(SyntaxKind::PathType) => {
                let args = ast
                    .node_of(n, SyntaxKind::TypeArgs)
                    .map(&kids)
                    .unwrap_or_default();
                match self.path_type(sc, &ast, n, args) {
                    // A group of what opens none has its report there.
                    Ty::Named(Def::Prelude("Group"), a)
                        if !a.iter().all(|x| self.caller_type(x)) =>
                    {
                        Ty::Unknown
                    }
                    Ty::Named(d, _) if self.is_iface(&d) && self.iface_value(&d).is_err() => {
                        Ty::Unknown
                    }
                    t => t,
                }
            }
            _ => Ty::Unknown,
        }
    }

    fn path_type(&self, sc: &Scope, ast: &Ast<'_>, n: u32, args: Vec<Ty>) -> Ty {
        if ast.has_keyword(n, Keyword::SelfType) {
            return sc.self_ty.clone().unwrap_or(Ty::Unknown);
        }
        let Some(t) = ast.upper(n) else {
            return Ty::Unknown;
        };
        let name = ast.text(t);
        if let Some(q) = ast.qualifier(n) {
            return match self.import(sc.unit, ast.text(q)) {
                Some(Target::Module(m)) => self.pkg_type(m, name, args),
                Some(Target::Std(sm)) => match sm.types.iter().find(|(x, _)| *x == name) {
                    Some((x, _)) => Ty::Named(Def::Std(sm.name, x), args),
                    None => Ty::Unknown,
                },
                _ => Ty::Unknown,
            };
        }
        for (owner, names) in sc.tparams.iter().rev() {
            if let Some(index) = names.iter().position(|p| p == name) {
                return Ty::Param(ParamId {
                    unit: sc.unit,
                    owner: *owner,
                    index,
                    name: Rc::from(name),
                });
            }
        }
        if let Some(m) = self.module_of(sc.unit)
            && self.table(m).is_some_and(|tb| tb.types.contains_key(name))
        {
            return self.pkg_type(m, name, args);
        }
        if let Some(p) = Prim::from_name(name) {
            return Ty::Prim(p);
        }
        // A written `Never`, as a function's result, is the type of a
        // `return` or `todo` (spec section 7).
        if name == "Never" {
            return Ty::Never;
        }
        match std_lib::prelude_type(name) {
            Some(x) => Ty::prelude(x, args),
            None => Ty::Unknown,
        }
    }

    fn pkg_type(&self, module: usize, name: &str, args: Vec<Ty>) -> Ty {
        match self.table(module).and_then(|tb| tb.types.get(name)) {
            Some(_) => Ty::Named(
                Def::Pkg {
                    module,
                    name: Rc::from(name),
                },
                args,
            ),
            None => Ty::Unknown,
        }
    }

    // ---- declarations ----

    /// The type parameter names a node declares.
    pub(crate) fn tparam_names(ast: &Ast<'_>, n: u32) -> Vec<String> {
        ast.node_of(n, SyntaxKind::TypeParams)
            .map(|tp| {
                ast.nodes(tp)
                    .filter_map(|p| ast.upper(p))
                    .map(|t| ast.text(t).to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn param_ids(&self, unit: usize, owner: u32, names: &[String]) -> Vec<ParamId> {
        names
            .iter()
            .enumerate()
            .map(|(index, name)| ParamId {
                unit,
                owner,
                index,
                name: Rc::from(name.as_str()),
            })
            .collect()
    }

    /// The scope of an `impl`: its type parameters and its `Self`.
    pub(crate) fn impl_scope(&self, unit: usize, imp: u32) -> Scope {
        let Some(ast) = self.ast(unit) else {
            return Scope::default();
        };
        let mut sc = Scope {
            unit,
            tparams: vec![(imp, Self::tparam_names(&ast, imp))],
            self_ty: None,
        };
        let target = ast
            .nodes(imp)
            .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .last();
        // An interface implements none: it has its own report.
        sc.self_ty = target.map(|t| match self.lower(&sc, t) {
            t if self.is_iface_type(&t) => Ty::Unknown,
            t => t,
        });
        sc
    }

    /// The signature of a `FnDecl`, `FnSig` or `ForeignDecl` of `unit`,
    /// within `outer` (an `impl`'s scope, or none).
    pub(crate) fn sig(&self, unit: usize, f: u32, outer: Option<&Scope>) -> Sig {
        let mut sc = outer.cloned().unwrap_or(Scope {
            unit,
            ..Scope::default()
        });
        let Some(ast) = self.ast(unit) else {
            return Sig {
                params: Vec::new(),
                result: Ty::Unknown,
                tparams: Vec::new(),
                receiver: None,
            };
        };
        let own = Self::tparam_names(&ast, f);
        let mut tparams: Vec<ParamId> = Vec::new();
        for (owner, names) in &sc.tparams {
            tparams.extend(self.param_ids(unit, *owner, names));
        }
        tparams.extend(self.param_ids(unit, f, &own));
        sc.tparams.push((f, own));
        let mut params = Vec::new();
        let mut receiver = None;
        if let Some(list) = ast.node_of(f, SyntaxKind::ParamList) {
            let mut labeled = false;
            for c in ast.tree().children(list) {
                match c {
                    agl_syntax::Child::Token(t) => {
                        if ast.token(*t).map(|k| k.kind)
                            == Some(TokenKind::Punct(agl_syntax::Punct::Semi))
                        {
                            labeled = true;
                        }
                    }
                    agl_syntax::Child::Node(p) => {
                        let mode = param_mode(&ast, *p);
                        if ast.has_keyword(*p, Keyword::SelfValue) {
                            let ty = sc.self_ty.clone().unwrap_or(Ty::Unknown);
                            receiver = Some((mode, ty));
                            continue;
                        }
                        let ty = ast
                            .nodes(*p)
                            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                            .map(|c| self.lower(&sc, c))
                            .unwrap_or(Ty::Unknown);
                        let name = ast.lower(*p).map(|t| ast.text(t)).unwrap_or_default();
                        params.push(Param {
                            node: *p,
                            name: name.to_string(),
                            labeled,
                            mode,
                            ty,
                        });
                    }
                }
            }
        }
        let result = result_type(&ast, f)
            .map(|r| self.lower(&sc, r))
            .unwrap_or(Ty::Unit);
        Sig {
            params,
            result,
            tparams,
            receiver,
        }
    }

    /// The scope an `Owner` gives the function or constant it is written
    /// on: its type parameters, and `Self`, its type applied to them in
    /// order. `Self` is `Unknown` when the owner names no type, or lists
    /// another number of parameters than the type has.
    pub(crate) fn owner_scope(&self, unit: usize, owner: u32) -> Option<Scope> {
        let ast = self.ast(unit)?;
        if ast.kind(owner) != Some(SyntaxKind::Owner) {
            return None;
        }
        let names = Self::tparam_names(&ast, owner);
        let args: Vec<Ty> = self
            .param_ids(unit, owner, &names)
            .into_iter()
            .map(Ty::Param)
            .collect();
        let sc = Scope {
            unit,
            tparams: vec![(owner, names)],
            self_ty: None,
        };
        let head = self.owner_head(unit, owner);
        let self_ty = match head {
            _ if self.takes(&head) != Some(args.len()) => Ty::Unknown,
            Ty::Named(d, _) if self.is_iface(&d) => Ty::Unknown,
            Ty::Named(d, _) => Ty::Named(d, args),
            t => t,
        };
        Some(Scope {
            self_ty: Some(self_ty),
            ..sc
        })
    }

    /// [`Env::owner_scope`] of item `n`, when it names its type.
    pub(crate) fn item_scope(&self, unit: usize, n: u32) -> Option<Scope> {
        let owner = self.ast(unit)?.owner(n)?;
        self.owner_scope(unit, owner)
    }

    /// What an `Owner` names, its parameters aside: an interface included.
    pub(crate) fn owner_head(&self, unit: usize, owner: u32) -> Ty {
        let sc = Scope {
            unit,
            ..Scope::default()
        };
        self.path_head(&sc, owner)
    }

    /// The signature of a package item (a function or a method).
    pub(crate) fn item_sig(&self, it: &Item) -> Sig {
        if it.owner == it.node {
            return self.sig(it.unit, it.node, None);
        }
        let outer = self.owner_scope(it.unit, it.owner);
        let sig = self.sig(it.unit, it.node, outer.as_ref());
        let lost = outer.is_some_and(|sc| sc.self_ty == Some(Ty::Unknown));
        if lost || self.owner_instance(it.unit, it.owner) {
            // Its report is the one: what its types mean is not known.
            return Sig {
                tparams: Vec::new(),
                ..sig.map(&|_| Ty::Unknown)
            };
        }
        sig
    }

    /// Whether an `Owner` lists a type where a parameter goes, as in
    /// `fn Box<Int>.c(self)`, which the scope walk reports.
    pub(crate) fn owner_instance(&self, unit: usize, owner: u32) -> bool {
        let table = self.module_of(unit).and_then(|m| self.table(m));
        let (Some(table), Some(ast)) = (table, self.ast(unit)) else {
            return false;
        };
        ast.node_of(owner, SyntaxKind::TypeParams)
            .is_some_and(|ps| {
                (ast.nodes(ps).filter_map(|p| ast.upper(p))).any(|t| table.names_type(ast.text(t)))
            })
    }

    /// The declared type of a constant.
    pub(crate) fn const_type(&self, it: &Item) -> Ty {
        self.const_type_at(it.unit, it.node)
    }

    /// The declared type of the constant declared at `node` of `unit`.
    pub(crate) fn const_type_at(&self, unit: usize, node: u32) -> Ty {
        let Some(ast) = self.ast(unit) else {
            return Ty::Unknown;
        };
        let sc = self.item_scope(unit, node).unwrap_or(Scope {
            unit,
            ..Scope::default()
        });
        ast.nodes(node)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .map(|c| self.lower(&sc, c))
            .unwrap_or(Ty::Unknown)
    }

    /// The `TypeDecl` of a package type: its unit and node.
    pub(crate) fn type_decl(&self, module: usize, name: &str) -> Option<(usize, u32)> {
        let it = self.table(module)?.types.get(name)?;
        let ast = self.ast(it.unit)?;
        (ast.kind(it.node) == Some(SyntaxKind::TypeDecl)).then_some((it.unit, it.node))
    }

    /// The declaration of a package type or interface: its unit and node.
    pub(crate) fn part_decl(&self, module: usize, name: &str) -> Option<(usize, u32)> {
        let it = self.table(module)?.types.get(name)?;
        matches!(it.kind, ItemKind::Type | ItemKind::Interface).then_some((it.unit, it.node))
    }

    /// The member mistakes `unit`'s refinement bounds reported, handed
    /// to the walk of its body (N-17).
    pub(crate) fn take_bound_members(&self, unit: usize) -> MemberSeen {
        self.bound_members
            .borrow_mut()
            .remove(&unit)
            .unwrap_or_default()
    }

    pub(crate) fn decl_scope(&self, unit: usize, decl: u32) -> Scope {
        let names = self
            .ast(unit)
            .map(|a| Self::tparam_names(&a, decl))
            .unwrap_or_default();
        Scope {
            unit,
            tparams: vec![(decl, names)],
            self_ty: None,
        }
    }

    /// A package type with its own parameters as arguments.
    pub(crate) fn decl_type(&self, module: usize, unit: usize, decl: u32) -> (Ty, Vec<ParamId>) {
        let Some(ast) = self.ast(unit) else {
            return (Ty::Unknown, Vec::new());
        };
        let names = Self::tparam_names(&ast, decl);
        let ids = self.param_ids(unit, decl, &names);
        let name = ast.upper(decl).map(|t| ast.text(t)).unwrap_or_default();
        let ty = Ty::Named(
            Def::Pkg {
                module,
                name: Rc::from(name),
            },
            ids.iter().cloned().map(Ty::Param).collect(),
        );
        (ty, ids)
    }

    /// A package constructor's owner type, type parameters and fields.
    pub(crate) fn pkg_ctor(&self, module: usize, name: &str) -> Option<Ctor> {
        let it = self.table(module)?.ctors.get(name)?;
        let ast = self.ast(it.unit)?;
        let (owner, tparams) = self.decl_type(module, it.unit, it.owner);
        let sc = self.decl_scope(it.unit, it.owner);
        let parts = self.capability_type(&owner);
        let fields_of = |n: u32| -> Vec<(String, Ty)> {
            ast.nodes(n)
                .filter(|&f| ast.kind(f) == Some(SyntaxKind::Field))
                .map(|f| {
                    let label = ast.lower(f).map(|t| ast.text(t)).unwrap_or_default();
                    let ty = ast
                        .nodes(f)
                        .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                        .map(|c| self.lower(&sc, c))
                        // A wrong part has its report where it is written.
                        .filter(|t| !parts || Env::is_part(t))
                        .unwrap_or(Ty::Unknown);
                    (label.to_string(), ty)
                })
                .collect()
        };
        let fields = if it.node != it.owner {
            fields_of(it.node)
        } else if let Some(rec) = ast.node_of(it.owner, SyntaxKind::RecordDef) {
            fields_of(rec)
        } else if let Some(nt) = ast.node_of(it.owner, SyntaxKind::NewtypeDef) {
            let inner = ast
                .nodes(nt)
                .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
                .map(|c| self.lower(&sc, c))
                .unwrap_or(Ty::Unknown);
            vec![("value".to_string(), inner)]
        } else {
            Vec::new()
        };
        Some(Ctor {
            owner,
            tparams,
            fields,
        })
    }

    /// A std constructor's owner type and fields (design 064): a variant
    /// of a std sum, or a std record or newtype. Std types with a body take
    /// no type parameters.
    pub(crate) fn std_ctor(&self, module: &str, name: &str) -> Option<Ctor> {
        let (m, t) = self.std.ctor_owner(module, name)?;
        let fields = self.std.shape(m, t)?.ctor_fields(name)?;
        Some(Ctor {
            owner: Ty::Named(Def::Std(m, t), Vec::new()),
            tparams: Vec::new(),
            fields,
        })
    }

    /// Whether `t` is a package sum none of whose variants carries fields.
    fn bare_sum(&self, t: &Ty) -> bool {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        let Some((unit, decl)) = self.type_decl(*module, name) else {
            return false;
        };
        let Some(ast) = self.ast(unit) else {
            return false;
        };
        ast.node_of(decl, SyntaxKind::SumDef).is_some_and(|sum| {
            ast.nodes(sum)
                .all(|v| ast.kind(v) == Some(SyntaxKind::Variant) && ast.nodes(v).next().is_none())
        })
    }

    /// The fields of a record or newtype value of type `t`, its type
    /// arguments substituted.
    pub(crate) fn fields(&self, t: &Ty) -> Option<Vec<(String, Ty)>> {
        if let Ty::Named(Def::Std(m, n), _) = t {
            return match self.std.shape(m, n)? {
                StdShape::Sum(_) => None,
                product => product.ctor_fields(n),
            };
        }
        if matches!(t, Ty::Named(Def::Prelude("Trap"), _)) {
            return Some(trap_fields());
        }
        let Ty::Named(Def::Pkg { module, name }, args) = t else {
            return None;
        };
        let (unit, decl) = self.type_decl(*module, name)?;
        let ast = self.ast(unit)?;
        let is_product = ast.node_of(decl, SyntaxKind::RecordDef).is_some()
            || ast.node_of(decl, SyntaxKind::NewtypeDef).is_some();
        if !is_product {
            return None;
        }
        let c = self.pkg_ctor(*module, name)?;
        let map = |p: &ParamId| {
            c.tparams
                .iter()
                .position(|q| q == p)
                .and_then(|i| args.get(i).cloned())
        };
        Some(
            c.fields
                .iter()
                .map(|(l, ft)| (l.clone(), super::ty::subst(ft, &map, 0)))
                .collect(),
        )
    }

    /// The base of a refinement type as its declaration writes it, in the
    /// declaration's own parameters, if `t` is one.
    /// Whether `t` names a refinement: [`Env::declared_base`] is `Some`,
    /// without lowering the base.
    fn names_refinement(&self, t: &Ty) -> bool {
        match t {
            Ty::Named(Def::Prelude(n), _) => std_lib::PRELUDE_REFINEMENTS.contains(n),
            Ty::Named(Def::Pkg { module, name }, _) => self
                .type_decl(*module, name)
                .and_then(|(unit, decl)| self.ast(unit)?.node_of(decl, SyntaxKind::RefineDef))
                .is_some(),
            _ => false,
        }
    }

    fn declared_base(&self, t: &Ty) -> Option<Ty> {
        match t {
            Ty::Named(Def::Prelude(n), _) if std_lib::PRELUDE_REFINEMENTS.contains(n) => {
                Some(Ty::Prim(Prim::Int))
            }
            Ty::Named(Def::Pkg { module, name }, _) => {
                let (unit, decl) = self.type_decl(*module, name)?;
                let ast = self.ast(unit)?;
                let rd = ast.node_of(decl, SyntaxKind::RefineDef)?;
                let base = ast
                    .nodes(rd)
                    .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))?;
                Some(self.lower(&self.decl_scope(unit, decl), base))
            }
            Ty::Named(Def::Std(m, n), _) => self.std.refinement_base(m, n).cloned(),
            _ => None,
        }
    }

    /// `t` with refinements stripped down to their base, each with its
    /// type arguments put in ([`Env::refinement_base`]): `Few<Int>`'s
    /// root is `List<Int>` where `Few<T>` is `List<T>` refined. `Unknown`
    /// for a chain that meets a cycle of bases, or grows too large.
    pub(crate) fn root(&self, t: &Ty) -> Ty {
        let mut t = t.clone();
        // `MAX_REFINEMENT_LEVELS` hops reach the root of a legal chain.
        for _ in 0..=MAX_REFINEMENT_LEVELS {
            if self.in_cycle(&t) {
                return Ty::Unknown;
            }
            match self.refinement_base(&t) {
                Some(b) => t = b,
                None => return t,
            }
        }
        Ty::Unknown
    }

    /// The base of a refinement type, if `t` is one, with `t`'s type
    /// arguments put in for the refinement's own parameters: `Few<Int>`'s
    /// base is `List<Int>` where `Few<T>` is `List<T>` refined. `Unknown`
    /// for a declaration whose base is too large (E0254): a chain whose
    /// base uses its parameter twice doubles at each level. Every other
    /// rooted declaration's base is at most [`MAX_BASE_NODES`] nodes in
    /// its own parameters, so with `t`'s arguments put in it is at most
    /// that many times its largest argument; past that it is `Unknown`
    /// too. A rootless one's is past [`MAX_BASE_NODES`] nodes.
    pub(crate) fn refinement_base(&self, t: &Ty) -> Option<Ty> {
        let decl = match t {
            Ty::Named(Def::Pkg { module, name }, _) => self.type_decl(*module, name),
            _ => None,
        };
        if decl.is_some_and(|k| self.too_large.contains(&k)) {
            return self.declared_base(t).map(|_| Ty::Unknown);
        }
        let widest = match t {
            Ty::Named(_, args) if !decl.is_some_and(|k| self.cyclic.contains(&k)) => {
                args.iter().map(nodes).max().unwrap_or_default()
            }
            _ => 0,
        };
        let cap = MAX_BASE_NODES.saturating_mul(widest.max(1));
        Some(self.applied_base(t, cap)?.unwrap_or(Ty::Unknown))
    }

    /// The base of refinement `t` with `t`'s arguments put in, as
    /// [`Env::refinement_base`] gives it, or `None` inside when it has
    /// more than `cap` nodes.
    fn applied_base(&self, t: &Ty, cap: usize) -> Option<Option<Ty>> {
        let base = self.declared_base(t)?;
        let Ty::Named(Def::Pkg { module, name }, args) = t else {
            return Some(Some(base));
        };
        let Some((unit, decl)) = self.type_decl(*module, name) else {
            return Some(Some(base));
        };
        let arg = |p: &ParamId| {
            (args
                .get(p.index)
                .filter(|_| p.unit == unit && p.owner == decl))
            .cloned()
        };
        let applied = super::ty::subst(&base, &arg, 0);
        let mut left = cap;
        Some((!over_nodes(&applied, &mut left)).then_some(applied))
    }

    /// The chain of refinement declaration `own`, whose base in its own
    /// parameters is `base`: `own` is level 1, `base` level 2, and each
    /// level below has the arguments of the level above put in, for at
    /// most [`MAX_REFINEMENT_LEVELS`] + 1 levels (DOC-SPEC 12). Gives the package
    /// declarations met below `own`, in order, and how the walk ended;
    /// it stops at a declaration `stop` picks, which ends the list.
    pub(crate) fn chain(
        &self,
        own: (usize, u32),
        base: &Ty,
        stop: impl Fn((usize, u32)) -> bool,
    ) -> (Vec<(usize, u32)>, ChainEnd) {
        let mut met = Vec::new();
        let mut left = MAX_BASE_NODES;
        if over_nodes(base, &mut left) {
            return (met, ChainEnd::Large);
        }
        let mut t = base.clone();
        // Levels 2 to `MAX_REFINEMENT_LEVELS + 1`; a level past those that
        // is still a refinement is one too many.
        for _ in 0..MAX_REFINEMENT_LEVELS {
            let decl = match &t {
                Ty::Named(Def::Pkg { module, name }, _) => self.type_decl(*module, name),
                _ => None,
            };
            if decl == Some(own) {
                return (met, ChainEnd::Itself);
            }
            if let Some(k) = decl
                && stop(k)
            {
                met.push(k);
                return (met, ChainEnd::Stopped);
            }
            match self.applied_base(&t, MAX_BASE_NODES) {
                None => return (met, ChainEnd::Rooted),
                Some(None) => return (met, ChainEnd::Large),
                Some(Some(b)) => {
                    met.extend(decl);
                    t = b;
                }
            }
        }
        (met, ChainEnd::TooDeep)
    }

    /// Whether `t` is a package type on a cycle of refinement bases.
    pub(crate) fn in_cycle(&self, t: &Ty) -> bool {
        !self.cyclic.is_empty()
            && matches!(t, Ty::Named(Def::Pkg { module, name }, _)
                if self.type_decl(*module, name).is_some_and(|k| self.cyclic.contains(&k)))
    }

    /// Whether binding `t` to `_` would discard what must not be
    /// discarded: a `Result`, a task, or a resource (decision T-8).
    pub(crate) fn risky(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Discard)
    }

    /// [`Env::holds`] from a fresh walk, its answer kept for the package:
    /// the item tables, bounds and std are fixed while a package is
    /// checked, and an inference variable is `Unknown` whatever it is.
    fn holds_once(&self, t: &Ty, leaf: Leaf) -> Tri {
        let key = (leaf, t.clone());
        if let Some(r) = self.holds_memo.borrow().get(&key) {
            return *r;
        }
        let r = self.holds(t, leaf, &mut Walked::default(), 0, 0);
        self.holds_memo.borrow_mut().insert(key, r);
        r
    }

    /// Whether `t` is, or holds, what `leaf` asks for. A package type
    /// already on `path` adds nothing, so recursive types end; the walk
    /// stops at the first `Yes`. `depth` counts nesting, `hops` the
    /// refinement levels above `t` on its chain (DOC-SPEC 12).
    fn holds(&self, t: &Ty, leaf: Leaf, w: &mut Walked, depth: usize, hops: usize) -> Tri {
        // Answers are kept per type, so the cap only bounds a generic type
        // that grows its own arguments.
        if depth > 32 {
            return Tri::Unknown;
        }
        let any = |ts: &[Ty], w: &mut Walked| {
            let mut acc = Tri::No;
            for x in ts {
                match self.holds(x, leaf, w, depth + 1, 0) {
                    Tri::Yes => return Tri::Yes,
                    Tri::Unknown => acc = Tri::Unknown,
                    Tri::No => {}
                }
            }
            acc
        };
        // The one place to say it: a capability type's fields are
        // capabilities, and none is known when each is wrong.
        if self.capability_type(t) {
            return match leaf {
                Leaf::NotData | Leaf::NotJson { .. } => Tri::Yes,
                _ => Tri::No,
            };
        }
        // An id holds a slot number and a generation, and nothing of the
        // type it names (spec section 13, "Linked structures").
        if let Ty::Named(Def::Std("collections", "Id"), _) = t
            && !matches!(leaf, Leaf::Discard | Leaf::NotJson { .. })
        {
            return Tri::No;
        }
        if let Leaf::Unlockable | Leaf::Unsendable = leaf
            && let Some(r) = self.holds_handle(t, leaf, w, depth)
        {
            return r;
        }
        if let Leaf::NotData | Leaf::NotJson { .. } = leaf {
            match t {
                Ty::Fn(..) => return Tri::Yes,
                Ty::Never => return Tri::No,
                Ty::Union(_) if leaf != Leaf::NotData => return Tri::Yes,
                Ty::Union(ms) => return any(ms, w),
                Ty::Param(p) => {
                    // `Json` extends `Data`.
                    let wanted: &[&str] = match leaf {
                        Leaf::NotData => &["Data", "Json"],
                        _ => &["Json"],
                    };
                    let has = self
                        .bounds(p)
                        .iter()
                        .any(|b| matches!(b.iface, Def::Prelude(i) if wanted.contains(&i)));
                    return if has { Tri::No } else { Tri::Yes };
                }
                Ty::Named(Def::Prelude(n), args) => {
                    return if not_data_prelude(n) {
                        Tri::Yes
                    } else {
                        any(args, w)
                    };
                }
                Ty::Named(Def::Std(m, n), args) => {
                    return if STD_RESOURCES.contains(&(m, n))
                        || STD_HANDLES.contains(n)
                        || crate::std_lib::holds_capability(m, n).is_some()
                        || (leaf != Leaf::NotData && STD_NO_CODEC.contains(&(m, n)))
                    {
                        Tri::Yes
                    } else {
                        any(args, w)
                    };
                }
                _ => {}
            }
        }
        match t {
            Ty::Prim(_) | Ty::Unit => Tri::No,
            Ty::Tuple(ts) => any(ts, w),
            Ty::Param(p) => self.wrapped_param(p, leaf),
            Ty::Unknown | Ty::Var(_) => Tri::Unknown,
            // A channel handle names a channel; whether discarding one
            // matters is not decided by its message (as for the std
            // handles below, decision SL-31).
            Ty::Named(Def::Prelude("Sender" | "Receiver"), _) if leaf == Leaf::Discard => {
                Tri::Unknown
            }
            Ty::Named(Def::Prelude("Task"), _) if matches!(leaf, Leaf::Linear | Leaf::Required) => {
                Tri::No
            }
            Ty::Named(Def::Prelude("Task"), _) => Tri::Yes,
            Ty::Named(Def::Prelude("Result"), _) if leaf == Leaf::Discard => Tri::Yes,
            // A resource may sit in an `Option` (spec section 10).
            Ty::Named(Def::Prelude("Option"), args) => match args.first() {
                Some(_) => any(args, w),
                None => Tri::Unknown,
            },
            // A collection holds what its arguments hold.
            Ty::Named(Def::Prelude(_), args) => any(args, w),
            // A std resource head without `requires` is released by itself,
            // but abandoning it abandons its arguments (decision RS-11).
            Ty::Named(Def::Std(m, n), args)
                if leaf == Leaf::Required && STD_RESOURCES.contains(&(m, n)) =>
            {
                if STD_REQUIRED.iter().any(|&(a, b, _)| (a, b) == (*m, *n)) {
                    Tri::Yes
                } else {
                    any(args, w)
                }
            }
            Ty::Named(Def::Std(m, n), _) if STD_RESOURCES.contains(&(m, n)) => Tri::Yes,
            // The std resources are a closed list (spec section 13), so
            // another std type holds one only through its arguments.
            Ty::Named(Def::Std(..), args) => match leaf {
                Leaf::Discard => Tri::Unknown,
                Leaf::Resource
                | Leaf::Linear
                | Leaf::Required
                | Leaf::NotData
                | Leaf::NotJson { .. }
                | Leaf::Unlockable
                | Leaf::Unsendable => any(args, w),
            },
            Ty::Named(Def::Pkg { module, name }, _) => {
                let Some(it) = self.table(*module).and_then(|tb| tb.types.get(&**name)) else {
                    return Tri::Unknown;
                };
                let Some(ast) = self.ast(it.unit) else {
                    return Tri::Unknown;
                };
                // Only a type that declares `requires` must be finished. A
                // foreign resource type has none (spec section 8), and a
                // package type that holds such a value without declaring
                // it is E0506 (decision RS-11).
                if leaf == Leaf::Required {
                    return if it.kind != crate::items::ItemKind::ForeignType
                        && ast.node_of(it.node, SyntaxKind::Requires).is_some()
                    {
                        Tri::Yes
                    } else {
                        Tri::No
                    };
                } else if ast.has_keyword(it.node, Keyword::Resource)
                    || it.kind == crate::items::ItemKind::ForeignType
                {
                    // A resource in a message or a cell is E0422's.
                    return if matches!(leaf, Leaf::Unlockable | Leaf::Unsendable) {
                        Tri::No
                    } else {
                        Tri::Yes
                    };
                }
                // Only an opaque type's home module may encode it.
                if let Leaf::NotJson { home } = leaf
                    && home.is_some_and(|h| h != *module)
                    && ast.has_keyword(it.node, Keyword::Opaque)
                {
                    return Tri::Yes;
                }
                // The same type, arguments included, adds nothing new on
                // the path, and is answered once.
                if w.path.contains(t) {
                    return Tri::No;
                }
                if let Some(r) = w.done.get(t) {
                    return *r;
                }
                // A refinement holds what its base holds (decision MC-12).
                // A chain with no root, or past its levels, holds what is
                // not known: its hops run out.
                if let Some(base) = self.refinement_base(t) {
                    if hops >= MAX_REFINEMENT_LEVELS {
                        #[cfg(test)]
                        HOPS_CAPPED.with(|c| c.set(true));
                        return Tri::Unknown;
                    }
                    return self.holds(&base, leaf, w, depth, hops + 1);
                }
                // An instance opened inside another of its own type is
                // growth, and counts against that type's budget; past it the
                // answer is not known, as past the depth cap. Any other
                // instance is walked in full.
                let nested = w.path.iter().any(|u| {
                    matches!(u, Ty::Named(Def::Pkg { module: m, name: n }, _)
                        if m == module && n == name)
                });
                if nested {
                    let opened = w.opened.entry((*module, Rc::clone(name))).or_default();
                    if *opened >= INSTANCE_BUDGET {
                        return Tri::Unknown;
                    }
                    *opened += 1;
                }
                w.path.push(t.clone());
                let out = match self.fields(t).or_else(|| self.iface_fields(t)) {
                    Some(fs) => {
                        let tys: Vec<Ty> = fs.into_iter().map(|(_, x)| x).collect();
                        any(&tys, w)
                    }
                    // A resource sum holds what its variants carry.
                    None if matches!(
                        leaf,
                        Leaf::NotData
                            | Leaf::NotJson { .. }
                            | Leaf::Discard
                            | Leaf::Required
                            | Leaf::Unlockable
                            | Leaf::Unsendable
                    ) =>
                    {
                        match self.payloads(t) {
                            Some(tys) => any(&tys, w),
                            None => Tri::Unknown,
                        }
                    }
                    // A sum whose variants carry fields is not walked: a
                    // resource could sit in one (decision MC-11).
                    None if matches!(leaf, Leaf::Resource | Leaf::Linear | Leaf::Required)
                        && !self.bare_sum(t) =>
                    {
                        Tri::Unknown
                    }
                    None => Tri::No,
                };
                w.path.pop();
                w.done.insert(t.clone(), out);
                out
            }
            _ => match leaf {
                Leaf::Discard => Tri::No,
                Leaf::Resource
                | Leaf::Linear
                | Leaf::Required
                | Leaf::NotData
                | Leaf::NotJson { .. }
                | Leaf::Unlockable
                | Leaf::Unsendable => Tri::Unknown,
            },
        }
    }

    /// [`Self::holds`] for the leaves of E0610 and E0611, on what is not a
    /// package type or a tuple: `None` leaves `t` to the general walk.
    /// Resources, tasks and capabilities answer `No`: E0422 and E0440 own
    /// them. A type parameter answers `Yes` unless it is bounded by `Data`
    /// or `Json`, since a generic body is checked at its definition
    /// (decision TK-24).
    fn holds_handle(&self, t: &Ty, leaf: Leaf, w: &mut Walked, depth: usize) -> Option<Tri> {
        let any = |ts: &[Ty], w: &mut Walked| {
            let mut acc = Tri::No;
            for x in ts {
                match self.holds(x, leaf, w, depth + 1, 0) {
                    Tri::Yes => return Tri::Yes,
                    Tri::Unknown => acc = Tri::Unknown,
                    Tri::No => {}
                }
            }
            acc
        };
        let r = match t {
            Ty::Fn(..) => Tri::Yes,
            Ty::Never => Tri::No,
            Ty::Union(ms) => any(ms, w),
            Ty::Param(p) => {
                if self.data_bounded(p) {
                    Tri::No
                } else {
                    Tri::Yes
                }
            }
            Ty::Named(Def::Prelude(n), args) => {
                let handle = match leaf {
                    Leaf::Unlockable => matches!(*n, "Seq" | "Sender" | "Receiver"),
                    _ => matches!(*n, "Seq" | "Receiver"),
                };
                if handle {
                    Tri::Yes
                } else if not_data_prelude(n) {
                    Tri::No
                } else {
                    any(args, w)
                }
            }
            Ty::Named(Def::Std(m, n), args) => {
                if leaf == Leaf::Unlockable && STD_HANDLES.contains(n) {
                    Tri::Yes
                } else if STD_RESOURCES.contains(&(m, n))
                    || crate::std_lib::holds_capability(m, n).is_some()
                {
                    Tri::No
                } else {
                    any(args, w)
                }
            }
            _ => return None,
        };
        Some(r)
    }

    /// Whether type parameter `p` is bounded by `Data` or `Json`, which no
    /// function, handle, resource or task implements.
    pub(crate) fn data_bounded(&self, p: &ParamId) -> bool {
        self.bounds(p)
            .iter()
            .any(|b| matches!(b.iface, Def::Prelude("Data" | "Json")))
    }

    /// The type that parameter `p` is an argument of: `Self` of the
    /// `Owner` or the `impl` line that declares it.
    pub(crate) fn param_self(&self, p: &ParamId) -> Option<Ty> {
        match self.ast(p.unit)?.kind(p.owner)? {
            SyntaxKind::Owner => self.owner_scope(p.unit, p.owner)?.self_ty,
            SyntaxKind::ImplDecl => self.impl_scope(p.unit, p.owner).self_ty,
            _ => None,
        }
    }

    /// Whether `p` is a parameter of an owner whose type is a resource:
    /// such a parameter may take a resource bare (`Reader.over(source:
    /// take S)`, DOC-SPEC 10 rule 6).
    pub(crate) fn resource_owner_param(&self, p: &ParamId) -> bool {
        self.param_self(p)
            .is_some_and(|s| self.holds_resource(&s) == Tri::Yes)
    }

    /// Whether a `take` at declared type `t` is judged at each use rather
    /// than at its declaration: `t` is a type parameter that is not bounded
    /// by `Data` and not a resource type's owner parameter, package or std,
    /// whose bounds judge it (decision MC-14).
    pub(crate) fn take_judged_at_use(&self, t: &Ty) -> bool {
        matches!(t, Ty::Param(p) if !self.data_bounded(p)
            && !self.resource_owner_param(p)
            && !self.std.is_owner_param(p))
    }

    /// Whether a value of `t` holds what the contents of a `Locked` must
    /// not: a function or a handle (spec section 10, "No cycles"; E0610).
    pub(crate) fn unlockable(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Unlockable)
    }

    /// Whether a value of `t` holds what a channel's message must not: a
    /// function or a `Receiver` (spec section 10, "No cycles"; E0611).
    pub(crate) fn unsendable(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Unsendable)
    }

    /// The first part of `t` that has no JSON codec in module `home`: an
    /// error union, an opaque type of another module, or `c.Str`; for
    /// E0253's message.
    pub(crate) fn no_codec_part(&self, t: &Ty, home: Option<usize>) -> Option<Ty> {
        let mut seen: Vec<Ty> = Vec::new();
        let mut work = vec![t.clone()];
        while let Some(t) = work.pop() {
            if seen.contains(&t) || seen.len() > 256 {
                continue;
            }
            seen.push(t.clone());
            match &t {
                Ty::Union(_) => return Some(t),
                Ty::Named(Def::Std(m, n), _) if STD_NO_CODEC.contains(&(m, n)) => return Some(t),
                Ty::Named(Def::Pkg { module, .. }, _)
                    if home.is_some_and(|h| h != *module) && self.opaque(&t) =>
                {
                    return Some(t);
                }
                _ => {}
            }
            match &t {
                Ty::Tuple(ts) => work.extend(ts.iter().rev().cloned()),
                Ty::Named(Def::Pkg { .. }, _) => {
                    if let Some(base) = self.refinement_base(&t) {
                        work.push(base);
                    } else if let Some(fs) = self.fields(&t) {
                        work.extend(fs.into_iter().rev().map(|(_, x)| x));
                    } else if let Some(ps) = self.payloads(&t) {
                        work.extend(ps.into_iter().rev());
                    }
                }
                Ty::Named(_, args) => work.extend(args.iter().rev().cloned()),
                _ => {}
            }
        }
        None
    }

    /// Whether `t` implements `Json` where module `home` checks the bound
    /// (DOC-SPEC 4, Generics): it is `Data` and holds no error union and
    /// no opaque type of another module. With no `home`, every opaque
    /// type counts.
    pub(crate) fn is_json(&self, t: &Ty, home: Option<usize>) -> Tri {
        match self.holds_once(t, Leaf::NotJson { home }) {
            Tri::Yes => Tri::No,
            Tri::No => Tri::Yes,
            Tri::Unknown => Tri::Unknown,
        }
    }

    /// Whether `t` implements `Data` (DOC-SPEC 6, IMP-23): its values can
    /// hold no function, handle, resource or second-class value.
    pub(crate) fn is_data(&self, t: &Ty) -> Tri {
        match self.holds_once(t, Leaf::NotData) {
            Tri::Yes => Tri::No,
            Tri::No => Tri::Yes,
            Tri::Unknown => Tri::Unknown,
        }
    }

    /// The payload types of every variant of package or std sum `t`, its
    /// type arguments substituted; `None` when `t` is not a sum.
    pub(crate) fn payloads(&self, t: &Ty) -> Option<Vec<Ty>> {
        if let Ty::Named(Def::Std(m, n), _) = t {
            return match self.std.shape(m, n)? {
                StdShape::Sum(vs) => Some(
                    vs.iter()
                        .flat_map(|(_, fs)| fs.iter().map(|(_, ft)| ft.clone()))
                        .collect(),
                ),
                _ => None,
            };
        }
        let Ty::Named(Def::Pkg { module, name }, args) = t else {
            return None;
        };
        let (unit, decl) = self.type_decl(*module, name)?;
        let ast = self.ast(unit)?;
        let sum = ast.node_of(decl, SyntaxKind::SumDef)?;
        let mut out = Vec::new();
        for v in ast.nodes(sum) {
            let Some(vn) = ast.upper(v) else { continue };
            let Some(c) = self.pkg_ctor(*module, ast.text(vn)) else {
                continue;
            };
            let map = |p: &ParamId| {
                c.tparams
                    .iter()
                    .position(|q| q == p)
                    .and_then(|i| args.get(i).cloned())
            };
            out.extend(c.fields.iter().map(|(_, ft)| super::ty::subst(ft, &map, 0)));
        }
        Some(out)
    }

    /// Whether `t` is a recursive sum type as instantiated: a sum (a
    /// package or std one, `Option`, `Result`) that reaches `t` itself
    /// through a payload, a field, a tuple, a refinement's base or a
    /// prelude type's argument (design 638, decision NA-10).
    ///
    /// The walk is bounded by cost, not depth: a part more than
    /// [`RECURSIVE_SUM_NODES`] nodes larger than `t` is not followed, and
    /// after [`RECURSIVE_SUM_STEPS`] parts the answer is what was found so
    /// far. Either limit is reached only past a type that grows. When that
    /// part is an instance of `t`'s own package declaration, the
    /// declaration grows its arguments and has its own
    /// `type-instantiation-unbounded`, so `t` is not one (NA-13).
    pub(crate) fn recursive_sum(&self, t: &Ty) -> bool {
        let (own, start) = match t {
            Ty::Named(d @ Def::Prelude("Option" | "Result"), args) => (d, args.clone()),
            Ty::Named(d, _) => match self.payloads(t) {
                Some(ps) => (d, ps),
                None => return false,
            },
            _ => return false,
        };
        let size = nodes(t);
        let cap = size.saturating_add(RECURSIVE_SUM_NODES);
        let mut seen = std::collections::HashSet::new();
        let mut work = start;
        let mut hit = false;
        let mut steps = 0;
        while let Some(x) = work.pop() {
            steps += 1;
            if steps > RECURSIVE_SUM_STEPS {
                break;
            }
            if &x == t {
                hit = true;
                continue;
            }
            if over_nodes(&x, &mut { cap }) {
                if matches!(&x, Ty::Named(d @ Def::Pkg { .. }, _) if d == own) {
                    return false;
                }
                continue;
            }
            if !seen.insert(x.clone()) {
                continue;
            }
            let next: Vec<Ty> = match &x {
                Ty::Named(Def::Prelude(_), args) => args.clone(),
                Ty::Named(_, args) => {
                    if let Some(b) = self.refinement_base(&x) {
                        vec![b]
                    } else if let Some(fs) = self.fields(&x) {
                        fs.into_iter().map(|(_, f)| f).collect()
                    } else if let Some(ps) = self.payloads(&x) {
                        ps
                    } else {
                        args.clone()
                    }
                }
                Ty::Tuple(ts) | Ty::Union(ts) => ts.clone(),
                _ => Vec::new(),
            };
            work.extend(next);
        }
        hit
    }

    /// Whether a value of `t` is, or holds, a resource or a task (spec
    /// sections 5 and 10): what `take self` may consume (decision MC-12).
    pub(crate) fn holds_resource(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Resource)
    }

    /// Whether a value of `t`, a type of checked code, may be or hold a
    /// resource or a task. Unlike [`Self::holds_resource`] it walks what
    /// that leaves `Unknown`: in checked code a type not declared
    /// `resource` holds one only through what it carries (E0422, decision
    /// MC-11), so a sum is walked through its variants' payloads and a
    /// union through its members, and a function type holds none at any
    /// depth (DOC-SPEC 10, rule 7). A type parameter, an unsolved type,
    /// or a walk past [`MAX_DEPTH`] may.
    pub(crate) fn may_hold_resource(&self, t: &Ty) -> bool {
        self.may_hold(t, &mut Vec::new(), 0)
    }

    fn may_hold(&self, t: &Ty, path: &mut Vec<Ty>, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return true;
        }
        let any =
            |ts: &[Ty], path: &mut Vec<Ty>| ts.iter().any(|x| self.may_hold(x, path, depth + 1));
        match t {
            Ty::Prim(_) | Ty::Unit | Ty::Never | Ty::Fn(..) => false,
            Ty::Param(_) | Ty::Unknown | Ty::Var(_) => true,
            Ty::Tuple(ts) | Ty::Union(ts) => any(ts, path),
            Ty::Named(Def::Prelude("Task"), _) => true,
            Ty::Named(Def::Prelude(_), args) => any(args, path),
            Ty::Named(Def::Std(m, n), args) => STD_RESOURCES.contains(&(m, n)) || any(args, path),
            Ty::Named(Def::Pkg { module, name }, _) => {
                let Some(it) = self.table(*module).and_then(|tb| tb.types.get(&**name)) else {
                    return true;
                };
                let Some(ast) = self.ast(it.unit) else {
                    return true;
                };
                if ast.has_keyword(it.node, Keyword::Resource) || it.kind == ItemKind::ForeignType {
                    return true;
                }
                // A recursive type adds nothing on its own path.
                if path.contains(t) {
                    return false;
                }
                path.push(t.clone());
                let out = if let Some(base) = self.refinement_base(t) {
                    self.may_hold(&base, path, depth + 1)
                } else if let Some(fs) = self.fields(t) {
                    let tys: Vec<Ty> = fs.into_iter().map(|(_, x)| x).collect();
                    any(&tys, path)
                } else {
                    self.payloads(t).is_some_and(|tys| any(&tys, path))
                };
                path.pop();
                out
            }
        }
    }

    /// Whether `t` is a foreign type of the package (a `foreign resource
    /// type`): its own methods finish it.
    pub(crate) fn foreign(&self, t: &Ty) -> bool {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        self.table(*module)
            .and_then(|tb| tb.types.get(&**name))
            .is_some_and(|it| it.kind == crate::items::ItemKind::ForeignType)
    }

    /// Whether a value of `t` is, or holds, a resource:
    /// [`Self::holds_resource`] without tasks (spec section 10, rule 1).
    pub(crate) fn holds_linear(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Linear)
    }

    /// Whether a value of `t` must be finished on every normal exit: it is,
    /// or holds, a resource whose type declares `requires` (spec section
    /// 10, rule 4; decision RS-11).
    /// What an owner's parameter of a package resource type that may take
    /// a resource as a type argument holds: a resource, since the type's
    /// argument is treated as its field, and one to finish when the type
    /// declares `requires` (DOC-SPEC 10, rule 6; decision SL-29). Any
    /// other type parameter is unknown until it is settled.
    fn wrapped_param(&self, p: &ParamId, leaf: Leaf) -> Tri {
        // One bounded by `Data` is never a resource.
        if self.data_bounded(p) {
            return Tri::Unknown;
        }
        let head = || match self.param_self(p)? {
            Ty::Named(d @ Def::Pkg { .. }, _) if super::infer::capture::resource_head(self, &d) => {
                Some(Ty::Named(d, Vec::new()))
            }
            _ => None,
        };
        match leaf {
            Leaf::Discard | Leaf::Resource | Leaf::Linear if head().is_some() => Tri::Yes,
            Leaf::Required => match head() {
                Some(h) if self.requires_names(&h).is_some() => Tri::Yes,
                _ => Tri::Unknown,
            },
            _ => Tri::Unknown,
        }
    }

    /// Whether `t` holds, by a type argument, a value that must be
    /// finished where it cannot be: in a std resource type, or in a
    /// package one that declares no `requires`. That type argument has
    /// its own E0422 or E0506, so the type holding it reports nothing more
    /// (DOC-SPEC 10, rule 6).
    pub(crate) fn misplaced_required(&self, t: &Ty, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        match t {
            Ty::Named(_, args) => args.iter().any(|a| {
                self.head_arg_code(t, a).is_some() || self.misplaced_required(a, depth + 1)
            }),
            Ty::Tuple(a) => a.iter().any(|x| self.misplaced_required(x, depth + 1)),
            _ => false,
        }
    }

    /// The code for resource type `head` taking type argument `arg`, which
    /// must be finished, where `head` cannot finish it (DOC-SPEC 10, rule
    /// 6): E0422 when `head` is a std resource type and runs none of the
    /// `requires` names `arg` declares, E0506 when `head` is a package one
    /// that declares no `requires`.
    pub(crate) fn head_arg_code(&self, head: &Ty, arg: &Ty) -> Option<&'static str> {
        let Ty::Named(def, _) = head else {
            return None;
        };
        if !super::infer::capture::resource_head(self, def) {
            return None;
        }
        match def {
            Def::Std(m, n) => {
                let names = self.requires_names(arg)?;
                let runs = STD_RUNS_ARG
                    .iter()
                    .find(|&&(a, b, _)| (a, b) == (*m, *n))
                    .map_or(&[][..], |&(_, _, r)| r);
                // Finished by any one of its named methods (rule 4).
                (!names.iter().any(|x| runs.contains(&x.as_str())))
                    .then_some("resource-storage-forbidden")
            }
            Def::Pkg { .. } => (self.holds_required(arg) == Tri::Yes
                && self.requires_names(head).is_none())
            .then_some("resource-requires-missing"),
            _ => None,
        }
    }

    pub(crate) fn holds_required(&self, t: &Ty) -> Tri {
        self.holds_once(t, Leaf::Required)
    }

    /// The first part of package type `decl` (a field, by name, or a
    /// variant's payload) whose value must be finished: E0506 when the
    /// type declares no `requires` (decision RS-11).
    pub(crate) fn required_part(
        &self,
        module: usize,
        unit: usize,
        decl: u32,
    ) -> Option<(Option<String>, Ty)> {
        let (t, _) = self.decl_type(module, unit, decl);
        if let Some(fs) = self.fields(&t) {
            return fs
                .into_iter()
                .find(|(_, ft)| {
                    self.holds_required(ft) == Tri::Yes && !self.misplaced_required(ft, 0)
                })
                .map(|(n, ft)| (Some(n), ft));
        }
        self.payloads(&t)?
            .into_iter()
            .find(|ft| self.holds_required(ft) == Tri::Yes && !self.misplaced_required(ft, 0))
            .map(|ft| (None, ft))
    }

    /// The names `t`'s own type lists after `requires`, when it declares
    /// it: a value of it is finished as a whole, never field by field.
    pub(crate) fn requires_names(&self, t: &Ty) -> Option<Vec<String>> {
        match t {
            Ty::Named(Def::Std(m, n), _) => STD_REQUIRED
                .iter()
                .find(|&&(a, b, _)| (a, b) == (*m, *n))
                .map(|(_, _, names)| names.iter().map(|x| x.to_string()).collect()),
            Ty::Named(Def::Pkg { module, name }, _) => {
                let it = self.table(*module)?.types.get(&**name)?;
                let ast = self.ast(it.unit)?;
                let req = ast.node_of(it.node, SyntaxKind::Requires)?;
                Some(
                    super::requires::names(ast, req)
                        .into_iter()
                        .map(|k| ast.text(k).to_string())
                        .collect(),
                )
            }
            _ => None,
        }
    }

    /// The method, function or constant `name` of a package type.
    pub(crate) fn method(&self, t: &Ty, name: &str) -> Option<Item> {
        let Ty::Named(Def::Pkg { module, name: ty }, _) = t else {
            return None;
        };
        self.table(*module)?.methods.get(&**ty)?.get(name).copied()
    }

    /// Looks member `name` up on a receiver of type `t` (spec section 5,
    /// decision MB-1). In a call (`call`) the candidates are methods:
    /// the type's own, or those of a type parameter's bounds.
    /// Outside a call they are fields; a method there, or a field in a
    /// call, is reported as such.
    pub(crate) fn member(&self, t: &Ty, name: &str, call: bool) -> Found {
        if let Ty::Named(Def::Prelude(TEST), _) = t {
            return test_member(name, call);
        }
        if !call {
            if let Some(ft) = self.field(t, name) {
                return Found::Field(ft);
            }
            return match self.method_of(t, name) {
                Found::Nothing => Found::Nothing,
                Found::Own(it) => Found::MethodValue(Some(it)),
                _ => Found::MethodValue(None),
            };
        }
        match self.method_of(t, name) {
            Found::Nothing => match self.field(t, name) {
                Some(ft) => Found::FieldCall(callable(&self.root(&ft))),
                None => Found::Nothing,
            },
            found => found,
        }
    }

    /// What `x.name` reaches for `x` of type `t`: a type parameter's bounds
    /// alone, an interface type's interface alone, else the method of
    /// [`Env::own_method`]. A function or a
    /// constant with no receiver counts only when no level has a method, as
    /// what the caller reports. A built-in method is left to the caller.
    fn method_of(&self, t: &Ty, name: &str) -> Found {
        if let Ty::Param(p) = t {
            return self.param_method(p, t, name);
        }
        if let Ty::Named(iface, args) = t
            && self.is_iface_type(t)
        {
            return match self.iface_member(iface, name) {
                IfaceMember::Fn(_) => Found::Bound(Bound {
                    iface: iface.clone(),
                    args: args.clone(),
                }),
                _ => Found::Nothing,
            };
        }
        match self.own_method(t, name) {
            Some(Served::Own(it, _)) => return Found::Own(it),
            Some(Served::Std(sig, _)) => return Found::Std(sig),
            Some(Served::Stray) => return Found::Stray,
            Some(Served::Builtin(..) | Served::Bound(_)) => return Found::Nothing,
            None => {}
        }
        self.levels(t)
            .find_map(|l| match self.listed_here(&l, name) {
                Found::Nothing => None,
                found => Some(found),
            })
            .unwrap_or(Found::Nothing)
    }

    /// The member `name` of `t`'s own level only: what a type path reaches
    /// (DOC-SPEC 12, decision SB-6b).
    pub(crate) fn member_here(&self, t: &Ty, name: &str) -> Found {
        if let Ty::Param(p) = t {
            return self.param_method(p, t, name);
        }
        if self.stray(t, name) && self.method(t, name).is_none() {
            return Found::Stray;
        }
        self.listed_here(t, name)
    }

    /// The names of `t`'s members that a use of kind `wanted` in module
    /// `here` could have meant, sorted and deduplicated: what
    /// `name-member-unknown` picks the closest from (decision NM-2).
    /// Private items of other modules, and the fields of another module's
    /// `pub opaque` type, are left out.
    pub(crate) fn member_names(&self, t: &Ty, wanted: Wanted, here: usize) -> Vec<String> {
        let item_kind = |it: &Item| {
            if it.kind == ItemKind::Const {
                MemberKind::Const
            } else {
                MemberKind::of_fn(self.item_sig(it).receiver.is_some())
            }
        };
        let iface_kind = |d: &Def, n: &str| {
            MemberKind::of_fn(matches!(self.iface_member(d, n),
                IfaceMember::Fn(s) if s.receiver.is_some()))
        };
        let levels: Vec<Ty> = match wanted {
            Wanted::PathCall | Wanted::PathValue => vec![t.clone()],
            Wanted::Methods | Wanted::Fields => self.levels(t).collect(),
        };
        let mut out: Vec<String> = Vec::new();
        for l in &levels {
            if wanted == Wanted::Fields {
                out.extend(self.accessors(l).into_iter().map(|(n, _)| n.to_string()));
                let hidden = matches!(l, Ty::Named(Def::Pkg { module, .. }, _) if *module != here)
                    && self.opaque(l);
                if !hidden {
                    out.extend(self.fields(l).into_iter().flatten().map(|(n, _)| n));
                }
                continue;
            }
            if let Ty::Param(p) = l {
                for b in self.bounds(p) {
                    let names = self.iface_fn_names(&b.iface);
                    out.extend(
                        names
                            .into_iter()
                            .filter(|n| wanted.fits(iface_kind(&b.iface, n))),
                    );
                }
                continue;
            }
            if let Ty::Named(d, _) = l
                && self.is_iface_type(l)
            {
                let names = self.iface_fn_names(d);
                out.extend(names.into_iter().filter(|n| wanted.fits(iface_kind(d, n))));
                continue;
            }
            if let Ty::Named(Def::Pkg { module, name }, _) = l
                && let Some(ms) = self.table(*module).and_then(|tb| tb.methods.get(&**name))
            {
                for (n, it) in ms {
                    let visible = it.public || self.module_of(it.unit) == Some(here);
                    if visible && wanted.fits(item_kind(it)) {
                        out.push(n.clone());
                    }
                }
            }
            let shared = (self.caller_type(l)).then(|| Owner::CALLER.ty());
            let listed =
                (self.std.members_of(l)).chain(shared.iter().flat_map(|c| self.std.members_of(c)));
            out.extend(
                listed
                    .filter(|(_, s)| wanted.fits(MemberKind::of_fn(s.receiver.is_some())))
                    .map(|(n, _)| n.clone()),
            );
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The names of the functions interface `iface` declares, in no
    /// particular order.
    pub(crate) fn iface_fn_names(&self, iface: &Def) -> Vec<String> {
        match iface {
            Def::Prelude(name) => PRELUDE_IFACE_METHODS
                .iter()
                .find(|(i, _)| i == name)
                .map(|(_, ms)| ms.iter().map(|m| (*m).to_string()).collect())
                .unwrap_or_default(),
            Def::Std(m, n) => self
                .std
                .iface(m, n)
                .into_iter()
                .flatten()
                .map(|(x, _)| x.clone())
                .collect(),
            Def::Pkg { module, name } => {
                let Some(it) = self.table(*module).and_then(|tb| tb.types.get(&**name)) else {
                    return Vec::new();
                };
                let Some(ast) = self.ast(it.unit) else {
                    return Vec::new();
                };
                ast.nodes(it.node)
                    .filter(|&f| ast.kind(f) == Some(SyntaxKind::FnSig))
                    .filter_map(|f| ast.lower(f).map(|t| ast.text(t).to_string()))
                    .collect()
            }
        }
    }

    /// `t`'s own member `name`, or the one its std listing gives.
    fn listed_here(&self, t: &Ty, name: &str) -> Found {
        if let Some(it) = self.method(t, name) {
            return Found::Own(it);
        }
        match self.std_member(t, name) {
            Some((_, sig)) => Found::Std(Rc::clone(sig)),
            None => Found::Nothing,
        }
    }

    /// The std member `name` of `t`, with the owner that lists it: `t`'s
    /// own, or `C` for a type it stands for ([`Env::caller_type`]).
    pub(crate) fn std_member(&self, t: &Ty, name: &str) -> Option<(Owner, &Rc<Sig>)> {
        let own = Owner::of(t).and_then(|o| Some((o, self.std.member(&o.ty(), name)?)));
        own.or_else(|| {
            let c = Owner::CALLER;
            let sig = (self.caller_type(t)).then(|| self.std.member(&c.ty(), name))??;
            Some((c, sig))
        })
    }

    /// Method `name` of type parameter `p`, the type `me` (design 018):
    /// from a bound that declares it. Bounds that give it one signature,
    /// `me` and their arguments put in, are one method.
    fn param_method(&self, p: &ParamId, me: &Ty, name: &str) -> Found {
        let mut hits: Vec<(Bound, Sig)> = Vec::new();
        for b in self.bounds(p) {
            if let Some(sig) = self.bound_member(&b, name, me)
                && !hits.iter().any(|(_, s)| s.same(&sig))
            {
                hits.push((b, sig));
            }
        }
        match hits.len() {
            0 => Found::Nothing,
            1 => hits.pop().map_or(Found::Nothing, |(b, _)| Found::Bound(b)),
            _ => Found::Ambiguous(hits.into_iter().map(|(b, _)| b.iface).collect()),
        }
    }

    /// Whether a type parameter inside `t` has a bound that did not
    /// resolve: its E0199 is the root, so checks on `t` stay silent.
    pub(crate) fn lost_param(&self, t: &Ty) -> bool {
        fn walk(env: &Env<'_>, t: &Ty, depth: usize) -> bool {
            if depth > MAX_DEPTH {
                return false;
            }
            match t {
                Ty::Param(p) => !env.bounds_known(p),
                Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                    a.iter().any(|x| walk(env, x, depth + 1))
                }
                Ty::Fn(ps, r) => {
                    ps.iter().any(|(_, x)| walk(env, x, depth + 1)) || walk(env, r, depth + 1)
                }
                _ => false,
            }
        }
        walk(self, t, 0)
    }

    /// What `PathType` `n` names, its arguments aside: an interface
    /// included.
    pub(crate) fn path_head(&self, sc: &Scope, n: u32) -> Ty {
        match self.ast(sc.unit) {
            Some(ast) => self.path_type(sc, &ast, n, Vec::new()),
            None => Ty::Unknown,
        }
    }

    /// Whether every bound of type parameter `p` resolved to an interface
    /// with the right number of arguments, so its member set is known
    /// (decisions GN-4, GN-22).
    pub(crate) fn bounds_known(&self, p: &ParamId) -> bool {
        self.written_bounds(p).iter().all(Option::is_some)
    }

    /// The `impl iface for t` that applies to `t`, or to the nearest level
    /// of its refinement chain that has one (decision IV-22b); a blanket
    /// impl applies to every type (decision IP-5). A chain that meets a
    /// cycle, or is deeper than `MAX_REFINEMENT_LEVELS`, has none past that point.
    pub(crate) fn impl_for(&self, t: &Ty, iface: &Def) -> Option<&ImplEntry> {
        self.impl_here(t, iface).or_else(|| {
            self.levels(t)
                .skip(1)
                .find_map(|l| self.impl_here(&l, iface))
        })
    }

    /// The impl of `iface` for `t` itself, not for a base of its chain.
    pub(crate) fn impl_here(&self, t: &Ty, iface: &Def) -> Option<&ImplEntry> {
        let key = impl_key(t);
        self.impls_for(t).find(|e| {
            e.iface.as_ref() == Some(iface)
                && (e.key == ImplKey::Blanket
                    || (key.as_ref() == Some(&e.key) && target_fits(&e.target, e.node, t, 0)))
        })
    }

    /// Whether `t`'s refinement chain meets a cycle of bases, a level
    /// that is its own base included, or is deeper than
    /// `MAX_REFINEMENT_LEVELS` levels: either has its own E0254 (decision IV-9, DOC-SPEC 12).
    /// Exact before [`Env::cyclic`] is filled in, as impls are judged.
    pub(crate) fn meets_cycle(&self, t: &Ty) -> bool {
        let mut seen = std::collections::HashSet::new();
        let mut last = None;
        for l in self.levels(t) {
            if self.in_cycle(&l) || self.refinement_base(&l).as_ref() == Some(&l) {
                return true;
            }
            if !seen.insert(l.clone()) {
                return true;
            }
            last = Some(l);
        }
        // `levels` stops after `MAX_REFINEMENT_LEVELS` refinements and the
        // root: a last item that still has a base is one refinement too
        // many.
        seen.len() == MAX_REFINEMENT_LEVELS + 1
            && last.and_then(|l| self.refinement_base(&l)).is_some()
    }

    /// Whether `t`'s refinement chain is deeper than
    /// `MAX_REFINEMENT_LEVELS` levels without meeting a cycle of bases, a
    /// level that is its own base, or a level twice: those have their
    /// E0254 at their declarations (DOC-SPEC 12). `rooted` holds, for
    /// types whose chain was found to end at a root, how many refinement
    /// levels lie above it; this walk adds the ones it finds, so asking
    /// about each type of a nest costs one level each.
    pub(crate) fn too_deep(
        &self,
        t: &Ty,
        rooted: &mut std::collections::HashMap<Ty, usize>,
    ) -> bool {
        self.too_deep_by(t, rooted, |t| t)
    }

    /// [`Env::too_deep`] on a type whose levels may be inference
    /// variables: `step` gives each level's form with the variables at
    /// its top followed; `t`'s own head is taken as it is. A chain that
    /// ends at an unbound variable may grow once the variable is decided,
    /// so it is not kept in `rooted`.
    pub(crate) fn too_deep_by(
        &self,
        t: &Ty,
        rooted: &mut std::collections::HashMap<Ty, usize>,
        step: impl Fn(Ty) -> Ty,
    ) -> bool {
        // A type that is no refinement is its own root: answered before
        // `rooted`, whose lookup hashes all of `t`.
        if !self.names_refinement(t) {
            return false;
        }
        if let Some(&r) = rooted.get(t) {
            return r > MAX_REFINEMENT_LEVELS;
        }
        let mut path: Vec<Ty> = Vec::new();
        let mut l = step(t.clone());
        let above = loop {
            if let Some(&r) = rooted.get(&l) {
                break r;
            }
            // Each level so far has a base: one past the limit is too
            // deep.
            if path.len() > MAX_REFINEMENT_LEVELS {
                return true;
            }
            if self.in_cycle(&l) {
                return false;
            }
            let Some(b) = self.refinement_base(&l) else {
                break 0;
            };
            // No level is its own base or met twice: a declaration whose
            // chain does that is in `cyclic` (`refine_decl`), which
            // `in_cycle` answers first, and `path`'s length bounds the
            // walk besides.
            path.push(l);
            l = step(b);
        };
        let total = path.len().saturating_add(above);
        if matches!(l, Ty::Var(_)) {
            return total > MAX_REFINEMENT_LEVELS;
        }
        for (i, p) in path.into_iter().enumerate() {
            rooted.insert(p, total.saturating_sub(i));
        }
        total > MAX_REFINEMENT_LEVELS
    }

    /// The index of the type parameter of refinement declaration
    /// `(unit, decl)` that its chain, walked in its own parameters, ends
    /// at as a bare parameter: 0 for `W<T> = T`, `V<T> = W<T>` and
    /// `Fst<A, B> = A`, none for `L<T> = List<T>`.
    pub(crate) fn spine_arg(&self, (unit, decl): (usize, u32)) -> Option<usize> {
        let ast = self.ast(unit)?;
        let base = crate::lower::refine_base(&ast, ast.node_of(decl, SyntaxKind::RefineDef)?)?;
        let base = self.lower(&self.decl_scope(unit, decl), base);
        match self.levels(&base).last()? {
            Ty::Param(p) if p.unit == unit && p.owner == decl => Some(p.index),
            _ => None,
        }
    }

    /// `t`, then each base of its refinement chain in turn, nearest
    /// first. Stops after a level on a cycle of bases, after a level that
    /// is its own base, and after `MAX_REFINEMENT_LEVELS + 1` items: a
    /// legal chain's `MAX_REFINEMENT_LEVELS` refinements and its root
    /// (DOC-SPEC 12).
    pub(crate) fn levels(&self, t: &Ty) -> impl Iterator<Item = Ty> {
        std::iter::successors(Some(t.clone()), |l| {
            if self.in_cycle(l) {
                return None;
            }
            self.refinement_base(l).filter(|b| b != l)
        })
        .take(MAX_REFINEMENT_LEVELS + 1)
    }

    /// The first of `t`'s [`Env::levels`] whose head is `head`, its type
    /// arguments put in: `Few<LongWord>` at `List` is `List<LongWord>`.
    pub(crate) fn level_at(&self, t: &Ty, head: &Def) -> Option<Ty> {
        self.levels(t)
            .find(|l| matches!(l, Ty::Named(e, _) if e == head))
    }

    /// Whether `t` is a capability type of a package (spec section 8).
    pub(crate) fn capability_type(&self, t: &Ty) -> bool {
        matches!(t, Ty::Named(Def::Pkg { module, name }, _)
            if self.table(*module).is_some_and(|tb| tb.capabilities.contains(&**name)))
    }

    /// Whether `t` is what a std listing's `C` may stand for: `Io`,
    /// `TaskScope` or a capability type (spec section 11).
    pub(crate) fn caller_type(&self, t: &Ty) -> bool {
        matches!(t, Ty::Named(Def::Prelude("Io" | "TaskScope"), _)) || self.capability_type(t)
    }

    /// Whether a value of `t` is itself second-class (spec section 8): a
    /// capability, `Task`, or a std type that holds a capability
    /// (`rand.Secure`).
    pub(crate) fn second_class(&self, t: &Ty) -> bool {
        match t {
            Ty::Named(Def::Prelude(n), _) => super::infer::second_class_prelude(n),
            Ty::Named(Def::Std(m, n), _) => std_lib::holds_capability(m, n).is_some(),
            _ => self.capability_type(t),
        }
    }

    /// Whether `t` is or holds a second-class type anywhere.
    pub(crate) fn holds_second_class(&self, t: &Ty) -> bool {
        self.second_class_inside(t, 0)
    }

    fn second_class_inside(&self, t: &Ty, depth: usize) -> bool {
        if depth > MAX_DEPTH {
            return false;
        }
        if self.second_class(t) {
            return true;
        }
        match t {
            Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
                a.iter().any(|x| self.second_class_inside(x, depth + 1))
            }
            _ => false,
        }
    }

    /// The fields a capability `t` has besides a capability type's parts,
    /// by name and type: `Io`'s [`ACCESSORS`], `Group<C>`'s `io`, and
    /// `scope`.
    fn accessors(&self, t: &Ty) -> Vec<(&'static str, Ty)> {
        let mut out = Vec::new();
        if let Ty::Named(Def::Prelude(c), args) = t {
            let own = ACCESSORS.iter().filter(|(o, _, _)| o == c);
            out.extend(own.map(|(_, n, ft)| (*n, Ty::prelude(ft, Vec::new()))));
            if *c == "Group" {
                out.push(("io", args.first().cloned().unwrap_or(Ty::Unknown)));
            }
        }
        if self.caller_type(t) {
            out.push(("scope", Ty::prelude("TaskScope", Vec::new())));
        }
        out
    }

    fn field(&self, t: &Ty, name: &str) -> Option<Ty> {
        if let Some((_, ft)) = self.accessors(t).into_iter().find(|(n, _)| *n == name) {
            return Some(ft);
        }
        self.fields(t)?
            .into_iter()
            .find(|(l, _)| l == name)
            .map(|(_, ft)| ft)
    }

    /// Whether every member of `t` is known: a package record, sum,
    /// newtype or interface, a tuple or `()` (decision MB-2), a primitive, a listed
    /// prelude type or prelude sum, or a std type with no fields.
    pub(crate) fn closed(&self, t: &Ty) -> bool {
        if matches!(
            t,
            Ty::Tuple(_) | Ty::Unit | Ty::Named(Def::Prelude(TEST), _)
        ) {
            return true;
        }
        // A capability's members are its listing and its accessors, and a
        // std type with no body has only its listing (decision SL-24). A
        // primitive or a prelude type with a listing has that listing, its
        // built-in interface methods and the package's impls (SB-1).
        match t {
            Ty::Prim(_) => return true,
            // `Trap` is a record: its fields (DOC-SPEC 9) and the rest. The
            // sums `Timed` and `TrapKind` have no listing: only the
            // package's impls (decision GN-30).
            Ty::Named(Def::Prelude(n), _) => {
                return super::std_sigs::Owner::of(t).is_some()
                    || matches!(*n, "Trap" | "Timed" | "TrapKind");
            }
            Ty::Named(Def::Std(m, n), _) => return self.std.sealed(m, n),
            _ if self.is_iface_type(t) => return true,
            _ => {}
        }
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        let Some((unit, decl)) = self.type_decl(*module, name) else {
            return false;
        };
        let Some(ast) = self.ast(unit) else {
            return false;
        };
        [
            SyntaxKind::RecordDef,
            SyntaxKind::SumDef,
            SyntaxKind::NewtypeDef,
        ]
        .into_iter()
        .any(|k| ast.node_of(decl, k).is_some())
    }

    /// Whether package type `t` is `pub opaque`.
    pub(crate) fn opaque(&self, t: &Ty) -> bool {
        let Ty::Named(Def::Pkg { module, name }, _) = t else {
            return false;
        };
        let Some((unit, decl)) = self.type_decl(*module, name) else {
            return false;
        };
        self.ast(unit)
            .is_some_and(|a| a.has_keyword(decl, Keyword::Opaque))
    }
}

/// The key of the impls that apply to `t` by its head; `None` when only
/// blanket impls can.
pub(crate) fn impl_key(t: &Ty) -> Option<ImplKey> {
    match t {
        Ty::Named(d, _) => Some(ImplKey::Named(d.clone())),
        Ty::Prim(p) => Some(ImplKey::Prim(*p)),
        Ty::Tuple(ts) => Some(ImplKey::Tuple(ts.len())),
        Ty::Unit => Some(ImplKey::Unit),
        _ => None,
    }
}

/// Whether two impls may apply to one type: either is blanket, or their
/// targets fit each other with each one's parameters free.
pub(crate) fn impls_overlap(a: &ImplEntry, b: &ImplEntry) -> bool {
    a.key == ImplKey::Blanket
        || b.key == ImplKey::Blanket
        || (a.key == b.key
            && (target_fits(&a.target, a.node, &b.target, 0)
                || target_fits(&b.target, b.node, &a.target, 0)))
}

/// Whether an impl's `target` may be the receiver `t`: the line's own
/// parameters and undecided parts of `t` match anything (decision MB-5).
fn target_fits(target: &Ty, imp: u32, t: &Ty, depth: usize) -> bool {
    fit(target, imp, t, depth, &mut Vec::new())
}

/// [`target_fits`], recording what each of the impl's parameters stands
/// for in `binds`, by index; the first binding of a parameter wins.
pub(crate) fn fit(
    target: &Ty,
    imp: u32,
    t: &Ty,
    depth: usize,
    binds: &mut Vec<(usize, Ty)>,
) -> bool {
    fit_by(target, imp, t, depth, &mut |p, t| {
        if !binds.iter().any(|(i, _)| *i == p.index) {
            binds.push((p.index, t.clone()));
        }
    })
}

/// [`fit`], recording each of the impl's parameters by its `ParamId`, the
/// one its methods' types hold; the first binding of a parameter wins.
pub(crate) fn fit_params(target: &Ty, imp: u32, t: &Ty, binds: &mut Vec<(ParamId, Ty)>) -> bool {
    fit_by(target, imp, t, 0, &mut |p, t| {
        if !binds.iter().any(|(q, _)| q == p) {
            binds.push((p.clone(), t.clone()));
        }
    })
}

/// [`target_fits`], calling `bind` with each of the impl's parameters the
/// target holds and what it stands for.
fn fit_by(
    target: &Ty,
    imp: u32,
    t: &Ty,
    depth: usize,
    bind: &mut dyn FnMut(&ParamId, &Ty),
) -> bool {
    if depth > MAX_DEPTH {
        return true;
    }
    match (target, t) {
        (Ty::Param(p), _) if p.owner == imp => {
            bind(p, t);
            true
        }
        (_, Ty::Unknown | Ty::Var(_)) | (Ty::Unknown, _) => true,
        (Ty::Named(d, a), Ty::Named(e, b)) => {
            d == e
                && a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| fit_by(x, imp, y, depth + 1, bind))
        }
        (Ty::Tuple(a), Ty::Tuple(b)) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(x, y)| fit_by(x, imp, y, depth + 1, bind))
        }
        _ => target == t,
    }
}

/// What a member lookup found.
pub(crate) enum Found {
    /// A method, function or constant of the type.
    Own(Item),
    /// A name that has its own report, so this use adds nothing.
    Stray,
    /// A field, with its type.
    Field(Ty),
    /// A method or constant named on a value outside a call: there are no
    /// method values. The package's, when it is one.
    MethodValue(Option<Item>),
    /// A field named as a method in a call: `r.f(x)` for `(r.f)(x)`.
    /// Whether the field's type may be a function.
    FieldCall(bool),
    /// The method of two or more bounds, with signatures that differ
    /// (E0220).
    Ambiguous(Vec<Def>),
    /// A method a type parameter's bound declares (design 018), with the
    /// bound's arguments.
    Bound(Bound),
    /// A modelled method of a prelude capability: `Test`'s (DOC-SPEC 12).
    Prelude(Sig),
    /// A std member of a prelude type (DOC-SPEC 13, design 027): a method,
    /// or an associated function reached through a value.
    Std(Rc<Sig>),
    Nothing,
}

/// Which members a use that found none could have meant (decision NM-2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    /// A call on a value, `x.m(…)`: the `self` methods, at every
    /// refinement level.
    Methods,
    /// A value's member outside a call, `x.m`: the fields, at every level,
    /// those of a `pub opaque` type only in its own module.
    Fields,
    /// A type path called, `T.m(…)`: `T`'s own associated functions and
    /// `self` methods (the second through MB-8's second spelling).
    PathCall,
    /// A type path outside a call, `T.m`: `T`'s own constants and
    /// associated functions, never a method (MB-11).
    PathValue,
}

impl Wanted {
    /// The members a type path `T.m` could have meant: `call` whether
    /// it is called.
    pub(crate) fn path(call: bool) -> Self {
        if call {
            Self::PathCall
        } else {
            Self::PathValue
        }
    }

    /// Whether a member of kind `k` is one this use could have meant.
    fn fits(self, k: MemberKind) -> bool {
        match self {
            Self::Methods => k == MemberKind::Method,
            Self::Fields => false,
            Self::PathCall => k != MemberKind::Const,
            Self::PathValue => k != MemberKind::Method,
        }
    }
}

/// What a type's member is, for [`Wanted::fits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MemberKind {
    Const,
    /// An associated function: no `self`.
    Function,
    Method,
}

impl MemberKind {
    /// A function's kind: `takes_self` whether it has a receiver.
    fn of_fn(takes_self: bool) -> Self {
        if takes_self {
            Self::Method
        } else {
            Self::Function
        }
    }
}

/// What an interface declares under a name.
pub(crate) enum IfaceMember {
    /// A method or associated function.
    Fn(Sig),
    Law,
    Nothing,
}

/// The signature of prelude interface `iface`'s `member` (spec section 6),
/// `Self` free and last of its `tparams`.
fn prelude_iface_sig(iface: &str, member: &str) -> Option<Sig> {
    let self_id = prelude_param(0, "Self");
    let s = || Ty::Param(self_id.clone());
    let other = |ty: Ty| Param {
        node: 0,
        name: "other".to_string(),
        labeled: false,
        mode: Mode::Read,
        ty,
    };
    let (params, result) = match (iface, member) {
        ("Ord", "cmp") => (vec![other(s())], Ty::prelude("Ordering", Vec::new())),
        ("Show", "show") => (Vec::new(), Ty::Prim(Prim::String)),
        ("Add", "add") | ("Sub", "sub") | ("Mul", "mul") => (vec![other(s())], s()),
        _ => return None,
    };
    Some(Sig {
        params,
        result,
        tparams: vec![self_id.clone()],
        receiver: Some((Mode::Read, s())),
    })
}

/// The capability accessors of DOC-SPEC 8's table, fields of `Io`
/// (`io.fs`, `io.clock`, …; decision SL-15). `io.group` is a method
/// (DOC-SPEC 11). [`Env::accessors`] adds `Group`'s `io` and `scope`.
pub(crate) const ACCESSORS: &[(&str, &str, &str)] = &[
    ("Io", "clock", "Clock"),
    ("Io", "net", "Net"),
    ("Io", "fs", "Fs"),
    ("Io", "rand", "Rand"),
    ("Io", "env", "Env"),
    ("Io", "proc", "Proc"),
    ("Io", "console", "Console"),
    ("Io", "log", "Log"),
    ("Io", "native", "Foreign"),
];

/// Whether `name` is `Io` or a capability got from one (`Console`,
/// `FsRead`, …): the compiled backend's `Io` token (BK-50).
pub(crate) fn is_io_member(name: &str) -> bool {
    name != "Group" && std_lib::CAPABILITIES.contains(&name)
}

/// The prelude capability of test files (DOC-SPEC 12).
pub(crate) const TEST: &str = "Test";

/// The owner of the prelude constructors' type parameters, under the
/// prelude's `unit: usize::MAX`. Each synthetic owner there is distinct.
const PRELUDE_OWNER: u32 = u32::MAX;

/// The owner of `Test`'s methods' type parameters: none is written, so
/// their `T: Data` bound comes from [`Env::written_bounds`]. Distinct from
/// [`PRELUDE_OWNER`], so prelude constructors get no such bound.
/// Whether a field of type `t` may be called: a function, or a type not
/// known yet.
fn callable(t: &Ty) -> bool {
    matches!(t, Ty::Fn(..) | Ty::Param(_) | Ty::Var(_) | Ty::Unknown)
}

const TEST_OWNER: u32 = PRELUDE_OWNER - 1;

/// Member `name` of a `Test` value: the field `io` and the methods of
/// DOC-SPEC 12. `Test` is closed, so anything else is [`Found::Nothing`].
fn test_member(name: &str, call: bool) -> Found {
    match (test_sig(name), call) {
        (Some(sig), true) => Found::Prelude(sig),
        (Some(_), false) => Found::MethodValue(None),
        (None, false) if name == "io" => Found::Field(Ty::prelude("Io", Vec::new())),
        (None, true) if name == "io" => Found::FieldCall(false),
        (None, _) => Found::Nothing,
    }
}

/// The signature of method `name` of `Test` (DOC-SPEC 12).
fn test_sig(name: &str) -> Option<Sig> {
    let t_id = ParamId {
        unit: usize::MAX,
        owner: TEST_OWNER,
        index: 0,
        name: Rc::from("T"),
    };
    let t = || Ty::Param(t_id.clone());
    let p = |name: &str, labeled: bool, ty: Ty| Param {
        node: 0,
        name: name.to_string(),
        labeled,
        mode: Mode::Read,
        ty,
    };
    let test = || Ty::prelude(TEST, Vec::new());
    let io = || Ty::prelude("Io", Vec::new());
    let (params, result, generic) = match name {
        "equal" => (
            vec![p("got", false, t()), p("want", true, t())],
            Ty::Unit,
            true,
        ),
        "not_equal" => (
            vec![p("got", false, t()), p("unwanted", true, t())],
            Ty::Unit,
            true,
        ),
        "check" => (
            vec![
                p("that", true, Ty::Prim(Prim::Bool)),
                p("reason", true, Ty::Prim(Prim::String)),
            ],
            Ty::Unit,
            false,
        ),
        "fail" => (
            vec![p("reason", false, Ty::Prim(Prim::String))],
            Ty::Never,
            false,
        ),
        "forall" => (
            vec![p(
                "body",
                false,
                Ty::Fn(
                    vec![(Mode::Read, test()), (Mode::Read, t())],
                    Box::new(Ty::Unit),
                ),
            )],
            Ty::Unit,
            true,
        ),
        "simulated" => (vec![p("seed", true, Ty::Prim(Prim::Int))], io(), false),
        "system" => (Vec::new(), io(), false),
        _ => return None,
    };
    Some(Sig {
        params,
        result,
        tparams: if generic { vec![t_id] } else { Vec::new() },
        receiver: Some((Mode::Read, test())),
    })
}

/// A constructor: the type it builds (with its own parameters free), those
/// parameters, and its fields in declaration order.
#[derive(Clone, Debug)]
pub(crate) struct Ctor {
    pub(crate) owner: Ty,
    pub(crate) tparams: Vec<ParamId>,
    pub(crate) fields: Vec<(String, Ty)>,
}

fn prelude_param(index: usize, name: &str) -> ParamId {
    ParamId {
        unit: usize::MAX,
        owner: PRELUDE_OWNER,
        index,
        name: Rc::from(name),
    }
}

/// The fields of the prelude record `Trap`, in DOC-SPEC 9's order.
pub(crate) fn trap_fields() -> Vec<(String, Ty)> {
    let text = || Ty::Prim(Prim::String);
    vec![
        ("kind".into(), Ty::prelude("TrapKind", Vec::new())),
        ("message".into(), text()),
        ("location".into(), text()),
        ("trace".into(), Ty::prelude("List", vec![text()])),
    ]
}

/// A prelude constructor.
pub(crate) fn prelude_ctor(name: &str) -> Option<Ctor> {
    let t = || prelude_param(0, "T");
    let e = || prelude_param(1, "E");
    let simple = |ty: &'static str| Ctor {
        owner: Ty::prelude(ty, Vec::new()),
        tparams: Vec::new(),
        fields: Vec::new(),
    };
    Some(match name {
        "Some" | "None" => Ctor {
            owner: Ty::prelude("Option", vec![Ty::Param(t())]),
            tparams: vec![t()],
            fields: if name == "Some" {
                vec![("value".into(), Ty::Param(t()))]
            } else {
                Vec::new()
            },
        },
        "Ok" | "Err" => Ctor {
            owner: Ty::prelude("Result", vec![Ty::Param(t()), Ty::Param(e())]),
            tparams: vec![t(), e()],
            fields: if name == "Ok" {
                vec![("value".into(), Ty::Param(t()))]
            } else {
                vec![("error".into(), Ty::Param(e()))]
            },
        },
        "Less" | "Equal" | "Greater" => simple("Ordering"),
        "Cancelled" => simple("Cancelled"),
        "Trap" => Ctor {
            fields: trap_fields(),
            ..simple("Trap")
        },
        "Finished" | "TimedOut" => Ctor {
            owner: Ty::prelude("Timed", vec![Ty::Param(t())]),
            tparams: vec![t()],
            fields: if name == "Finished" {
                vec![("value".into(), Ty::Param(t()))]
            } else {
                Vec::new()
            },
        },
        "Assertion" | "Contract" | "Todo" | "OutOfMemory" | "StackOverflow" | "Overflow" => {
            simple("TrapKind")
        }
        _ => return None,
    })
}

/// The mode a parameter or argument is written with: `mut`, `take` or
/// none.
pub(crate) fn param_mode(ast: &Ast<'_>, p: u32) -> Mode {
    if ast.has_keyword(p, Keyword::Mut) {
        Mode::Mut
    } else if ast.has_keyword(p, Keyword::Take) {
        Mode::Take
    } else {
        Mode::Read
    }
}

/// The parts of a written function type: each parameter's mode and type
/// node, and the result's type node after `->` (`()` when there is none).
pub(crate) fn fn_type_shape(ast: &Ast<'_>, n: u32) -> (Vec<(Mode, u32)>, Option<u32>) {
    let mut params = Vec::new();
    let mut mode = Mode::Read;
    let mut result = None;
    let mut after_arrow = false;
    for c in ast.tree().children(n) {
        match c {
            agl_syntax::Child::Token(t) => match ast.token(*t).map(|k| k.kind) {
                Some(TokenKind::Keyword(Keyword::Mut)) => mode = Mode::Mut,
                Some(TokenKind::Keyword(Keyword::Take)) => mode = Mode::Take,
                Some(TokenKind::Punct(agl_syntax::Punct::Arrow)) => after_arrow = true,
                _ => {}
            },
            agl_syntax::Child::Node(m) if after_arrow => result = Some(*m),
            agl_syntax::Child::Node(m) => {
                params.push((mode, *m));
                mode = Mode::Read;
            }
        }
    }
    (params, result)
}

/// The result type node of a function: the type after `->`.
pub(crate) fn result_type(ast: &Ast<'_>, f: u32) -> Option<u32> {
    let mut arrow = false;
    for c in ast.tree().children_past_lead(f) {
        match c {
            agl_syntax::Child::Token(t) => {
                if ast.token(*t).map(|k| k.kind) == Some(TokenKind::Punct(agl_syntax::Punct::Arrow))
                {
                    arrow = true;
                }
            }
            agl_syntax::Child::Node(m) => {
                if arrow && ast.kind(*m).is_some_and(SyntaxKind::is_type) {
                    return Some(*m);
                }
            }
        }
    }
    None
}

/// Whether `t` holds a function type that mentions `me`: a callback that
/// an implementation can hand a `Self` it computed (IV-14b).
fn fn_holds(t: &Ty, me: &super::ty::ParamId, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match t {
        Ty::Fn(..) => super::ty::find_param(t, 0, &|p| p == me).is_some(),
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| fn_holds(x, me, depth + 1))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tuple that doubles `n` times: `2^(n+1) - 1` nodes.
    fn doubled(n: u32) -> Ty {
        (0..n).fold(Ty::Prim(Prim::Int), |t, _| Ty::Tuple(vec![t.clone(), t]))
    }

    #[test]
    fn over_nodes_counts_every_node_up_to_the_cap() {
        // 1023 nodes fit; 2047 do not.
        assert!(!over_nodes(&doubled(9), &mut { MAX_BASE_NODES }));
        assert!(over_nodes(&doubled(10), &mut { MAX_BASE_NODES }));
        assert!(over_nodes(&doubled(12), &mut 3));
    }
}
