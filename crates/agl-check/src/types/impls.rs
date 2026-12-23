//! Conformance and coherence of `impl Interface for Type` (spec section 6,
//! design 017).
//!
//! - E0231: an `impl` outside the module that defines its interface or
//!   its type; a second `impl` of one interface for a type an earlier
//!   one already covers, whatever the interface's arguments; and an `impl`
//!   on a refinement of an interface its base already implements.
//! - E0230: a function the interface declares that the type lacks, one
//!   whose signature differs from the interface's, a private one that the
//!   line shows, and any `impl Data for T` or `impl Json for T`: the
//!   compiler implements both.
//! - E0250 at an `impl` whose type makes a law's parameter not `Data`
//!   ([`law_data`]).

use super::env::{Env, IfaceMember, ImplEntry, Sig, impls_overlap};
use super::serve::Served;
use super::ty::{Def, Mode, ParamId, Ty, has_unknown, subst, write_ty};
use crate::items::{Item, ItemKind};
use crate::syntax::Ast;
use agl_syntax::diag::{Edit, Related};
use agl_syntax::{Applicability, Diagnostic, Keyword, Span, SyntaxKind};

/// Checks the `impl` lines of `unit`. `types` is where the reports of
/// [`super::kinds`] on its written types start in `out`. A line whose header
/// has an error, there or here, is not checked for members: one root cause.
pub(crate) fn check_file(env: &Env<'_>, unit: usize, types: usize, out: &mut Vec<Diagnostic>) {
    let ast = env.ast(unit);
    for (i, e) in env.impls.iter().enumerate() {
        if e.unit != unit {
            continue;
        }
        let Some(iface) = &e.iface else { continue };
        // A union target is a bare union: its E0200 is the one report
        // (decision UN-1).
        if matches!(e.target, Ty::Union(_)) {
            continue;
        }
        let c = Check {
            env,
            unit,
            e,
            iface,
        };
        // `Data` and `Json` are the compiler's: placement and members are moot.
        if super::is_marker(iface) {
            c.data(out);
            continue;
        }
        let line = ast.as_ref().map(|a| a.span(e.node)).unwrap_or_default();
        let bad_type = out
            .get(types..)
            .unwrap_or_default()
            .iter()
            .any(|d| line.start <= d.span.start && d.span.end <= line.end);
        let before = out.len();
        if is_misplaced(e) {
            c.misplaced(out);
        } else {
            c.unconstrained(out);
            // An earlier impl that covers this one (a blanket impl, say)
            // is reported first: a newtype would not escape it.
            match (shadowed(env, i), &e.over_base) {
                (Some(f), _) => c.duplicate(f, out),
                // A method that repeats the base's is the one report.
                (None, Some(_)) if c.contested() => {}
                (None, Some(base)) => c.over_base(base, out),
                (None, None) => {}
            }
        }
        if !bad_type && out.len() == before && e.over_base.is_none() {
            // An operator the type cannot have is no error of the header.
            c.impure(out);
            c.conformance(out);
        }
    }
    relied_requires(env, unit, out);
}

/// The earlier impl of the same interface that overlaps impl `i`, when
/// there is one: a duplicate, or a blanket impl that covers it. Impl `i`
/// then has its E0231 there, and that is its one report. Misplaced
/// impls, impls on a refinement and unresolved targets shadow nothing.
pub(crate) fn shadowed<'e>(env: &'e Env<'_>, i: usize) -> Option<&'e ImplEntry> {
    let e = env.impls.get(i)?;
    if e.iface.is_none() || is_misplaced(e) || has_unknown(&e.target, 0) {
        return None;
    }
    env.impls.iter().take(i).find(|f| {
        f.iface == e.iface
            && f.over_base.is_none()
            && !is_misplaced(f)
            && !has_unknown(&f.target, 0)
            && impls_overlap(f, e)
    })
}

/// One `law` of an interface, as [`law_data`] reads it (design 485).
#[derive(Clone, Debug)]
pub(crate) struct LawInfo {
    pub(crate) name: String,
    /// Each parameter: its name, its type as written, and that type
    /// lowered with `Self` and the interface's type parameters free.
    pub(crate) params: Vec<(String, String, Ty)>,
    /// The body compares `Self` with `==` or `!=` (decision GN-10).
    pub(crate) self_eq: bool,
    /// A parameter type already has a diagnostic: the law is reported
    /// there, and at no impl.
    pub(crate) flagged: bool,
}

/// Each interface's laws, in declaration order.
pub(crate) type Laws = Vec<(Def, LawInfo)>;

/// E0250 at each `impl I for T` whose target, put for `Self` and its
/// interface arguments for `I`'s type parameters, makes a parameter of
/// one of `I`'s laws not `Data`, or whose laws compare `Self` with `==`
/// and `T` is not `Data` (DOC-SPEC 6 and 12, decisions GN-10, LT-2c).
/// One per impl, naming the first such parameter, laws in order. `laws`
/// holds each interface's laws in declaration order. Runs once every file
/// is typed: the laws and the impls may be in different files.
pub(crate) fn law_data(env: &Env<'_>, laws: &[(Def, LawInfo)], extra: &mut [Vec<Diagnostic>]) {
    let ord = [prelude_ord()];
    for (i, e) in env.impls.iter().enumerate() {
        let Some(iface) = &e.iface else { continue };
        let own: Vec<&LawInfo> = if *iface == Def::Prelude("Ord") {
            ord.iter().collect()
        } else {
            laws.iter()
                .filter(|(d, _)| d == iface)
                .map(|(_, l)| l)
                .collect()
        };
        // A bare union, a misplaced impl, one an earlier impl overlaps, an
        // impl on a refinement and the wrong number of interface arguments
        // have their own report (UN-1, E0231, E0200); an unresolved bound
        // has its E0199 (GN-20).
        if own.is_empty()
            || matches!(e.target, Ty::Union(_))
            || is_misplaced(e)
            || shadowed(env, i).is_some()
            || env.lost_param(&e.target)
            || e.over_base.is_some()
            || iface_arity(env, iface).is_some_and(|n| n != e.iface_args.len())
        {
            continue;
        }
        let (Some(ast), Some(out)) = (env.ast(e.unit), extra.get_mut(e.unit)) else {
            continue;
        };
        let types = header_types(&ast, e.node);
        let span = target_span(&ast, e.node);
        // A target or interface argument that already has a diagnostic (a
        // bound it breaks, a name error) is that one root cause, and so is
        // one on the interface path (E0220, say), but for a missing member
        // (E0230): the laws are judged whatever the members. An operator's
        // impl on a resource type has `type-operator-not-pure` there, pushed
        // by `check_file` before this runs (CP-10).
        let path = types.first().copied().filter(|_| types.len() > 1);
        let within = |s: Span, o: Span| o.start <= s.start && s.end <= o.end;
        if out.iter().any(|d| {
            within(d.span, span)
                || path.is_some_and(|p| {
                    within(d.span, p) && !agl_syntax::codes::IMPL_MISMATCH.contains(&d.code)
                })
        }) {
            continue;
        }
        let iname = env.def_name(e.unit, iface);
        let Some(message) = own
            .iter()
            .filter(|l| !l.flagged)
            .find_map(|l| law_hit(env, e, &iname, l))
        else {
            continue;
        };
        out.push(Diagnostic::error("type-data-not-satisfied", span, message));
    }
}

/// The spans of the types in `impl` `node`'s header: the interface path,
/// when there is one, then the target.
fn header_types(ast: &Ast<'_>, node: u32) -> Vec<Span> {
    ast.nodes(node)
        .filter(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
        .map(|c| ast.span(c))
        .collect()
}

/// The target type of `impl` `node`, or the whole `impl` when it has none.
fn target_span(ast: &Ast<'_>, node: u32) -> Span {
    header_types(ast, node)
        .last()
        .copied()
        .unwrap_or_else(|| ast.span(node))
}

/// Whether `t`'s head is a package type declared `resource` (decision
/// CP-10): its arguments and fields are not looked at.
fn resource_target(env: &Env<'_>, t: &Ty) -> bool {
    let Ty::Named(Def::Pkg { module, name }, _) = t else {
        return false;
    };
    let Some(it) = env.table(*module).and_then(|tb| tb.types.get(&**name)) else {
        return false;
    };
    env.ast(it.unit)
        .is_some_and(|ast| ast.has_keyword(it.node, Keyword::Resource))
}

/// The E0250 message when law `law` of interface `iname`, put to `e`'s
/// target and interface arguments, takes a parameter that is not `Data`,
/// or compares a `Self` that is not (GN-10, only when no parameter is the
/// cause).
fn law_hit(env: &Env<'_>, e: &ImplEntry, iname: &str, law: &LawInfo) -> Option<String> {
    let put = |p: &ParamId| {
        if p.index == usize::MAX {
            Some(e.target.clone())
        } else {
            e.iface_args.get(p.index).cloned()
        }
    };
    for (name, written, t) in &law.params {
        let t = subst(t, &put, 0);
        if env.is_data(&t) == super::Tri::No {
            let shown = env.show_ty(e.unit, &t);
            let here = match lacks_data(env, &t) {
                Some(p) if t == Ty::Param(p.clone()) => {
                    format!("`{shown}`: add the bound `{}: Data`", p.name)
                }
                Some(p) => format!(
                    "`{shown}`, and `{}` inside it is not `Data`: add the bound `{}: Data`",
                    p.name, p.name
                ),
                None => format!("`{shown}`, which {HOLDS}"),
            };
            return Some(format!(
                "`{iname}.{}` takes `{name}: {written}`, and a law's parameters are generated, so each must be `Data`: here `{name}` is {here}",
                law.name
            ));
        }
    }
    (law.self_eq && env.is_data(&e.target) == super::Tri::No).then(|| {
        format!(
            "`{iname}`'s laws compare `Self` values, so a type implementing it must be `Data`, and `{}` is not: {}",
            env.show_ty(e.unit, &e.target),
            not_data_why(env, &e.target)
        )
    })
}

/// Why `t`, not `Data`, is not: an impl parameter that lacks the bound,
/// bare or inside, or what it holds.
fn not_data_why(env: &Env<'_>, t: &Ty) -> String {
    match lacks_data(env, t) {
        Some(p) if *t == Ty::Param(p.clone()) => format!("add the bound `{}: Data`", p.name),
        Some(p) => format!(
            "`{}` inside it is not: add the bound `{}: Data`",
            p.name, p.name
        ),
        None => format!("it {HOLDS}"),
    }
}

/// What a type that is not `Data` for no parameter's sake holds.
const HOLDS: &str = "holds a function, a `Seq`, a resource or a handle";

/// The impl parameter in `t`, bare or inside, that lacks the bound
/// `Data`.
fn lacks_data(env: &Env<'_>, t: &Ty) -> Option<ParamId> {
    super::ty::find_param(t, 0, &|p| {
        env.is_data(&Ty::Param(p.clone())) == super::Tri::No
    })
}

/// The laws of prelude `Ord` (DOC-SPEC 6, LT-3) as [`law_data`] reads
/// them: both take only `Self`, so one stands for the two. Keep in step
/// with `Law::OrdAntisymmetric` in `lower/laws.rs`, which runs them.
fn prelude_ord() -> LawInfo {
    let self_ty = Ty::Param(ParamId {
        unit: usize::MAX,
        owner: u32::MAX,
        index: usize::MAX,
        name: std::rc::Rc::from("Self"),
    });
    LawInfo {
        name: "antisymmetric".to_string(),
        params: vec![("a".to_string(), "Self".to_string(), self_ty)],
        self_eq: false,
        flagged: false,
    }
}

/// How many type parameters interface `iface` declares, when known.
fn iface_arity(env: &Env<'_>, iface: &Def) -> Option<usize> {
    match iface {
        Def::Pkg { module, name } => env
            .table(*module)
            .and_then(|tb| tb.types.get(&**name))
            .and_then(|it| {
                env.ast(it.unit)
                    .map(|a| Env::tparam_names(&a, it.node).len())
            }),
        _ => Some(0),
    }
}

/// Where a definition lives, when it is the package's.
fn home(d: &Def) -> Option<usize> {
    match d {
        Def::Pkg { module, .. } => Some(*module),
        _ => None,
    }
}

/// Whether `e` is in neither the interface's module nor the module of its
/// target's head (decision IM-2). Unresolved parts are never misplaced.
pub(crate) fn is_misplaced(e: &ImplEntry) -> bool {
    let Some(iface) = &e.iface else { return false };
    let target = match &e.target {
        Ty::Unknown => return false,
        Ty::Named(d, _) => home(d),
        _ => None,
    };
    home(iface) != Some(e.module) && target != Some(e.module)
}

struct Check<'c, 'a> {
    env: &'c Env<'a>,
    unit: usize,
    e: &'c ImplEntry,
    iface: &'c Def,
}

impl Check<'_, '_> {
    fn show(&self, t: &Ty) -> String {
        let mut s = String::new();
        write_ty(
            &mut s,
            t,
            &|_| None,
            &|d| self.env.def_name(self.unit, d),
            0,
        );
        s
    }

    fn iname(&self) -> String {
        self.env.def_name(self.unit, self.iface)
    }

    /// The interface path in the `impl`'s header.
    fn header(&self) -> Span {
        let Some(ast) = self.env.ast(self.unit) else {
            return Span::default();
        };
        ast.nodes(self.e.node)
            .find(|&c| ast.kind(c).is_some_and(SyntaxKind::is_type))
            .map_or_else(|| ast.span(self.e.node), |c| ast.span(c))
    }

    /// The target's name without arguments: the type an `impl` is for.
    fn head(&self) -> String {
        match &self.e.target {
            Ty::Named(d, _) => self.env.def_name(self.unit, d),
            t => self.show(t),
        }
    }

    /// An operator's interface (the four of `env::is_operator_iface`, each
    /// with its method and a plain name to suggest; any other interface is
    /// not judged) on a resource type: its methods take the
    /// resource as receiver, and an operator method must be pure
    /// (DOC-SPEC 6, 8; decisions CP-9, CP-10). At the target, as
    /// [`law_data`] reports, which then leaves the impl alone.
    fn impure(&self, out: &mut Vec<Diagnostic>) {
        if !resource_target(self.env, &self.e.target) {
            return;
        }
        let Some(ast) = self.env.ast(self.unit) else {
            return;
        };
        let (i, h) = (self.iname(), self.head());
        let (method, plain) = match self.iface {
            Def::Prelude("Add") => ("add", "plus"),
            Def::Prelude("Sub") => ("sub", "minus"),
            Def::Prelude("Mul") => ("mul", "times"),
            Def::Prelude("Ord") => ("cmp", "compare"),
            _ => return,
        };
        out.push(Diagnostic::error(
            "type-operator-not-pure",
            target_span(&ast, self.e.node),
            format!(
                "`{h}` is a resource type, so the receiver of `{i}.{method}` is a resource and the method is not pure, as an operator method must be: give `{h}` a plain method instead, such as `fn {plain}`"
            ),
        ));
    }

    fn misplaced(&self, out: &mut Vec<Diagnostic>) {
        let (i, t) = (self.iname(), self.show(&self.e.target));
        let message = if matches!(self.e.target, Ty::Param(_)) {
            format!(
                "`impl {i} for {t}` covers every type, so it must be in the module that defines `{i}`, and this module does not"
            )
        } else {
            let h = self.head();
            format!(
                "`impl {i} for {t}` must be in the module that defines `{i}` or the one that defines `{h}`, and this module defines neither"
            )
        };
        out.push(Diagnostic::error(
            "type-impl-misplaced",
            self.header(),
            message,
        ));
    }

    fn duplicate(&self, first: &ImplEntry, out: &mut Vec<Diagnostic>) {
        let i = self.iname();
        let t = self.show(&self.e.target);
        let ft = self.show(&first.target);
        let what = if ft == t {
            format!("`{i}` is already implemented for `{t}`")
        } else {
            format!("`impl {i} for {t}` overlaps the earlier `impl {i} for {ft}`")
        };
        let mut d = Diagnostic::error(
            "type-impl-duplicate",
            self.header(),
            format!(
                "{what}: a type implements an interface at most once, whatever the interface's arguments"
            ),
        );
        if first.unit == self.unit
            && let Some(ast) = self.env.ast(self.unit)
        {
            d.related.push(Related {
                span: ast.span(first.node),
                message: format!("`{i}` is implemented here"),
            });
        }
        out.push(d);
    }

    /// E0231 for an `impl` on a refinement of an interface its base `base`
    /// already implements: a refinement is its base with a constraint. Or,
    /// for an operator's interface its root `base` lacks, an impl that
    /// would never run: an operand is read at its base type (DOC-SPEC 12).
    fn over_base(&self, base: &Ty, out: &mut Vec<Diagnostic>) {
        let (i, t, b) = (self.iname(), self.show(&self.e.target), self.show(base));
        // The newtype is declared where the refinement is, under its own
        // name.
        // A generic one keeps its parameters, as the impl names them.
        let own = match &self.e.target {
            Ty::Named(Def::Pkg { name, .. }, args)
                if !args.is_empty() && args.iter().all(|a| matches!(a, Ty::Param(_))) =>
            {
                let ps: Vec<String> = args.iter().map(|a| self.show(a)).collect();
                format!("{name}<{}>", ps.join(", "))
            }
            Ty::Named(Def::Pkg { name, .. }, _) => name.to_string(),
            _ => t.clone(),
        };
        let msg = if self.e.inert_op {
            format!(
                "`{t}` is a refinement of `{b}`, and an operand of an operator is always read at its base type, so an `impl` of `{i}` on a refinement would never run; for an operator of its own, declare a newtype in its place, as in `type {own} = new {b}`"
            )
        } else {
            format!(
                "`{t}` is a refinement of `{b}`, which already implements `{i}`: a refinement is its base with a constraint, so this is a second implementation; for behaviour of its own, declare a newtype in its place, as in `type {own} = new {b}`"
            )
        };
        out.push(Diagnostic::error("type-impl-duplicate", self.header(), msg));
    }

    /// Whether the target's own method of one of the interface's names is a
    /// `type-method-duplicate`.
    fn contested(&self) -> bool {
        self.env
            .iface_fn_names(self.iface)
            .into_iter()
            .any(|m| self.env.contested(&self.e.target, &m))
    }

    /// [`relied_requires`] for a std method, whose clause is no package
    /// syntax: at the line, as for another package's method (IL-8).
    fn std_requires(&self, m: &str, found: &Served, out: &mut Vec<Diagnostic>) {
        let Served::Std(_, at) = found else { return };
        if !super::std_contract(at, m) {
            return;
        }
        let (i, t) = (self.iname(), self.show(at));
        out.push(Diagnostic::error(
            "contract-impl-requires-forbidden",
            self.header(),
            format!(
                "`{t}.{m}` has a `requires` clause that `{i}.{m}` does not have: a caller through `{i}` cannot see the clause, so wrap `{t}` in a newtype whose own `{m}` checks the condition"
            ),
        ));
    }

    /// Whether the target gives each function the interface declares, with
    /// the interface's signature, wherever the line applies.
    fn conformance(&self, out: &mut Vec<Diagnostic>) {
        let declared = self.env.iface_fn_names(self.iface);
        if has_unknown(&self.e.target, 0) || self.env.lost_param(&self.e.target) {
            return;
        }
        let mut missing: Vec<String> = Vec::new();
        for m in &declared {
            let IfaceMember::Fn(want) = self.env.iface_member(self.iface, m) else {
                continue;
            };
            match self.env.serving(self.e, &self.e.target, m) {
                Some(Served::Stray) => {}
                Some(found) => {
                    if let Served::Own(it, level) = &found {
                        if self.env.contested(level, m) {
                            continue;
                        }
                        // Test files do not ship (IL-6).
                        if self.env.pkg.is_test(it.unit) && !self.env.pkg.is_test(self.unit) {
                            self.in_test_file(m, it, out);
                            continue;
                        }
                    }
                    if let Some(why) = self.differs(&found, m, &want) {
                        self.mismatch(m, &why, found.item(), out);
                        continue;
                    }
                    self.std_requires(m, &found, out);
                    self.bounds_follow(m, &found, out);
                    if let Some(it) = found.item() {
                        self.private(m, &it, out);
                    }
                }
                None => match self.other_kind(m, &want) {
                    Some((it, why)) => {
                        if !self.env.contested(&self.e.target, m) {
                            self.mismatch(m, &why, Some(it), out);
                        }
                    }
                    // Its owner's name has the report.
                    None if self.env.mislaid(&self.e.target, m) => {}
                    None => missing.push(m.clone()),
                },
            }
        }
        if !missing.is_empty() {
            self.missing(&missing, out);
        }
    }

    /// `type-impl-member-missing` for functions `names` of the interface.
    fn missing(&self, names: &[String], out: &mut Vec<Diagnostic>) {
        let (i, t) = (self.iname(), self.show(&self.e.target));
        let list = |f: &dyn Fn(&String) -> String| {
            super::infer::listed(&names.iter().map(f).collect::<Vec<_>>())
        };
        let what = list(&|m| format!("`{m}`"));
        let message = match &self.e.target {
            Ty::Param(_) => format!(
                "no bound of `{t}` has {what}, which `{i}` declares: add a bound whose interface declares it"
            ),
            Ty::Named(d @ Def::Pkg { module, .. }, args) if *module == self.e.module => {
                let own = super::kinds::param_bounds(self.env, d, args);
                let params: Vec<&str> = own.iter().map(|(p, _)| p.as_str()).collect();
                let params = match params.join(", ") {
                    p if p.is_empty() => p,
                    p => format!("<{p}>"),
                };
                let head = self.head();
                let add = list(&|m| format!("`fn {head}{params}.{m}`"));
                format!(
                    "`{t}` lacks {what}, which `{i}` declares: a type implements an interface with its own methods, so add {add}"
                )
            }
            _ => {
                let head = self.head();
                let (them, methods) = match names {
                    [_] => ("it", "method"),
                    _ => ("them", "methods"),
                };
                format!(
                    "`{t}` lacks {what}, which `{i}` declares, and only the module that defines `{head}` could add {them}: wrap `{t}` in a newtype, `type Name = new {t}`, and give that the {methods}"
                )
            }
        };
        out.push(Diagnostic::error(
            "type-impl-member-missing",
            self.header(),
            message,
        ));
    }

    /// The target's own item `name` when it is not what the interface asks
    /// for, and why: a constant, or a function with the other receiver.
    fn other_kind(&self, name: &str, want: &Sig) -> Option<(Item, String)> {
        let it = self.env.method(&self.e.target, name)?;
        let why = if it.kind == ItemKind::Const {
            "it is a constant, and a function is declared"
        } else if want.receiver.is_some() {
            "it takes no receiver, and `self` is declared"
        } else {
            "it takes a receiver, and the interface's takes none"
        };
        Some((it, why.to_string()))
    }

    fn mismatch(&self, name: &str, why: &str, it: Option<Item>, out: &mut Vec<Diagnostic>) {
        let (i, t) = (self.iname(), self.head());
        let mut d = Diagnostic::error(
            "type-impl-signature-mismatch",
            self.header(),
            format!("`{t}.{name}` does not match `{i}.{name}`: {why}"),
        );
        self.point(&mut d, name, it);
        self.relate(&mut d, name);
        out.push(d);
    }

    fn in_test_file(&self, name: &str, it: &Item, out: &mut Vec<Diagnostic>) {
        out.push(Diagnostic::error(
            "type-impl-member-missing",
            self.header(),
            format!(
                "`{}` lacks `{name}`, which `{}` declares: the one in `{}` is in a test file, which does not ship; move it, or the `impl`",
                self.show(&self.e.target),
                self.iname(),
                self.file(it.unit)
            ),
        ));
    }

    fn file(&self, unit: usize) -> &str {
        self.env.units.get(unit).map_or("", |u| u.file.name())
    }

    /// The item as related information, when it is in this file.
    fn point(&self, d: &mut Diagnostic, name: &str, it: Option<Item>) {
        if let Some(it) = it.filter(|it| it.unit == self.unit) {
            d.related.push(Related {
                span: it.span,
                message: format!("`{name}` is here"),
            });
        }
    }

    /// `type-impl-member-missing` when a bound on the owner of `name` does
    /// not hold wherever the line applies: the member is there only for
    /// some of the types the line states.
    fn bounds_follow(&self, name: &str, found: &Served, out: &mut Vec<Diagnostic>) {
        let Some((arg, b)) = self.env.served_unmet(found) else {
            return;
        };
        let (a, bn) = (self.show(&arg), self.env.show_ty(self.unit, &b.as_ty()));
        let fix = match &arg {
            Ty::Param(_) => format!("add the bound `{a}: {bn}` to the `impl`"),
            _ => format!("`{a}` does not implement `{bn}`"),
        };
        let mut d = Diagnostic::error(
            "type-impl-member-missing",
            self.header(),
            format!(
                "`{}` has `{name}` only where `{a}: {bn}`, and this `impl` states `{}` for every `{}` it covers: {fix}",
                self.head(),
                self.iname(),
                self.show(&self.e.target),
            ),
        );
        self.point(&mut d, name, found.item());
        out.push(d);
    }

    /// `type-impl-member-private`: a method that a `pub` interface and a
    /// `pub` type show is `pub` (DOC-SPEC 6), and a private one of another
    /// module serves no line (IL-2).
    fn private(&self, name: &str, it: &Item, out: &mut Vec<Diagnostic>) {
        if it.public {
            return;
        }
        let foreign = self.env.module_of(it.unit) != Some(self.e.module);
        let shown = |d: &Def| match d {
            Def::Pkg { module, name } => self
                .env
                .table(*module)
                .and_then(|tb| tb.types.get(&**name))
                .is_some_and(|t| t.public),
            _ => true,
        };
        let target = matches!(&self.e.target, Ty::Named(d, _) if shown(d));
        if !foreign && !(shown(self.iface) && target) {
            return;
        }
        let (i, t) = (self.iname(), self.head());
        let why = if foreign {
            format!("`{t}.{name}` is private to the module of `{t}`, so this `impl` cannot use it")
        } else {
            format!("`{i}` and `{t}` are `pub`, so `{t}.{name}` is part of what callers see")
        };
        let same = it.unit == self.unit;
        let where_ = if same {
            String::new()
        } else {
            format!(" in `{}`", self.file(it.unit))
        };
        let mut d = Diagnostic::error(
            "type-impl-member-private",
            self.header(),
            format!("{why}: make `{name}` `pub`{where_}"),
        );
        self.point(&mut d, name, Some(*it));
        // Attributes are nodes, so the first token is the item's keyword.
        let start = || {
            let ast = self.env.ast(it.unit)?;
            let keyword = ast.tokens(it.node).next()?;
            Some(ast.token_span(keyword).start as usize)
        };
        if same && let Some(at) = start() {
            d = d.with_fix(
                format!("make `{t}.{name}` `pub`"),
                Applicability::Safe,
                vec![Edit {
                    span: Span::new(at, at),
                    replace: "pub ".into(),
                }],
            );
        }
        out.push(d);
    }

    fn data(&self, out: &mut Vec<Diagnostic>) {
        out.push(Diagnostic::error(
            "type-json-impl-forbidden",
            self.header(),
            match self.iface {
                Def::Prelude("Json") => "`Json` is implemented by the compiler for every `Data` type with a JSON codec; it cannot be implemented by hand: remove this `impl`",
                _ => "`Data` is implemented by the compiler for every type whose values hold no function, handle or resource; it cannot be implemented by hand: remove this `impl`",
            }
            .to_string(),
        ));
    }

    /// E0231 on a type parameter of the `impl` that its target does not
    /// use: the `impl` would implement the interface once per argument
    /// (decision IM-12).
    fn unconstrained(&self, out: &mut Vec<Diagnostic>) {
        if let Some(ast) = self.env.ast(self.unit) {
            unused_params(&ast, self.e.node, &self.e.target, &self.iname(), out);
        }
    }

    /// The interface's declaration of `name`, as related information.
    fn relate(&self, d: &mut Diagnostic, name: &str) {
        let Def::Pkg {
            module,
            name: iname,
        } = self.iface
        else {
            return;
        };
        let Some(it) = self
            .env
            .table(*module)
            .and_then(|tb| tb.types.get(&**iname))
        else {
            return;
        };
        if it.unit != self.unit {
            return;
        }
        let Some(ast) = self.env.ast(it.unit) else {
            return;
        };
        let sig = ast.nodes(it.node).find(|&f| {
            ast.kind(f) == Some(SyntaxKind::FnSig)
                && ast.lower(f).is_some_and(|t| ast.text(t) == name)
        });
        if let Some(f) = sig {
            d.related.push(Related {
                span: ast.span(f),
                message: format!("`{name}` is declared here"),
            });
        }
    }

    /// The first way `found` differs from the interface's `want` (decision
    /// IM-4), or `None` when it conforms or a type is unknown.
    fn differs(&self, found: &Served, name: &str, want: &Sig) -> Option<String> {
        let own_params = match found {
            Served::Own(it, _) => self
                .env
                .ast(it.unit)?
                .node_of(it.node, SyntaxKind::TypeParams)
                .is_some(),
            Served::Std(sig, level) => sig.tparams.len() > self.env.std_binds(sig, level).len(),
            _ => false,
        };
        if own_params {
            return Some(
                "it declares type parameters, and an interface's functions take none".to_string(),
            );
        }
        let have = self.env.served_sig(found, name, &self.e.target)?;
        // `Self` is last of the interface's parameters; the others are the
        // interface's own, given by the `impl`'s arguments.
        let (self_id, own) = want.tparams.split_last()?;
        let args = &self.e.iface_args;
        let map = |p: &ParamId| {
            if p == self_id {
                return Some(self.e.target.clone());
            }
            own.iter()
                .position(|q| q == p)
                .and_then(|i| args.get(i).cloned())
        };
        let want_ty = |t: &Ty| subst(t, &map, 0);
        match (&want.receiver, &have.receiver) {
            // `take self` on a non-resource where the interface reads is
            // E0502's, whose fix writes the interface's `self`.
            (Some((Mode::Read, _)), Some((Mode::Take, _)))
                if self.env.holds_resource(&self.e.target) == super::ty::Tri::No => {}
            (Some((wm, _)), Some((hm, _))) if wm != hm => {
                return Some(format!(
                    "its receiver is `{}self`, and `{}self` is declared",
                    hm.marker(),
                    wm.marker()
                ));
            }
            (Some(_), None) => {
                return Some("it takes no receiver, and `self` is declared".to_string());
            }
            (None, Some(_)) => {
                return Some("it takes a receiver, and the interface's takes none".to_string());
            }
            // A method of a base writes back any value of the base (IL-16).
            (Some((Mode::Mut, _)), Some(_))
                if let Served::Own(_, at) | Served::Std(_, at) = found
                    && *at != self.e.target =>
            {
                let (t, base) = (self.show(&self.e.target), self.show(at));
                return Some(format!(
                    "it is the method of its base `{base}` and takes `mut self`, so it may write back any `{base}`, and nothing proves that one is a `{t}`: write the `impl` for `{base}` instead, or make `{t}` a newtype with its own `{name}`"
                ));
            }
            _ => {}
        }
        if want.params.len() != have.params.len() {
            return Some(format!(
                "it takes {} parameters besides the receiver, and {} are declared",
                have.params.len(),
                want.params.len()
            ));
        }
        for (w, h) in want.params.iter().zip(&have.params) {
            let wt = want_ty(&w.ty);
            if has_unknown(&wt, 0) || has_unknown(&h.ty, 0) {
                return None;
            }
            let side = |p: &super::env::Param| if p.labeled { "labeled" } else { "positional" };
            if w.labeled != h.labeled {
                return Some(format!(
                    "`{}` is {} here, and `{}` is declared {}",
                    h.name,
                    side(h),
                    w.name,
                    side(w)
                ));
            }
            if w.labeled && w.name != h.name {
                return Some(format!(
                    "the label `{}` is declared `{}`, and a label is part of the call",
                    h.name, w.name
                ));
            }
            if w.mode != h.mode || wt != h.ty {
                return Some(format!(
                    "`{}` is `{}{}`, and `{}{}` is declared",
                    h.name,
                    marker(h.mode),
                    self.show(&h.ty),
                    marker(w.mode),
                    self.show(&wt)
                ));
            }
        }
        let wr = want_ty(&want.result);
        if has_unknown(&wr, 0) || has_unknown(&have.result, 0) {
            return None;
        }
        if wr != have.result {
            return Some(format!(
                "it returns `{}`, and `{}` is declared",
                self.show(&have.result),
                self.show(&wr)
            ));
        }
        None
    }
}

fn marker(m: Mode) -> &'static str {
    m.marker()
}

/// E0231 on each type parameter of `impl` node `imp` that its target `t`
/// does not use (decision IM-12): it would implement interface `iface`
/// once per argument.
fn unused_params(
    ast: &crate::syntax::Ast<'_>,
    imp: u32,
    t: &Ty,
    iface: &str,
    out: &mut Vec<Diagnostic>,
) {
    if has_unknown(t, 0) {
        return;
    }
    let Some(tp) = ast.node_of(imp, SyntaxKind::TypeParams) else {
        return;
    };
    for (index, p) in ast.nodes(tp).enumerate() {
        let Some(tok) = ast.upper(p) else { continue };
        if mentions(t, imp, index, 0) {
            continue;
        }
        let name = ast.text(tok);
        out.push(Diagnostic::error(
            "type-impl-parameter-unused",
            ast.token_span(tok),
            format!(
                "`{name}` does not appear in the type this `impl` is for, so it would implement `{iface}` once for every `{name}`: a type implements an interface at most once"
            ),
        ));
    }
}

/// E0230 on each `requires` clause of a method that an `impl` line relies
/// on: the interface's signature takes no clause, so a caller through it
/// could not see the precondition (decision IM-10). At the line when the
/// method is another package's.
fn relied_requires(env: &Env<'_>, unit: usize, out: &mut Vec<Diagnostic>) {
    let clauses = |u: usize, n: u32| -> Vec<Span> {
        let Some(ast) = env.ast(u) else {
            return Vec::new();
        };
        ast.nodes(n)
            .filter(|&c| {
                ast.kind(c) == Some(SyntaxKind::Clause) && ast.has_keyword(c, Keyword::Requires)
            })
            .map(|c| ast.span(c))
            .collect()
    };
    let report = |name: &str, r: &crate::relied::Reliance, span: Span| {
        let i = env.def_name(unit, &r.iface);
        Diagnostic::error(
            "contract-impl-requires-forbidden",
            span,
            format!(
                "`{name}` has a `requires` clause that `{i}.{name}` does not have, and an `impl` of `{i}` relies on it: a caller through `{i}` cannot see the clause, so check the condition in the body"
            ),
        )
    };
    // By method: the tables have no order.
    let mut found: Vec<((usize, u32), Diagnostic)> = Vec::new();
    for tb in env.tables {
        for (name, it) in tb.methods.values().flatten() {
            let at = (it.unit, it.node);
            let lines = env.relied.lines(it.unit, it.node);
            let Some(first) = lines.first() else { continue };
            let (here, others) = env.relied.sites(env.units, at);
            let far = others.iter().any(|l| l.unit == unit);
            if !far && it.unit != unit {
                continue;
            }
            let spans = clauses(it.unit, it.node);
            if spans.is_empty() {
                continue;
            }
            if here && it.unit == unit {
                found.extend(spans.iter().map(|&s| (at, report(name, first, s))));
            }
            for r in lines {
                if r.line.unit == unit
                    && others
                        .iter()
                        .any(|l| (l.unit, l.node) == (unit, r.line.node))
                    && let Some(ast) = env.ast(unit)
                {
                    let span = crate::relied::iface_span(&ast, r.line.node);
                    found.push((at, report(name, r, span)));
                }
            }
        }
    }
    found.sort_by_key(|(at, _)| *at);
    out.extend(found.into_iter().map(|(_, d)| d));
}

/// Whether `t` mentions parameter `index` of `impl` node `owner`.
fn mentions(t: &Ty, owner: u32, index: usize, depth: usize) -> bool {
    if depth > super::ty::MAX_DEPTH {
        return true;
    }
    match t {
        Ty::Param(p) => p.owner == owner && p.index == index,
        Ty::Named(_, a) | Ty::Tuple(a) | Ty::Union(a) => {
            a.iter().any(|x| mentions(x, owner, index, depth + 1))
        }
        Ty::Fn(ps, r) => {
            ps.iter().any(|(_, x)| mentions(x, owner, index, depth + 1))
                || mentions(r, owner, index, depth + 1)
        }
        _ => false,
    }
}
